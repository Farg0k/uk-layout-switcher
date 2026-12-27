use anyhow::Context;
use arboard::{Clipboard, ImageData};
use enigo::{Enigo, Key, Keyboard};
use std::{thread, time};
use tray_icon::Icon;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY};
use windows::Win32::System::DataExchange::CountClipboardFormats;

use crate::config::Config;
use crate::layout::{
    convert_text, convert_typed_keys, current_lang, detect_conversion_direction,
    switch_system_layout_silent,
};
use crate::state::{lock_state, LastConversion};

/// Що було в буфері обміну до конвертації.
/// Конвертація виділення ЗАВЖДИ працює: щоб прочитати виділене, ми тимчасово користуємося
/// буфером. Текст і зображення після цього відновлюються. `Unknown` — там було щось інше
/// (файли, HTML тощо): відновити нічого не вдається, лишається скопований виділений текст.
enum SavedClipboard {
    Text(String),
    Image(ImageData<'static>),
    Empty,
    Unknown,
}

/// Відновлює буфер одразу після читання виділення (синхронно).
/// Раніше це робив фоновий потік із затримкою 450 мс — він міг перезаписати
/// щойно вставлений текст наступного натискання.
fn restore_clipboard(clipboard: &mut Clipboard, saved: SavedClipboard) {
    match saved {
        SavedClipboard::Text(text) => {
            let _ = safe_set_clipboard(clipboard, &text);
        }
        SavedClipboard::Image(image) => {
            let _ = clipboard.set_image(image);
        }
        SavedClipboard::Empty => {
            let _ = clipboard.clear();
        }
        SavedClipboard::Unknown => {}
    }
}

pub fn play_switch_sound(config: &Config) {
    if config.sound_enabled {
        // SAFETY: PlaySoundW з SND_MEMORY трактує перший параметр як вказівник
        // на WAV-дані в пам'яті, а не як рядок. Це штатна поведінка Windows API.
        // SWITCH_SOUND_BYTES — статичний include_bytes!, валідний протягом усього життя програми.
        let ok = unsafe {
            PlaySoundW(
                windows::core::PCWSTR(crate::SWITCH_SOUND_BYTES.as_ptr() as *const _),
                None,
                SND_MEMORY | SND_ASYNC,
            )
        };
        if !ok.as_bool() {
            crate::logging::log_error("Не вдалося відтворити звук перемикання");
        }
    }
}

fn safe_set_clipboard(clipboard: &mut Clipboard, text: &str) -> bool {
    for _ in 0..5 {
        if clipboard.set_text(text).is_ok() {
            return true;
        }
        thread::sleep(time::Duration::from_millis(15));
    }
    false
}

/// Чи буфер обміну зовсім порожній (жодного формату).
/// `arboard::get_text` повертає однакову помилку `ContentNotAvailable` і для порожнього буфера,
/// і для буфера з не-текстом, тому розрізняти їх за помилкою не можна.
/// `CountClipboardFormats` не потребує відкривати буфер і не блокується іншими програмами.
fn clipboard_is_empty() -> bool {
    // SAFETY: CountClipboardFormats — штатний Win32 виклик без аргументів і побічних ефектів.
    unsafe { CountClipboardFormats() == 0 }
}

fn safe_get_clipboard(clipboard: &mut Clipboard) -> Option<String> {
    for _ in 0..5 {
        if let Ok(text) = clipboard.get_text() {
            return Some(text);
        }
        thread::sleep(time::Duration::from_millis(15));
    }
    None
}

pub fn toggle_layout_only(
    config: &mut Config,
    tray: &mut tray_icon::TrayIcon,
    icon_en: &Icon,
    icon_ua: &Icon,
) -> anyhow::Result<()> {
    lock_state().last_conversion = None; // Скидаємо луп при ручному перемиканні
                                         // Клік по трею: EN → UA, UA → EN, а з третьої розкладки — на EN.
                                         // Раніше на третій розкладці клік просто нічого не робив.
    config.current_lang = if current_lang() == Some("EN") {
        "UA"
    } else {
        "EN"
    }
    .to_string();
    switch_system_layout_silent(&config.current_lang);
    play_switch_sound(config);
    let _ = tray.set_icon(Some(if config.current_lang == "EN" {
        icon_en.clone()
    } else {
        icon_ua.clone()
    }));
    let _ = tray.set_tooltip(Some(&format!("UK Switcher — {}", config.current_lang)));
    Ok(())
}

/// Видаляє `chars_to_delete` символів і друкує новий текст через SendInput (Unicode).
/// Буфер обміну не чіпаємо: не псується історія Win+V і не плутаються термінали.
fn replace_text_direct(
    enigo: &mut Enigo,
    text_to_type: &str,
    chars_to_delete: usize,
) -> anyhow::Result<()> {
    for _ in 0..chars_to_delete {
        enigo.key(Key::Backspace, enigo::Direction::Click)?;
        thread::sleep(time::Duration::from_millis(8));
    }
    thread::sleep(time::Duration::from_millis(15));
    enigo.text(text_to_type)?;
    thread::sleep(time::Duration::from_millis(15));
    Ok(())
}

fn finalize_conversion(
    config: &mut Config,
    tray: &mut tray_icon::TrayIcon,
    icon_en: &Icon,
    icon_ua: &Icon,
) -> anyhow::Result<()> {
    switch_system_layout_silent(&config.current_lang);
    play_switch_sound(config);
    let _ = tray.set_icon(Some(if config.current_lang == "EN" {
        icon_en.clone()
    } else {
        icon_ua.clone()
    }));
    let _ = tray.set_tooltip(Some(&format!("UK Switcher — {}", config.current_lang)));
    thread::sleep(time::Duration::from_millis(50));
    Ok(())
}

pub fn toggle_and_convert(
    config: &mut Config,
    tray: &mut tray_icon::TrayIcon,
    icon_en: &Icon,
    icon_ua: &Icon,
    clipboard: &mut Clipboard,
    enigo: &mut Enigo,
) -> anyhow::Result<()> {
    // SAFETY: Використовуємо GetAsyncKeyState для перевірки стану фізичної клавіші F24 (0x87).
    // Чекаємо, поки користувач її відпустить, щоб уникнути конфліктів при симуляції натискань.
    // ЛІМІТ: якщо клавіша «залипла» (keyup не дійшов), не виснемо назавжди —
    // інакше головний цикл перестане реагувати на трей і меню.
    const MAX_WAIT_MS: u64 = 500;
    let wait_start = time::Instant::now();
    unsafe {
        while windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x87) < 0 {
            if wait_start.elapsed() >= time::Duration::from_millis(MAX_WAIT_MS) {
                crate::logging::log_error("F24 не відпущена за 500 мс — продовжуємо");
                break;
            }
            thread::sleep(time::Duration::from_millis(10));
        }
    }

