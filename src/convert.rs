use anyhow::Context;
use enigo::{Enigo, Key, Keyboard};
use std::{thread, time};
use tray_icon::Icon;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY};

use crate::clipboard;
use crate::config::Config;
use crate::layout::{
    convert_text, convert_typed_keys, current_lang, detect_conversion_direction,
    switch_system_layout_silent,
};
use crate::state::{lock_state, LastConversion};
use crate::uia;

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

    // Сценарій 3: Конвертація виділеного тексту.
    // Спочатку UI Automation (буфер обміну не чіпаємо взагалі), потім — буфер обміну з повним
    // бекапом усіх форматів. Результат друкуємо поверх виділення.
    let selected = read_selection_text(enigo)?;

    let mut selection_handled = false;
    if let Some(text) = selected {
        let cleaned_text = text.trim_end_matches(['\r', '\n']).to_string();
        if let Some(to_ua) = detect_conversion_direction(&cleaned_text) {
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

/// Скільки чекаємо відповіді UI Automation, перш ніж перейти на буфер обміну.
const UIA_TIMEOUT_MS: u64 = 250;
/// Скільки чекаємо появи скопійованого виділення. Це ж затримка перемикання розкладки, коли
/// нічого не виділено (тоді буфер не змінюється), тому надто великим значення робити не можна.
const COPY_TIMEOUT_MS: u64 = 300;

/// Читає виділений текст: UI Automation (де можна), інакше Ctrl+Insert з повним бекапом буфера.
/// Вміст буфера обміну після виклику такий самий, як був (окрім форматів, які не відновлюються:
/// див. `clipboard`). `None` — нічого не виділено.
fn read_selection_text(enigo: &mut Enigo) -> anyhow::Result<Option<String>> {
    if uia::is_uia_allowed(&uia::foreground_class_name()) {
        if let Some(text) = uia::selected_text(time::Duration::from_millis(UIA_TIMEOUT_MS)) {
            return Ok(Some(text));
        }
    }

    // Бекап ДО копіювання. Якщо буфер відкрити не вдалося, його не чіпаємо взагалі.
    let Some(backup) = clipboard::capture() else {
        crate::logging::log_error("Буфер обміну зайнятий: виділення не читаємо");
        return Ok(None);
    };

    let seq_before = clipboard::sequence_number();
    enigo.key(Key::Control, enigo::Direction::Press)?;
    enigo.key(Key::Insert, enigo::Direction::Click)?;
    enigo.key(Key::Control, enigo::Direction::Release)?;

    // Номер версії змінився — програма щось скопіювала (немає виділення → буфер не змінювався,
    // і відновлювати нічого не треба).
    if !clipboard::wait_for_change(seq_before, time::Duration::from_millis(COPY_TIMEOUT_MS)) {
        return Ok(None);
    }

    let copied = clipboard::capture().and_then(|snapshot| snapshot.text());
    if !clipboard::restore(&backup) {
        crate::logging::log_error("Не вдалося відновити буфер обміну");
    }
    Ok(copied)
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
