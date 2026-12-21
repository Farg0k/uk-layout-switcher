use crate::state::{lock_state, send_user_event, UserEvent, CAPS_HOOK_ENABLED, MAX_BUFFER_LEN};

use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, KBDLLHOOKSTRUCT, HC_ACTION, WM_KEYDOWN, WM_SYSKEYDOWN,
    WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_MBUTTONDOWN, LLKHF_INJECTED,
};
use std::sync::atomic::Ordering;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_CAPITAL, VIRTUAL_KEY,
    VK_BACK, VK_RETURN, VK_ESCAPE, VK_SPACE, VK_TAB,
    VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_HOME, VK_END,
    VK_DELETE, VK_PRIOR, VK_NEXT,
    VK_OEM_1, VK_OEM_PLUS, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD,
    VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7,
    VK_MULTIPLY, VK_ADD, VK_SUBTRACT, VK_DECIMAL, VK_DIVIDE,
};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};

/// Що робити з подією CapsLock у хуку.
#[derive(Debug, PartialEq, Eq)]
pub enum CapsAction {
    /// Не наша справа: пропустити далі (Windows обробить як звичайний CapsLock).
    PassThrough,
    /// Перехопити як перемикач розкладки: з'їсти подію, на keydown — конвертувати.
    Intercept,
}

/// Чисте рішення без WinAPI: його легко перевірити тестом.
/// CapsLock перехоплюємо ТІЛЬКИ коли:
/// - перемикач CapsLock увімкнений у налаштуваннях,
/// - Shift НЕ зажатий (Shift+CapsLock лишається звичайним CapsLock),
/// - подія не інжектована (наша ж емуляція вводу не має викликати конвертацію),
/// - зараз не виконується конвертація (не з'їдаємо натискання під час власного вводу).
pub fn caps_action(vk_code: u32, shift: bool, enabled: bool, injected: bool, converting: bool) -> CapsAction {
    if vk_code == VK_CAPITAL.0 as u32 && enabled && !shift && !injected && !converting {
        CapsAction::Intercept
    } else {
        CapsAction::PassThrough
    }
}

