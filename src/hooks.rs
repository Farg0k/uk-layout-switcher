use crate::state::{lock_state, send_user_event, UserEvent, CAPS_HOOK_ENABLED, MAX_BUFFER_LEN};

use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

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
pub fn caps_action(
    vk_code: u32,
    shift: bool,
    enabled: bool,
    injected: bool,
    converting: bool,
) -> CapsAction {
    if vk_code == VK_CAPITAL.0 as u32 && enabled && !shift && !injected && !converting {
        CapsAction::Intercept
    } else {
        CapsAction::PassThrough
    }
}

/// Чи CapsLock зараз «увімкнений» (великі літери).
///
/// Стан перемикача ведемо самі. `GetAsyncKeyState` для цього не годиться: його молодший біт —
/// «клавішу натискали після попереднього виклику», а не стан перемикача (документація радить
/// на нього не покладатися). `GetKeyState` з хука може віддавати застарілий стан: він
/// оновлюється лише при обробці черги потоку, а хук виконується раніше. Тому читаємо стан
/// один раз при старті (`init_caps_state`) і далі повторюємо за кожним натисканням CapsLock.
static CAPS_ON: AtomicBool = AtomicBool::new(false);

/// Початковий стан перемикача CapsLock. Викликати один раз на старті з головного потоку.
pub fn init_caps_state() {
    // SAFETY: GetKeyState — штатний Win32 виклик, без побічних ефектів.
    let on = unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1 != 0;
    CAPS_ON.store(on, Ordering::SeqCst);
}

/// Стан перемикача після натискання CapsLock. Автоповтор (клавішу тримають) не перемикає.
pub fn caps_state_after_keydown(on: bool, key_already_down: bool) -> bool {
    if key_already_down {
        on
    } else {
        !on
    }
}

fn caps_lock_on() -> bool {
    CAPS_ON.load(Ordering::SeqCst)
}

/// Прапорець «CapsLock уже натиснута»: без нього автоповтор клавіші
/// (коли її тримають) перемикав би розкладку кожні 300 мс.
static CAPS_KEY_DOWN: AtomicBool = AtomicBool::new(false);

/// Що зробити з натиснутою клавішею для буфера набраного тексту.
#[derive(Debug, PartialEq, Eq)]
pub enum KeyAction {
    /// Додати символ у буфер.
    Push(char),
    /// Backspace: прибрати останній символ.
    Pop,
    /// Скинути буфер: текст у документі більше не відповідає буферу.
    Clear,
    /// Модифікатор або службова клавіша: буфер не чіпаємо.
    Ignore,
}