    // На непідтримуваній розкладці (не EN і не UA) нічого не конвертуємо:
    // раніше будь-яка третя розкладка вважалася "EN" і перетворювалася навмання.
    let Some(original_os_lang) = current_lang() else {
        return Ok(());
    };
    let last_conv = lock_state().last_conversion.clone();

    // Сценарій 1: Зациклення (Loop). LAST_CONVERSION живе лише доти, доки після конвертації
    // нічого не набрано/не натиснуто, тож повторне натискання повертає все як було.
    // Лупу перевіряємо ПЕРЕД буфером: інакше після конвертації слово з буфера знову
    // конвертувалося б як нове, а не поверталося назад.
    if let Some(last) = last_conv {
        let to_ua = !last.converted_to_ua;
        let converted = convert_text(&last.pasted_text, to_ua);
        let delete_count = last.pasted_text.chars().count();

        replace_text_direct(enigo, &converted, delete_count)
            .context("Помилка під час прямої заміни тексту циклічного повтору")?;

        lock_state().last_conversion = Some(LastConversion {
            pasted_text: converted,
            converted_to_ua: to_ua,
        });

        config.current_lang = if to_ua { "UA" } else { "EN" }.to_string();
        finalize_conversion(config, tray, icon_en, icon_ua)?;
        return Ok(());
    }

    // Сценарій 2: Конвертація нового слова з буфера
    if let Some((word, delete_count)) = get_last_word_from_buffer() {
        if !word.is_empty() {
            let to_ua = original_os_lang == "EN";
            let mut converted = convert_typed_keys(&word, to_ua);

            let spaces_to_add = delete_count.saturating_sub(word.chars().count());
            for _ in 0..spaces_to_add {
                converted.push(' ');
            }

            replace_text_direct(enigo, &converted, delete_count)
                .context("Помилка під час прямої заміни тексту з буфера")?;

            lock_state().last_conversion = Some(LastConversion {
                pasted_text: converted.clone(),
                converted_to_ua: to_ua,
            });

            config.current_lang = if to_ua { "UA" } else { "EN" }.to_string();
            finalize_conversion(config, tray, icon_en, icon_ua)?;
            return Ok(());
        }
    }

