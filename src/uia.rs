//! Читання виділеного тексту через UI Automation (TextPattern), без буфера обміну.
//!
//! Працює у класичних Win32-вікнах, WPF, Office тощо. Не використовується там, де це шкодить
//! або не допомагає (див. `is_uia_allowed`): у Chromium/Electron і Firefox виклик UIA вмикає в
//! процесі режим доступності (помітне навантаження на CPU і пам'ять), а термінали зазвичай
//! віддають виділення без можливості його редагувати. Там завжди йдемо через буфер обміну.
//!
//! Усе виконується в окремому потоці з тайм-аутом: якщо програма не відповідає на запити UIA,
//! головний цикл не зависає.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_TextPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow};

/// Класи вікон (за префіксом), у яких UIA не використовуємо.
const UIA_DENY_PREFIXES: &[&str] = &[
    // Chromium: Chrome, Edge, Electron (VS Code, Slack, Discord, Teams...)
    "Chrome_WidgetWin",
    // Firefox
    "MozillaWindowClass",
    // Термінали: Windows Terminal, conhost, mintty, ConEmu, Alacritty, WezTerm
    "CASCADIA_HOSTING_WINDOW_CLASS",
    "ConsoleWindowClass",
    "PseudoConsoleWindow",
    "mintty",
    "VirtualConsoleClass",
    "Alacritty",
    "org.wezfurlong.wezterm",
];

/// Чи можна пробувати UIA у вікні з таким класом.
pub fn is_uia_allowed(window_class: &str) -> bool {
    !UIA_DENY_PREFIXES
        .iter()
        .any(|prefix| window_class.starts_with(prefix))
}

/// Ім'я класу активного вікна (порожнє, якщо отримати не вдалося).
pub fn foreground_class_name() -> String {
    let mut buf = [0u16; 256];
    // SAFETY: GetClassNameW пише не більше buf.len() символів у наданий буфер.
    let n = unsafe { GetClassNameW(GetForegroundWindow(), &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// Читає виділення в елементі з фокусом. Викликати лише з окремого потоку.
fn read_selection() -> Option<String> {
    // SAFETY: COM ініціалізується і деініціалізується в цьому ж потоці; усі інтерфейси
    // створюються і знищуються всередині замикання, до `CoUninitialize`.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();

        let result = (|| -> Option<String> {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let element = automation.GetFocusedElement().ok()?;
            let pattern: IUIAutomationTextPattern =
                element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
            let ranges = pattern.GetSelection().ok()?;

            let mut text = String::new();
            for i in 0..ranges.Length().ok()? {
                let range = ranges.GetElement(i).ok()?;
                text.push_str(&range.GetText(-1).ok()?.to_string());
            }
            if text.is_empty() {
                None
            } else {
                Some(text)
            }
        })();

        if initialized {
            CoUninitialize();
        }
        result
    }
}

/// Виділений текст через UIA або `None` (нічого не виділено, програма не підтримує UIA,
/// не відповіла за `timeout`). Буфер обміну не чіпає.
pub fn selected_text(timeout: Duration) -> Option<String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(read_selection());
    });
    rx.recv_timeout(timeout).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_firefox_and_terminals_skip_uia() {
        for class in [
            "Chrome_WidgetWin_1",
            "Chrome_WidgetWin_0",
            "MozillaWindowClass",
            "CASCADIA_HOSTING_WINDOW_CLASS",
            "ConsoleWindowClass",
            "mintty",
        ] {
            assert!(!is_uia_allowed(class), "{class}");
        }
    }

    #[test]
    fn classic_apps_use_uia() {
        for class in [
            "Notepad",
            "Edit",
            "OpusApp",
            "WindowsForms10.Window.8.app",
            "",
        ] {
            assert!(is_uia_allowed(class), "{class}");
        }
    }
}
