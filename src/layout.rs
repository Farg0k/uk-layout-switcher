use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, GetKeyboardLayout, GetKeyboardLayoutList, HKL, KLF_SETFORPROCESS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SendMessageTimeoutW, SMTO_ABORTIFHUNG,
    WM_INPUTLANGCHANGEREQUEST,
};

/// Ідентифікатори підтримуваних розкладок (мова введення).
pub const LANG_EN: u32 = 0x0409;
pub const LANG_UA: u32 = 0x0422;

/// Повертає "UA" або "EN" лише для підтримуваних розкладок.
/// `None` — активна розкладка не підтримується (будь-яка інша, крім EN/UA).
/// Раніше будь-яка невідома розкладка мовчки вважалася "EN" — це ламало
/// конвертацію на третіх розкладках (вірменська, російська, польська тощо).
pub fn current_lang() -> Option<&'static str> {
    // SAFETY: Win32 API виклики для визначення поточної розкладки активного вікна.
    // GetForegroundWindow/GetWindowThreadProcessId/GetKeyboardLayout — безпечні FFI-виклики.
    unsafe {
        let hwnd = GetForegroundWindow();
        let thread_id = GetWindowThreadProcessId(hwnd, None);
        let current_hkl = GetKeyboardLayout(thread_id);
        let lang_id = (current_hkl.0 as u32) & 0xFFFF;
        match lang_id {
            LANG_UA => Some("UA"),
            LANG_EN => Some("EN"),
            _ => None,
        }
    }
}

/// Перемикає розкладку активного вікна на `target_lang`.
/// `SendMessageTimeoutW` з SMTO_ABORTIFHUNG: якщо вікно зависло, не виснемо
/// разом з ним (раніше тут був SendMessageW — він блокував головний цикл).
pub fn switch_system_layout_silent(target_lang: &str) {
    let target_lang_id = if target_lang == "UA" {
        LANG_UA
    } else {
        LANG_EN
    };
    // SAFETY: Win32 API виклики для перемикання розкладки.
    // Перелік HKL та SendMessageTimeoutW/ActivateKeyboardLayout — штатні FFI-виклики.
    unsafe {
        let hwnd = GetForegroundWindow();
        let count = GetKeyboardLayoutList(None);
        if count > 0 {
            let mut hkl_list = vec![HKL(std::ptr::null_mut()); count as usize];
            let actual_count = GetKeyboardLayoutList(Some(&mut hkl_list));
            for hkl in hkl_list.iter().take(actual_count.max(0) as usize) {
                let lang_id = (hkl.0 as u32) & 0xFFFF;
                if lang_id == target_lang_id {
                    let _ = SendMessageTimeoutW(
                        hwnd,
                        WM_INPUTLANGCHANGEREQUEST,
                        WPARAM(0),
                        LPARAM(hkl.0 as isize),
                        SMTO_ABORTIFHUNG,
                        100,
                        None,
                    );
                    let _ = ActivateKeyboardLayout(*hkl, KLF_SETFORPROCESS);
                    break;
                }
            }
        }
    }
}

use std::collections::HashMap;
use std::sync::LazyLock;

static EN_TO_UA: LazyLock<HashMap<char, char>> = LazyLock::new(|| {
    HashMap::from([
        ('q', 'й'),
        ('w', 'ц'),
        ('e', 'у'),
        ('r', 'к'),
        ('t', 'е'),
        ('y', 'н'),
        ('u', 'г'),
        ('i', 'ш'),
        ('o', 'щ'),
        ('p', 'з'),
        ('[', 'х'),
        (']', 'ї'),
        ('a', 'ф'),
        ('s', 'і'),
        ('d', 'в'),
        ('f', 'а'),
        ('g', 'п'),
        ('h', 'р'),
        ('j', 'о'),
        ('k', 'л'),
        ('l', 'д'),
        (';', 'ж'),
        ('\'', 'є'),
        ('z', 'я'),
        ('x', 'ч'),
        ('c', 'с'),
        ('v', 'м'),
        ('b', 'и'),
        ('n', 'т'),
        ('m', 'ь'),
        (',', 'б'),
        ('.', 'ю'),
        ('`', '\''),
        // Українська розкладка: клавіша \\ (VK_OEM_5) дає ґ/Ґ
        ('\\', 'ґ'),
        ('|', 'Ґ'),
        ('Q', 'Й'),
        ('W', 'Ц'),
        ('E', 'У'),
        ('R', 'К'),
        ('T', 'Е'),
        ('Y', 'Н'),
        ('U', 'Г'),
        ('I', 'Ш'),
        ('O', 'Щ'),
        ('P', 'З'),
        ('{', 'Х'),
        ('}', 'Ї'),
        ('A', 'Ф'),
        ('S', 'І'),
        ('D', 'В'),
        ('F', 'А'),
        ('G', 'П'),
        ('H', 'Р'),
        ('J', 'О'),
        ('K', 'Л'),
        ('L', 'Д'),
        (':', 'Ж'),
        ('"', 'Є'),
        ('Z', 'Я'),
        ('X', 'Ч'),
        ('C', 'С'),
        ('V', 'М'),
        ('B', 'И'),
        ('N', 'Т'),
        ('M', 'Ь'),
        ('<', 'Б'),
        ('>', 'Ю'),
        // Спеціальні символи та цифровий ряд
        // Примітка: '~' (Shift+`) у UA-розкладці дає '₴'. Дубльований запис
        // ('~','\'') прибрано — HashMap лишав лише останній, тож перший був мертвим.
        ('@', '"'),
        ('#', '№'),
        ('$', ';'),
        ('^', ':'),
        ('&', '?'),
        ('~', '₴'),
        ('/', '.'),
        ('?', ','),
    ])
});

