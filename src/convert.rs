use arboard::Clipboard;
use anyhow::Context;
use enigo::{Enigo, Key, Keyboard, Settings};
use tray_icon::Icon;
use std::{thread, time};
use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_ASYNC};

use crate::state::{TYPED_BUFFER, LAST_CONVERSION, LastConversion, lock};
use crate::config::{Config, save_config};
use crate::layout::{get_current_os_lang, switch_system_layout_silent, convert_text, detect_conversion_direction};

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

fn safe_get_clipboard(clipboard: &mut Clipboard) -> Option<String> {
    for _ in 0..5 {
        if let Ok(text) = clipboard.get_text() {
            return Some(text);
        }
        thread::sleep(time::Duration::from_millis(15));
    }
    None
}

fn spawn_clipboard_restore(saved: Option<String>) {
    thread::spawn(move || {
        thread::sleep(time::Duration::from_millis(450));
        if let Ok(mut cb) = Clipboard::new() {
            match saved {
                Some(text) => { let _ = safe_set_clipboard(&mut cb, &text); }
                None => { let _ = cb.clear(); }
            }
        }
    });
}

pub fn toggle_layout_only(
    config: &mut Config,
    tray: &mut tray_icon::TrayIcon,
    icon_en: &Icon,
    icon_ua: &Icon,
) -> anyhow::Result<()> {
    *lock(&LAST_CONVERSION) = None; // Скидаємо луп при ручному перемиканні
    config.current_lang = get_current_os_lang();
    config.current_lang = if config.current_lang == "EN" { "UA" } else { "EN" }.to_string();
    switch_system_layout_silent(&config.current_lang);
    play_switch_sound(config);
    let _ = tray.set_icon(Some(if config.current_lang == "EN" { icon_en.clone() } else { icon_ua.clone() }));
    let _ = tray.set_tooltip(Some(&format!("UK Switcher — {}", config.current_lang)));
    let _ = save_config(config);
    Ok(())
}

fn replace_text_direct(
    enigo: &mut Enigo,
    text_to_type: &str,
    chars_to_delete: usize,
) -> anyhow::Result<()> {
    for _ in 0..chars_to_delete {
        enigo.key(Key::Backspace, enigo::Direction::Press)?;
        thread::sleep(time::Duration::from_millis(10));
        enigo.key(Key::Backspace, enigo::Direction::Release)?;
        thread::sleep(time::Duration::from_millis(10));
    }
    // Збільшена пауза для повільних вікон
    thread::sleep(time::Duration::from_millis(50));

    // Надійне введення тексту через вбудований метод enigo
    enigo.text(text_to_type)?;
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
    let _ = tray.set_icon(Some(if config.current_lang == "EN" { icon_en.clone() } else { icon_ua.clone() }));
    let _ = tray.set_tooltip(Some(&format!("UK Switcher — {}", config.current_lang)));
    let _ = save_config(config);
    thread::sleep(time::Duration::from_millis(50));
    Ok(())
}