pub unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let vk_code = kb.vkCode;

        // Штучні натискання (SendInput від нас чи інших програм) не чіпаємо взагалі:
        // інакше наша ж емуляція вводу потрапляла б у буфер і псувала його.
        let injected = kb.flags.contains(LLKHF_INJECTED);
        if injected {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
        let converting = lock_state().is_converting;

        // CapsLock як перемикач: з'їдаємо і keydown, і keyup.
        // Shift+CapsLock лишається звичайним CapsLock (перемикання регістру).
        if caps_action(vk_code, shift, CAPS_HOOK_ENABLED.load(Ordering::Relaxed), injected, converting)
            == CapsAction::Intercept
        {
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                send_user_event(UserEvent::CapsTrigger);
            }
            return LRESULT(1);
        }

        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            let mut state = lock_state();
            if !state.is_converting {
                let vk = VIRTUAL_KEY(vk_code as u16);

                // Ctrl/Alt/Win — це шорткати (Ctrl+C, Ctrl+V, Ctrl+A тощо).
                // Вони не вводять символ у документ, але раніше дописували
                // 'c'/'v'/'a' у буфер і розсинхронювали його з текстом.
                // Після вставки (Ctrl+V) вміст документа невідомий — буфер
                // скидаємо, щоб F24 не видаляв «зайве» слово.
                let ctrl = GetAsyncKeyState(VK_CONTROL.0 as i32) < 0;
                let alt = GetAsyncKeyState(VK_MENU.0 as i32) < 0;
                let win = GetAsyncKeyState(VK_LWIN.0 as i32) < 0
                    || GetAsyncKeyState(VK_RWIN.0 as i32) < 0;
                if ctrl || alt || win {
                    state.typed_buffer.clear();
                    state.last_conversion = None;
                    return CallNextHookEx(None, code, wparam, lparam);
                }

                let len_before = state.typed_buffer.len();

                match vk {
                    VK_BACK => {
                        state.typed_buffer.pop();
                        state.last_conversion = None;
                    }
                    VK_RETURN | VK_ESCAPE => {
                        state.typed_buffer.clear();
                        state.last_conversion = None;
                    }
                    VK_SPACE => state.typed_buffer.push(' '),
                    VK_TAB => {
                        state.typed_buffer.clear();
                        state.last_conversion = None;
                    }
                    VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN => {
                        state.typed_buffer.clear();
                        state.last_conversion = None;
                    }
                    VK_HOME | VK_END | VK_DELETE | VK_PRIOR | VK_NEXT => {
                        state.typed_buffer.clear();
                        state.last_conversion = None;
                    }

                    // OEM Спеціальні символи
                    VK_OEM_1 => state.typed_buffer.push(if shift { ':' } else { ';' }),
                    VK_OEM_PLUS => state.typed_buffer.push(if shift { '+' } else { '=' }),
                    VK_OEM_COMMA => state.typed_buffer.push(if shift { '<' } else { ',' }),
                    VK_OEM_MINUS => state.typed_buffer.push(if shift { '_' } else { '-' }),
                    VK_OEM_PERIOD => state.typed_buffer.push(if shift { '>' } else { '.' }),
                    VK_OEM_2 => state.typed_buffer.push(if shift { '?' } else { '/' }),
                    VK_OEM_3 => state.typed_buffer.push(if shift { '~' } else { '`' }),
                    VK_OEM_4 => state.typed_buffer.push(if shift { '{' } else { '[' }),
                    VK_OEM_5 => state.typed_buffer.push(if shift { '|' } else { '\\' }),
                    VK_OEM_6 => state.typed_buffer.push(if shift { '}' } else { ']' }),
                    VK_OEM_7 => state.typed_buffer.push(if shift { '"' } else { '\'' }),

                    // Numpad оператори
                    VK_MULTIPLY => state.typed_buffer.push('*'),
                    VK_ADD => state.typed_buffer.push('+'),
                    VK_SUBTRACT => state.typed_buffer.push('-'),
                    VK_DECIMAL => state.typed_buffer.push('.'),
                    VK_DIVIDE => state.typed_buffer.push('/'),

                    _ => {
                        let code = vk.0;
                        match code {
                            // A-Z
                            0x41..=0x5A => {
                                let c = (code as u8 as char).to_ascii_lowercase();
                                state.typed_buffer.push(if shift { c.to_ascii_uppercase() } else { c });
                            }
                            // 0-9 (верхній ряд)
                            0x30..=0x39 => {
                                let idx = (code - 0x30) as usize;
                                let no_shift = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
                                let with_shift = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
                                state.typed_buffer.push(if shift { with_shift[idx] } else { no_shift[idx] });
                            }
                            // Numpad цифри
                            0x60..=0x69 => state.typed_buffer.push(((code - 0x60) as u8 + b'0') as char),
                            _ => {}
                        }
                    }
                }

                // Будь-який новий символ у буфері означає, що текст після останньої конвертації
                // змінився: цикл (повернення назад) більше не застосовний, інакше він видалив би
                // не те слово.
                if state.typed_buffer.len() > len_before {
                    state.last_conversion = None;
                }

                // Обмеження буфера з правильним обліком символів (Unicode)
                let char_count = state.typed_buffer.chars().count();
                if char_count > MAX_BUFFER_LEN {
                    let chars_to_remove = char_count - MAX_BUFFER_LEN;
                    let byte_index = state
                        .typed_buffer
                        .char_indices()
                        .nth(chars_to_remove)
                        .map(|(i, _)| i)
                        .unwrap_or(state.typed_buffer.len());
                    state.typed_buffer.drain(..byte_index);
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: u32 = VK_CAPITAL.0 as u32;

    #[test]
    fn plain_capslock_is_intercepted_when_enabled() {
        assert_eq!(caps_action(CAPS, false, true, false, false), CapsAction::Intercept);
    }

    #[test]
    fn shift_capslock_stays_plain_capslock() {
        // Головна перевірка: Shift+CapsLock НЕ перехоплюється, Windows перемикає регістр.
        assert_eq!(caps_action(CAPS, true, true, false, false), CapsAction::PassThrough);
    }

    #[test]
    fn disabled_setting_passes_capslock_through() {
        assert_eq!(caps_action(CAPS, false, false, false, false), CapsAction::PassThrough);
    }

    #[test]
    fn injected_capslock_is_ignored() {
        assert_eq!(caps_action(CAPS, false, true, true, false), CapsAction::PassThrough);
    }

    #[test]
    fn caps_ignored_while_converting() {
        assert_eq!(caps_action(CAPS, false, true, false, true), CapsAction::PassThrough);
    }

    #[test]
    fn other_keys_are_never_intercepted() {
        assert_eq!(caps_action(0x41, false, true, false, false), CapsAction::PassThrough);
        assert_eq!(caps_action(0x87, false, true, false, false), CapsAction::PassThrough);
    }
}

pub unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let msg = wparam.0 as u32;
        if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN || msg == WM_MBUTTONDOWN {
            let mut state = lock_state();
            state.typed_buffer.clear();
            state.last_conversion = None;
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}
