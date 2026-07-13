use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SendMessageW, WM_INPUTLANGCHANGEREQUEST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, GetKeyboardLayout, GetKeyboardLayoutList, HKL, KLF_SETFORPROCESS,
};
use windows::Win32::Foundation::{LPARAM, WPARAM};

pub fn get_current_os_lang() -> String {
    // SAFETY: Win32 API виклики для визначення поточної розкладки активного вікна.
    // GetForegroundWindow/GetWindowThreadProcessId/GetKeyboardLayout — безпечні FFI-виклики.
    unsafe {
        let hwnd = GetForegroundWindow();
        let thread_id = GetWindowThreadProcessId(hwnd, None);
        let current_hkl = GetKeyboardLayout(thread_id);
        let lang_id = (current_hkl.0 as u32) & 0xFFFF;
        match lang_id { 0x0422 => "UA".to_string(), _ => "EN".to_string() }
    }
}

pub fn switch_system_layout_silent(target_lang: &str) {
    let target_lang_id = if target_lang == "UA" { 0x0422u32 } else { 0x0409u32 };
    // SAFETY: Win32 API виклики для перемикання розкладки.
    // Перелік HKL та SendMessageW/ActivateKeyboardLayout — штатні FFI-виклики.
    unsafe {
        let hwnd = GetForegroundWindow();
        let count = GetKeyboardLayoutList(None);
        if count > 0 {
            let mut hkl_list = vec![HKL(std::ptr::null_mut()); count as usize];
            let actual_count = GetKeyboardLayoutList(Some(&mut hkl_list));
            for i in 0..actual_count as usize {
                let lang_id = (hkl_list[i].0 as u32) & 0xFFFF;
                if lang_id == target_lang_id {
                    SendMessageW(hwnd, WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl_list[i].0 as isize));
                    let _ = ActivateKeyboardLayout(hkl_list[i], KLF_SETFORPROCESS);
                    break;
                }
            }
        }
    }
}

use std::collections::HashMap;
use std::sync::LazyLock;

static EN_TO_UA: LazyLock<HashMap<char, char>> = LazyLock::new(|| HashMap::from([
    ('q','й'), ('w','ц'), ('e','у'), ('r','к'), ('t','е'), ('y','н'), ('u','г'), ('i','ш'), ('o','щ'), ('p','з'),
    ('[','х'), (']','ї'), ('a','ф'), ('s','і'), ('d','в'), ('f','а'), ('g','п'), ('h','р'), ('j','о'), ('k','л'),
    ('l','д'), (';','ж'), ('\'','є'), ('z','я'), ('x','ч'), ('c','с'), ('v','м'), ('b','и'), ('n','т'), ('m','ь'),
    (',','б'), ('.','ю'), ('`','\''),
    ('Q','Й'), ('W','Ц'), ('E','У'), ('R','К'), ('T','Е'), ('Y','Н'), ('U','Г'), ('I','Ш'), ('O','Щ'), ('P','З'),
    ('{','Х'), ('}','Ї'), ('A','Ф'), ('S','І'), ('D','В'), ('F','А'), ('G','П'), ('H','Р'), ('J','О'), ('K','Л'),
    ('L','Д'), (':','Ж'), ('"','Є'), ('Z','Я'), ('X','Ч'), ('C','С'), ('V','М'), ('B','И'), ('N','Т'), ('M','Ь'),
    ('<','Б'), ('>','Ю'), ('~','\''),
    // Спеціальні символи та цифровий ряд
    ('@','"'), ('#','№'), ('$',';'), ('^',':'), ('&','?'), ('~','₴'), ('/','.'), ('?',','),
]));

static UA_TO_EN: LazyLock<HashMap<char, char>> = LazyLock::new(|| HashMap::from([
    ('й','q'), ('ц','w'), ('у','e'), ('к','r'), ('е','t'), ('н','y'), ('г','u'), ('ш','i'), ('щ','o'), ('з','p'),
    ('х','['), ('ї',']'), ('ф','a'), ('і','s'), ('в','d'), ('а','f'), ('п','g'), ('р','h'), ('о','j'), ('л','k'),
    ('д','l'), ('ж',';'), ('є','\''), ('я','z'), ('ч','x'), ('с','c'), ('м','v'), ('и','b'), ('т','n'), ('ь','m'),
    ('б',','), ('ю','.'), ('\'','`'),
    ('Й','Q'), ('Ц','W'), ('У','E'), ('К','R'), ('Е','T'), ('Н','Y'), ('Г','U'), ('Ш','I'), ('Щ','O'), ('З','P'),
    ('Х','{'), ('Ї','}'), ('Ф','A'), ('І','S'), ('В','D'), ('А','F'), ('П','G'), ('Р','H'), ('О','J'), ('Л','K'),
    ('Д','L'), ('Ж',':'), ('Є','"'), ('Я','Z'), ('Ч','X'), ('С','C'), ('М','V'), ('И','B'), ('Т','N'), ('Ь','M'),
    ('Б','<'), ('Ю','>'),
    // Спеціальні символи та цифровий ряд
    ('"','@'), ('№','#'), (';','$'), (':','^'), ('?','&'), ('₴','~'), ('.','/'), (',','?'),
]));

pub fn convert_text(text: &str, to_ua: bool) -> String {
    let map = if to_ua { &*EN_TO_UA } else { &*UA_TO_EN };
    text.chars().map(|c| map.get(&c).copied().unwrap_or(c)).collect()
}

pub fn detect_conversion_direction(text: &str) -> bool {
    let mut latin = 0usize;
    let mut cyrillic = 0usize;
    for c in text.chars() {
        if c.is_ascii_alphabetic() { latin += 1; } 
        else if c.is_alphabetic() { cyrillic += 1; }
    }
    latin >= cyrillic
}