static UA_TO_EN: LazyLock<HashMap<char, char>> = LazyLock::new(|| {
    HashMap::from([
        ('й', 'q'),
        ('ц', 'w'),
        ('у', 'e'),
        ('к', 'r'),
        ('е', 't'),
        ('н', 'y'),
        ('г', 'u'),
        ('ш', 'i'),
        ('щ', 'o'),
        ('з', 'p'),
        ('х', '['),
        ('ї', ']'),
        ('ф', 'a'),
        ('і', 's'),
        ('в', 'd'),
        ('а', 'f'),
        ('п', 'g'),
        ('р', 'h'),
        ('о', 'j'),
        ('л', 'k'),
        ('д', 'l'),
        ('ж', ';'),
        ('є', '\''),
        ('я', 'z'),
        ('ч', 'x'),
        ('с', 'c'),
        ('м', 'v'),
        ('и', 'b'),
        ('т', 'n'),
        ('ь', 'm'),
        ('б', ','),
        ('ю', '.'),
        ('\'', '`'),
        ('ґ', '\\'),
        ('Ґ', '|'),
        ('Й', 'Q'),
        ('Ц', 'W'),
        ('У', 'E'),
        ('К', 'R'),
        ('Е', 'T'),
        ('Н', 'Y'),
        ('Г', 'U'),
        ('Ш', 'I'),
        ('Щ', 'O'),
        ('З', 'P'),
        ('Х', '{'),
        ('Ї', '}'),
        ('Ф', 'A'),
        ('І', 'S'),
        ('В', 'D'),
        ('А', 'F'),
        ('П', 'G'),
        ('Р', 'H'),
        ('О', 'J'),
        ('Л', 'K'),
        ('Д', 'L'),
        ('Ж', ':'),
        ('Є', '"'),
        ('Я', 'Z'),
        ('Ч', 'X'),
        ('С', 'C'),
        ('М', 'V'),
        ('И', 'B'),
        ('Т', 'N'),
        ('Ь', 'M'),
        ('Б', '<'),
        ('Ю', '>'),
        // Спеціальні символи та цифровий ряд
        ('"', '@'),
        ('№', '#'),
        (';', '$'),
        (':', '^'),
        ('?', '&'),
        ('₴', '~'),
        ('.', '/'),
        (',', '?'),
    ])
});

pub fn convert_text(text: &str, to_ua: bool) -> String {
    let map = if to_ua { &*EN_TO_UA } else { &*UA_TO_EN };
    text.chars()
        .map(|c| map.get(&c).copied().unwrap_or(c))
        .collect()
}

/// Конвертація слова з буфера клавіш. Буфер зберігає символи ФІЗИЧНИХ клавіш у US-розкладці
/// незалежно від активної розкладки, тож для напрямку UA→EN слово вже і є правильним
/// англійським текстом. Пропускати його через `UA_TO_EN` не можна: ',' '.' ';' тощо там
/// означають українські символи, а не клавіші ("люблю" = `k.,k.` не має стати `k/?k/`).
pub fn convert_typed_keys(keys: &str, to_ua: bool) -> String {
    if to_ua {
        convert_text(keys, true)
    } else {
        keys.to_string()
    }
}

/// Визначає напрямок конвертації для виділеного тексту.
/// `Some(true)` — латиниця → UA, `Some(false)` — кирилиця → EN.
/// `None` — у тексті немає жодної літери (порожньо, цифри, символи):
/// конвертувати нічого, напрямок вибирати навмання не можна.
pub fn detect_conversion_direction(text: &str) -> Option<bool> {
    let mut latin = 0usize;
    let mut cyrillic = 0usize;
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            latin += 1;
        } else if c.is_alphabetic() {
            cyrillic += 1;
        }
    }
    if latin == 0 && cyrillic == 0 {
        return None;
    }
    Some(latin >= cyrillic)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn en_to_ua_basic() {
        assert_eq!(convert_text("ghbdsn", true), "привіт");
    }

    #[test]
    fn ua_to_en_basic() {
        assert_eq!(convert_text("привіт", false), "ghbdsn");
    }

    #[test]
    fn roundtrip_letters() {
        let s = "Ghbdsn? Vbh";
        let ua = convert_text(s, true);
        assert_eq!(convert_text(&ua, false), s);
    }

    #[test]
    fn ghe_upturn_supported() {
        assert_eq!(convert_text("\\", true), "ґ");
        assert_eq!(convert_text("|", true), "Ґ");
        assert_eq!(convert_text("ґ", false), "\\");
        assert_eq!(convert_text("Ґ", false), "|");
    }

    #[test]
    fn tilde_maps_to_hryvnia() {
        assert_eq!(convert_text("~", true), "₴");
        assert_eq!(convert_text("₴", false), "~");
    }

    #[test]
    fn typed_keys_in_ua_layout_stay_unchanged_for_en() {
        // "люблю" набрано в UA-розкладці: клавіші k . , k .
        assert_eq!(convert_typed_keys("k.,k.", false), "k.,k.");
        // і навпаки: ті самі клавіші в EN-розкладці дають українське слово
        assert_eq!(convert_typed_keys("k.,k.", true), "люблю");
    }

    #[test]
    fn direction_detects_script() {
        assert_eq!(detect_conversion_direction("ghbdtn"), Some(true));
        assert_eq!(detect_conversion_direction("привіт"), Some(false));
    }

    #[test]
    fn direction_none_without_letters() {
        assert_eq!(detect_conversion_direction(""), None);
        assert_eq!(detect_conversion_direction("12345 !?"), None);
    }
}