pub fn toggle_and_convert(
    config: &mut Config,
    tray: &mut tray_icon::TrayIcon,
    icon_en: &Icon,
    icon_ua: &Icon,
) -> anyhow::Result<()> {
    let mut clipboard = Clipboard::new().context("Не вдалося ініціалізувати Clipboard API")?;
    let mut enigo = Enigo::new(&Settings::default()).context("Не вдалося ініціалізувати Enigo API")?;

    // SAFETY: Використовуємо GetAsyncKeyState для перевірки стану фізичної клавіші F24 (0x87).
    // Чекаємо, поки користувач її відпустить, щоб уникнути конфліктів при симуляції натискань.
    unsafe {
        while windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x87) < 0 {
            thread::sleep(time::Duration::from_millis(10));
        }
    }

    let original_os_lang = get_current_os_lang();
    let last_word_data = get_last_word_from_buffer();
    let last_conv = lock(&LAST_CONVERSION).clone();

    // Сценарій 1: Конвертація нового слова з буфера
    if let Some((word, delete_count)) = last_word_data {
        if !word.is_empty() {
            let to_ua = original_os_lang == "EN";
            let mut converted = convert_text(&word, to_ua);

            let spaces_to_add = delete_count.saturating_sub(word.chars().count());
            for _ in 0..spaces_to_add {
                converted.push(' ');
            }

            replace_text_direct(&mut enigo, &converted, delete_count).context("Помилка під час прямої заміни тексту з буфера")?;

            *lock(&LAST_CONVERSION) = Some(LastConversion {
                pasted_text: converted.clone(),
                converted_to_ua: to_ua,
            });

            config.current_lang = if to_ua { "UA" } else { "EN" }.to_string();
            finalize_conversion(config, tray, icon_en, icon_ua)?;
            return Ok(());
        }
    }

    // Сценарій 2: Конвертація виділеного тексту (перевіряємо перед лупом!)
    let marker = "___UK_SWITCHER_EMPTY_MARKER___";
    let saved_clipboard = safe_get_clipboard(&mut clipboard).filter(|s| !s.is_empty());
    
    let mut selection_handled = false;
    
    // Якщо не вдалося записати маркер — вважаємо, що буфер заблоковано і переходимо до наступних сценаріїв
    if safe_set_clipboard(&mut clipboard, marker) {
        thread::sleep(time::Duration::from_millis(15));

        enigo.key(Key::Control, enigo::Direction::Press)?;
        enigo.key(Key::C, enigo::Direction::Press)?;
        thread::sleep(time::Duration::from_millis(5));
        enigo.key(Key::C, enigo::Direction::Release)?;
        enigo.key(Key::Control, enigo::Direction::Release)?;
        thread::sleep(time::Duration::from_millis(50)); // Збільшена пауза

        let copied_text = safe_get_clipboard(&mut clipboard).unwrap_or_default();

        if !copied_text.is_empty() && copied_text != marker {
            let cleaned_text = copied_text.trim_end_matches(|c| c == '\r' || c == '\n').to_string();
            let to_ua = detect_conversion_direction(&cleaned_text);
            let converted = convert_text(&cleaned_text, to_ua);

            if safe_set_clipboard(&mut clipboard, &converted) {
                thread::sleep(time::Duration::from_millis(20)); // Пауза для оновлення clipboard в ОС
                
                enigo.key(Key::Control, enigo::Direction::Press)?;
                enigo.key(Key::V, enigo::Direction::Press)?;
                thread::sleep(time::Duration::from_millis(5));
                enigo.key(Key::V, enigo::Direction::Release)?;
                enigo.key(Key::Control, enigo::Direction::Release)?;
                thread::sleep(time::Duration::from_millis(25));

                *lock(&LAST_CONVERSION) = Some(LastConversion {
                    pasted_text: converted,
                    converted_to_ua: to_ua,
                });

                config.current_lang = if to_ua { "UA" } else { "EN" }.to_string();
                selection_handled = true;
            }
        }
    }
    
    if selection_handled {
        spawn_clipboard_restore(saved_clipboard);
        finalize_conversion(config, tray, icon_en, icon_ua)?;
        return Ok(());
    }

    // Відновлюємо clipboard, бо виділення не знайдено
    spawn_clipboard_restore(saved_clipboard);

    // Сценарій 3: Зациклення (Loop) останньої конвертації (тільки якщо нічого не виділено)
    if let Some(last) = last_conv {
        let to_ua = !last.converted_to_ua;
        let converted = convert_text(&last.pasted_text, to_ua);
        let delete_count = last.pasted_text.chars().count();

        replace_text_direct(&mut enigo, &converted, delete_count).context("Помилка під час прямої заміни тексту циклічного повтору")?;

        *lock(&LAST_CONVERSION) = Some(LastConversion {
            pasted_text: converted,
            converted_to_ua: to_ua,
        });

        config.current_lang = if to_ua { "UA" } else { "EN" }.to_string();
        finalize_conversion(config, tray, icon_en, icon_ua)?;
        return Ok(());
    }

    // Сценарій 4: Нічого не виділено, буфер порожній, лупу немає — просто перемикаємо розкладку
    config.current_lang = if original_os_lang == "EN" { "UA" } else { "EN" }.to_string();
    *lock(&LAST_CONVERSION) = None;
    finalize_conversion(config, tray, icon_en, icon_ua)?;
    Ok(())
}

fn get_last_word_from_buffer() -> Option<(String, usize)> {
    let mut buffer = lock(&TYPED_BUFFER);
    if buffer.is_empty() {
        return None;
    }

    let chars: Vec<char> = buffer.chars().collect();
    let total_len = chars.len();

    // Знаходимо індекс останнього не-пробільного символу (кінець останнього слова)
    let mut end = total_len;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }

    if end == 0 {
        buffer.clear();
        return None;
    }

    // Знаходимо початок останнього слова (перший пробільний символ перед словом)
    let mut start = end;
    while start > 0 && !chars[start - 1].is_whitespace() {
        start -= 1;
    }

    let last_word: String = chars[start..end].iter().collect();
    
    // Новий вміст буфера — все до початку останнього слова
    *buffer = chars[..start].iter().collect();

    // Кількість символів для видалення Backspace'ом
    let delete_count = total_len - start;

    Some((last_word, delete_count))
}