/// Чисте рішення без WinAPI: що зробити з клавішею для буфера.
/// `shift` — зажатий Shift, `caps` — увімкнений CapsLock.
///
/// Для літер велика літера = `shift XOR caps` (як у Windows): Shift+CapsLock
/// дає малі літери. Для цифр і розділових знаків CapsLock не діє — тільки Shift.
///
/// Невідому клавішу (VK_OEM_102, VK_OEM_8, AltGr-символи, IME тощо) НЕ ігноруємо:
/// вона може надрукувати символ, якого ми не знаємо, і тоді буфер розсинхронізується
/// з текстом. Безпечніше очистити буфер, ніж потім видалити не ті символи.
pub fn key_action(vk: u32, shift: bool, caps: bool) -> KeyAction {
    let upper = shift ^ caps;
    match vk {
        // Backspace
        0x08 => KeyAction::Pop,
        // Enter, Escape, Tab
        0x0D | 0x1B | 0x09 => KeyAction::Clear,
        // Стрілки, Home, End, Delete, PgUp, PgDn
        0x21..=0x28 | 0x2E => KeyAction::Clear,
        // Space
        0x20 => KeyAction::Push(' '),

        // OEM-клавіші (US-розкладка)
        0xBA => KeyAction::Push(if shift { ':' } else { ';' }),
        0xBB => KeyAction::Push(if shift { '+' } else { '=' }),
        0xBC => KeyAction::Push(if shift { '<' } else { ',' }),
        0xBD => KeyAction::Push(if shift { '_' } else { '-' }),
        0xBE => KeyAction::Push(if shift { '>' } else { '.' }),
        0xBF => KeyAction::Push(if shift { '?' } else { '/' }),
        0xC0 => KeyAction::Push(if shift { '~' } else { '`' }),
        0xDB => KeyAction::Push(if shift { '{' } else { '[' }),
        0xDC => KeyAction::Push(if shift { '|' } else { '\\' }),
        0xDD => KeyAction::Push(if shift { '}' } else { ']' }),
        0xDE => KeyAction::Push(if shift { '"' } else { '\'' }),

        // Numpad оператори
        0x6A => KeyAction::Push('*'),
        0x6B => KeyAction::Push('+'),
        0x6D => KeyAction::Push('-'),
        0x6E => KeyAction::Push('.'),
        0x6F => KeyAction::Push('/'),

        // A-Z: CapsLock діє разом із Shift (XOR)
        0x41..=0x5A => {
            let c = (vk as u8 as char).to_ascii_lowercase();
            KeyAction::Push(if upper { c.to_ascii_uppercase() } else { c })
        }
        // 0-9 (верхній ряд): CapsLock не діє
        0x30..=0x39 => {
            let idx = (vk - 0x30) as usize;
            let no_shift = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
            let with_shift = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
            KeyAction::Push(if shift {
                with_shift[idx]
            } else {
                no_shift[idx]
            })
        }
        // Numpad цифри
        0x60..=0x69 => KeyAction::Push(((vk - 0x60) as u8 + b'0') as char),

        // Модифікатори та службові клавіші: самі по собі символу не друкують.
        // 0x7C..=0x87 — F13–F24: F24 є хоткеєм перемикача, і хук бачить його РАНІШЕ, ніж
        // хоткей дійде до головного циклу. Якби F24 скидала буфер, слово вже не конвертувалося б.
        // 0xA6..=0xB7 — браузерні/медіа/гучність/запуск програм: символів не друкують.
        0x10..=0x12
        | 0x5B
        | 0x5C
        | 0xA0..=0xA5
        | 0x14
        | 0x90
        | 0x91
        | 0x7C..=0x87
        | 0xA6..=0xB7 => KeyAction::Ignore,

        // Невідома клавіша: може надрукувати символ — очищаємо буфер
        _ => KeyAction::Clear,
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
            // Чужа емуляція CapsLock теж перемикає справжній стан: враховуємо його.
            if vk_code == VK_CAPITAL.0 as u32 && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) {
                CAPS_ON.fetch_xor(true, Ordering::SeqCst);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
        let converting = lock_state().is_converting;

        // Прапорець автоповтору скидаємо на БУДЬ-ЯКОМУ keyup CapsLock, навіть якщо
        // keydown не перехопили (наприклад, відпустили клавішу під час конвертації
        // або з Shift). Інакше він лишається true назавжди і CapsLock перестає працювати.
        if vk_code == VK_CAPITAL.0 as u32 && (msg == WM_KEYUP || msg == WM_SYSKEYUP) {
            CAPS_KEY_DOWN.store(false, Ordering::SeqCst);
        }

        // CapsLock як перемикач: з'їдаємо і keydown, і keyup.
        // Shift+CapsLock лишається звичайним CapsLock (перемикання регістру).
        if caps_action(
            vk_code,
            shift,
            CAPS_HOOK_ENABLED.load(Ordering::Relaxed),
            injected,
            converting,
        ) == CapsAction::Intercept
        {
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                // Автоповтор: якщо клавішу тримають, Windows шле keydown багато разів.
                // Реагуємо лише на перше натискання.
                if !CAPS_KEY_DOWN.swap(true, Ordering::SeqCst) {
                    send_user_event(UserEvent::CapsTrigger);
                }
            }
            return LRESULT(1);
        }

        // CapsLock пропущено до системи (Shift+CapsLock, перемикач вимкнено, іде конвертація):
        // справжній стан перемикається, повторюємо це у власному стані.
        if vk_code == VK_CAPITAL.0 as u32 && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) {
            let already_down = CAPS_KEY_DOWN.swap(true, Ordering::SeqCst);
            let on = caps_state_after_keydown(CAPS_ON.load(Ordering::SeqCst), already_down);
            CAPS_ON.store(on, Ordering::SeqCst);
        }

        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            let mut state = lock_state();
            if !state.is_converting {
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

                let caps = caps_lock_on();
                let len_before = state.typed_buffer.len();

                match key_action(vk_code, shift, caps) {
                    KeyAction::Push(c) => state.typed_buffer.push(c),
                    KeyAction::Pop => {
                        state.typed_buffer.pop();
                        state.last_conversion = None;
                    }
                    KeyAction::Clear => {
                        state.typed_buffer.clear();
                        state.last_conversion = None;
                    }
                    KeyAction::Ignore => {}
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
        assert_eq!(
            caps_action(CAPS, false, true, false, false),
            CapsAction::Intercept
        );
    }

    #[test]
    fn shift_capslock_stays_plain_capslock() {
        // Головна перевірка: Shift+CapsLock НЕ перехоплюється, Windows перемикає регістр.
        assert_eq!(
            caps_action(CAPS, true, true, false, false),
            CapsAction::PassThrough
        );
    }

    #[test]
    fn disabled_setting_passes_capslock_through() {
        assert_eq!(
            caps_action(CAPS, false, false, false, false),
            CapsAction::PassThrough
        );
    }

    #[test]
    fn injected_capslock_is_ignored() {
        assert_eq!(
            caps_action(CAPS, false, true, true, false),
            CapsAction::PassThrough
        );
    }

    #[test]
    fn caps_ignored_while_converting() {
        assert_eq!(
            caps_action(CAPS, false, true, false, true),
            CapsAction::PassThrough
        );
    }

    #[test]
    fn other_keys_are_never_intercepted() {
        assert_eq!(
            caps_action(0x41, false, true, false, false),
            CapsAction::PassThrough
        );
        assert_eq!(
            caps_action(0x87, false, true, false, false),
            CapsAction::PassThrough
        );
    }

    #[test]
    fn caps_lock_makes_letters_uppercase() {
        // На екрані GHBDSN (CapsLock увімкнений, Shift не зажатий) — у буфері теж великі.
        assert_eq!(key_action(0x47, false, true), KeyAction::Push('G'));
        assert_eq!(key_action(0x47, false, false), KeyAction::Push('g'));
    }

    #[test]
    fn shift_with_caps_lock_gives_lowercase() {
        // Shift+CapsLock: XOR, як у Windows — малі літери.
        assert_eq!(key_action(0x47, true, true), KeyAction::Push('g'));
        assert_eq!(key_action(0x47, true, false), KeyAction::Push('G'));
    }

    #[test]
    fn caps_lock_does_not_affect_digits_or_symbols() {
        assert_eq!(key_action(0x31, false, true), KeyAction::Push('1'));
        assert_eq!(key_action(0x31, true, true), KeyAction::Push('!'));
        assert_eq!(key_action(0xBA, false, true), KeyAction::Push(';'));
        assert_eq!(key_action(0xBA, true, true), KeyAction::Push(':'));
    }

    #[test]
    fn unknown_keys_clear_the_buffer() {
        // VK_OEM_102 (ISO <>), VK_OEM_8, IME: символ може з'явитися, а ми його не знаємо.
        assert_eq!(key_action(0xE2, false, false), KeyAction::Clear);
        assert_eq!(key_action(0xDF, false, false), KeyAction::Clear);
        assert_eq!(key_action(0xE5, false, false), KeyAction::Clear);
    }

    #[test]
    fn modifiers_do_not_touch_the_buffer() {
        for vk in [
            0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x14, 0x90, 0x91,
        ] {
            assert_eq!(
                key_action(vk, false, false),
                KeyAction::Ignore,
                "vk {vk:#X}"
            );
        }
    }

    #[test]
    fn caps_state_follows_physical_toggles() {
        // Перше натискання перемикає, автоповтор — ні, наступне натискання — знову перемикає.
        assert!(caps_state_after_keydown(false, false));
        assert!(caps_state_after_keydown(true, true));
        assert!(!caps_state_after_keydown(true, false));
        assert!(!caps_state_after_keydown(false, true));
    }

    #[test]
    fn f24_hotkey_and_media_keys_keep_the_buffer() {
        // F24 (0x87) — хоткей перемикача: хук бачить його до конвертації.
        assert_eq!(key_action(0x87, false, false), KeyAction::Ignore);
        assert_eq!(key_action(0x7C, false, false), KeyAction::Ignore); // F13
        assert_eq!(key_action(0xAF, false, false), KeyAction::Ignore); // гучність +
    }

    #[test]
    fn backspace_pops_and_navigation_clears() {
        assert_eq!(key_action(0x08, false, false), KeyAction::Pop);
        assert_eq!(key_action(0x0D, false, false), KeyAction::Clear);
        assert_eq!(key_action(0x25, false, false), KeyAction::Clear);
        assert_eq!(key_action(0x2E, false, false), KeyAction::Clear);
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