    // Сценарій 3: Конвертація виділеного тексту. Буфер обміну потрібен лише тут,
    // щоб прочитати виділене (Ctrl+Insert); результат друкуємо поверх виділення,
    // а вміст буфера одразу відновлюємо.
    let marker = "___UK_SWITCHER_EMPTY_MARKER___";
    let saved_clipboard = if clipboard_is_empty() {
        SavedClipboard::Empty
    } else {
        match safe_get_clipboard(clipboard) {
            Some(text) if text.is_empty() => SavedClipboard::Empty,
            Some(text) => SavedClipboard::Text(text),
            None => match clipboard.get_image() {
                Ok(image) => SavedClipboard::Image(image),
                Err(_) => SavedClipboard::Unknown,
            },
        }
    };

    let mut selection_handled = false;

    // Якщо не вдалося записати маркер — вважаємо, що буфер заблоковано і переходимо до наступних сценаріїв
    if safe_set_clipboard(clipboard, marker) {
        thread::sleep(time::Duration::from_millis(15));

        enigo.key(Key::Control, enigo::Direction::Press)?;
        enigo.key(Key::Insert, enigo::Direction::Click)?;
        enigo.key(Key::Control, enigo::Direction::Release)?;
        thread::sleep(time::Duration::from_millis(40));

        let copied_text = safe_get_clipboard(clipboard).unwrap_or_default();
        restore_clipboard(clipboard, saved_clipboard);

        let cleaned_text = copied_text.trim_end_matches(['\r', '\n']).to_string();
        let direction = if copied_text.is_empty() || copied_text == marker {
            None
        } else {
            detect_conversion_direction(&cleaned_text)
        };

        if let Some(to_ua) = direction {
            let converted = convert_text(&cleaned_text, to_ua);

            // Виділення ще активне: друк замінює його, видаляти нічого не треба
            replace_text_direct(enigo, &converted, 0)?;

            lock_state().last_conversion = Some(LastConversion {
                pasted_text: converted,
                converted_to_ua: to_ua,
            });

            config.current_lang = if to_ua { "UA" } else { "EN" }.to_string();
            selection_handled = true;
        }
    }

    if selection_handled {
        finalize_conversion(config, tray, icon_en, icon_ua)?;
        return Ok(());
    }

    // Сценарій 4: Нічого не виділено, буфер порожній, лупу немає — просто перемикаємо розкладку
    config.current_lang = if original_os_lang == "EN" { "UA" } else { "EN" }.to_string();
    lock_state().last_conversion = None;
    finalize_conversion(config, tray, icon_en, icon_ua)?;
    Ok(())
}

/// Чиста функція: розбирає буфер на (останнє слово, скільки символів видалити, що лишилось).
/// `delete_count` рахує і хвостові пробіли після слова: Backspace має стерти слово разом з ними.
/// `None` — у буфері лише пробіли (або він порожній): слова немає.
fn split_last_word(buffer: &str) -> Option<(String, usize, String)> {
    let chars: Vec<char> = buffer.chars().collect();
    let total_len = chars.len();

    // Кінець останнього слова — останній не-пробільний символ
    let mut end = total_len;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    if end == 0 {
        return None;
    }

    // Початок останнього слова — після попереднього пробілу
    let mut start = end;
    while start > 0 && !chars[start - 1].is_whitespace() {
        start -= 1;
    }

    let last_word: String = chars[start..end].iter().collect();
    let rest: String = chars[..start].iter().collect();
    let delete_count = total_len - start;
    Some((last_word, delete_count, rest))
}

fn get_last_word_from_buffer() -> Option<(String, usize)> {
    let mut state = lock_state();
    let (word, delete_count, rest) = match split_last_word(&state.typed_buffer) {
        Some(parts) => parts,
        None => {
            state.typed_buffer.clear();
            return None;
        }
    };
    state.typed_buffer = rest;
    Some((word, delete_count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_last_word_takes_the_last_word() {
        assert_eq!(
            split_last_word("hello world"),
            Some(("world".to_string(), 5, "hello ".to_string()))
        );
    }

    #[test]
    fn split_last_word_keeps_trailing_spaces_in_delete_count() {
        // "ghbdsn " — слово + пробіл: Backspace має стерти і пробіл
        assert_eq!(
            split_last_word("ghbdsn "),
            Some(("ghbdsn".to_string(), 7, "".to_string()))
        );
    }

    #[test]
    fn split_last_word_single_word() {
        assert_eq!(
            split_last_word("ghbdsn"),
            Some(("ghbdsn".to_string(), 6, "".to_string()))
        );
    }

    #[test]
    fn split_last_word_empty_or_spaces_only() {
        assert_eq!(split_last_word(""), None);
        assert_eq!(split_last_word("   "), None);
    }

    #[test]
    fn split_last_word_multiple_spaces() {
        assert_eq!(
            split_last_word("a  b  "),
            Some(("b".to_string(), 3, "a  ".to_string()))
        );
    }
}
