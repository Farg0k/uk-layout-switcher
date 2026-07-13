use arboard::Clipboard;
use enigo::{Enigo, Key, Keyboard, Settings};
use tray_icon::Icon;
use std::{thread, time};
use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_ASYNC};

use crate::state::{TYPED_BUFFER, LAST_CONVERSION, LastConversion};
use crate::config::{Config, save_config};
use crate::layout::{get_current_os_lang, switch_system_layout_silent, convert_text, detect_conversion_direction};

pub fn play_switch_sound(config: &Config) {
    if config.sound_enabled {
        unsafe {
            let _ = PlaySoundW(
                windows::core::PCWSTR(crate::SWITCH_SOUND_BYTES.as_ptr() as *const _),
                None,
                SND_MEMORY | SND_ASYNC,
            );
        }
    }
}

fn spawn_clipboard_restore(saved: Option<String>) {
    thread::spawn(move || {
        thread::sleep(time::Duration::from_millis(450));
        if let Ok(mut cb) = Clipboard::new() {
            match saved {
                Some(text) => { let _ = cb.set_text(&text); }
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
) -> Result<(), Box<dyn std::error::Error>> {
    *LAST_CONVERSION.lock().unwrap() = None; // Скидаємо луп при ручному перемиканні
    config.current_lang = get_current_os_lang();
    config.current_lang = if config.current_lang == "EN" { "UA" } else { "EN" }.to_string();
    switch_system_layout_silent(&config.current_lang);
    play_switch_sound(config);
    let _ = tray.set_icon(Some(if config.current_lang == "EN" { icon_en.clone() } else { icon_ua.clone() }));
    let _ = tray.set_tooltip(Some(&format!("UK Switcher — {}", config.current_lang)));
    let _ = save_config(config);
    Ok(())
}

fn replace_text(
    enigo: &mut Enigo, 
    clipboard: &mut Clipboard, 
    text_to_paste: &str, 
    chars_to_delete: usize
) -> Result<(), Box<dyn std::error::Error>> {
    let saved_clipboard = clipboard.get_text().ok().filter(|s| !s.is_empty());
    clipboard.set_text(text_to_paste)?;
    thread::sleep(time::Duration::from_millis(30));

    for _ in 0..chars_to_delete {
        enigo.key(Key::Backspace, enigo::Direction::Press)?;
        thread::sleep(time::Duration::from_millis(10));
        enigo.key(Key::Backspace, enigo::Direction::Release)?;
        thread::sleep(time::Duration::from_millis(10));
    }
    thread::sleep(time::Duration::from_millis(20));

    enigo.key(Key::Control, enigo::Direction::Press)?;
    thread::sleep(time::Duration::from_millis(10));
    enigo.key(Key::V, enigo::Direction::Press)?;
    thread::sleep(time::Duration::from_millis(5));
    enigo.key(Key::V, enigo::Direction::Release)?;
    thread::sleep(time::Duration::from_millis(5));
    enigo.key(Key::Control, enigo::Direction::Release)?;
    thread::sleep(time::Duration::from_millis(25));

    spawn_clipboard_restore(saved_clipboard);
    Ok(())
}

fn finalize_conversion(
    config: &mut Config,
    tray: &mut tray_icon::TrayIcon,
    icon_en: &Icon,
    icon_ua: &Icon,
) -> Result<(), Box<dyn std::error::Error>> {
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
) -> Result<(), Box<dyn std::error::Error>> {
    let mut clipboard = Clipboard::new()?;
    let mut enigo = Enigo::new(&Settings::default())?;

    let original_os_lang = get_current_os_lang();
    let last_word_data = get_last_word_from_buffer();
    let last_conv = LAST_CONVERSION.lock().unwrap().clone();

    // Сценарій 1: Конвертація нового слова з буфера
    if let Some((word, delete_count)) = last_word_data {
        if !word.is_empty() {
            let to_ua = original_os_lang == "EN";
            let mut converted = convert_text(&word, to_ua);

            let spaces_to_add = delete_count.saturating_sub(word.chars().count());
            for _ in 0..spaces_to_add {
                converted.push(' ');
            }

            replace_text(&mut enigo, &mut clipboard, &converted, delete_count)?;

            *LAST_CONVERSION.lock().unwrap() = Some(LastConversion {
                pasted_text: converted.clone(),
                converted_to_ua: to_ua,
            });

            config.current_lang = if to_ua { "UA" } else { "EN" }.to_string();
            finalize_conversion(config, tray, icon_en, icon_ua)?;
            return Ok(());
        }
    }

    // Сценарій 2: Зациклення (Loop) останньої конвертації
    if let Some(last) = last_conv {
        let to_ua = !last.converted_to_ua;
        let converted = convert_text(&last.pasted_text, to_ua);
        let delete_count = last.pasted_text.chars().count();

        replace_text(&mut enigo, &mut clipboard, &converted, delete_count)?;

        *LAST_CONVERSION.lock().unwrap() = Some(LastConversion {
            pasted_text: converted,
            converted_to_ua: to_ua,
        });

        config.current_lang = if to_ua { "UA" } else { "EN" }.to_string();
        finalize_conversion(config, tray, icon_en, icon_ua)?;
        return Ok(());
    }

    // Сценарій 3: Конвертація виділеного тексту (Clipboard fallback)
    let marker = "___UK_SWITCHER_EMPTY_MARKER___";
    let saved_clipboard = clipboard.get_text().ok().filter(|s| !s.is_empty());
    
    let _ = clipboard.set_text(marker);
    thread::sleep(time::Duration::from_millis(10));

    enigo.key(Key::Control, enigo::Direction::Press)?;
    enigo.key(Key::Insert, enigo::Direction::Click)?;
    enigo.key(Key::Control, enigo::Direction::Release)?;
    thread::sleep(time::Duration::from_millis(25));

    let copied_text = clipboard.get_text().unwrap_or_default();

    if !copied_text.is_empty() && copied_text != marker {
        let cleaned_text = copied_text.trim_end_matches(|c| c == '\r' || c == '\n').to_string();
        let to_ua = detect_conversion_direction(&cleaned_text);
        let converted = convert_text(&cleaned_text, to_ua);
        
        let _ = clipboard.set_text(&converted)?;
        enigo.key(Key::Control, enigo::Direction::Press)?;
        enigo.key(Key::V, enigo::Direction::Click)?;
        enigo.key(Key::Control, enigo::Direction::Release)?;
        thread::sleep(time::Duration::from_millis(25));

        *LAST_CONVERSION.lock().unwrap() = Some(LastConversion {
            pasted_text: converted,
            converted_to_ua: to_ua,
        });

        config.current_lang = if to_ua { "UA" } else { "EN" }.to_string();
    } else {
        config.current_lang = if original_os_lang == "EN" { "UA" } else { "EN" }.to_string();
        *LAST_CONVERSION.lock().unwrap() = None;
    }

    spawn_clipboard_restore(saved_clipboard);
    finalize_conversion(config, tray, icon_en, icon_ua)?;
    Ok(())
}

fn get_last_word_from_buffer() -> Option<(String, usize)> {
    let mut buffer = TYPED_BUFFER.lock().unwrap();
    if buffer.is_empty() {
        return None;
    }

    let original_chars = buffer.chars().count();

    let trimmed = buffer.trim_end();
    if trimmed.is_empty() {
        buffer.clear();
        return None;
    }

    let word_start = trimmed.rfind(' ').map(|i| i + 1).unwrap_or(0);
    let last_word = trimmed[word_start..].to_string();

    *buffer = buffer[..word_start].to_string();

    let delete_count = original_chars - buffer.chars().count();

    Some((last_word, delete_count))
}
