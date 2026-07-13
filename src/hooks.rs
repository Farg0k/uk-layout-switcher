use crate::state::{TYPED_BUFFER, IS_CONVERTING, LAST_CONVERSION, MAX_BUFFER_LEN, lock};

use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, KBDLLHOOKSTRUCT, HC_ACTION, WM_KEYDOWN, WM_SYSKEYDOWN,
    WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_MBUTTONDOWN,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_SHIFT, VIRTUAL_KEY,
    VK_BACK, VK_RETURN, VK_ESCAPE, VK_SPACE, VK_TAB,
    VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_HOME, VK_END,
    VK_OEM_1, VK_OEM_PLUS, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD,
    VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7,
    VK_MULTIPLY, VK_ADD, VK_SUBTRACT, VK_DECIMAL, VK_DIVIDE,
};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};

pub unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            if !*lock(&IS_CONVERTING) {
                let mut buffer = lock(&TYPED_BUFFER);
                let vk = VIRTUAL_KEY(kb.vkCode as u16);
                
                // Перевіряємо Shift через WinAPI
                let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
                
                match vk {
                    VK_BACK => { 
                        buffer.pop(); 
                        *lock(&LAST_CONVERSION) = None; // Скидаємо луп при редагуванні
                    }
                    VK_RETURN | VK_ESCAPE => { 
                        buffer.clear(); 
                        *lock(&LAST_CONVERSION) = None; // Скидаємо луп при Enter/Esc
                    }
                    VK_SPACE => buffer.push(' '), // Не скидаємо луп, щоб можна було циклити після пробілу
                    VK_TAB => { 
                        buffer.clear(); 
                        *lock(&LAST_CONVERSION) = None; 
                    }
                    VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN => { 
                        buffer.clear(); 
                        *lock(&LAST_CONVERSION) = None; 
                    }
                    VK_HOME | VK_END => { 
                        buffer.clear(); 
                        *lock(&LAST_CONVERSION) = None; 
                    }
                    
                    // OEM Спеціальні символи
                    VK_OEM_1 => buffer.push(if shift { ':' } else { ';' }),
                    VK_OEM_PLUS => buffer.push(if shift { '+' } else { '=' }),
                    VK_OEM_COMMA => buffer.push(if shift { '<' } else { ',' }),
                    VK_OEM_MINUS => buffer.push(if shift { '_' } else { '-' }),
                    VK_OEM_PERIOD => buffer.push(if shift { '>' } else { '.' }),
                    VK_OEM_2 => buffer.push(if shift { '?' } else { '/' }),
                    VK_OEM_3 => buffer.push(if shift { '~' } else { '`' }),
                    VK_OEM_4 => buffer.push(if shift { '{' } else { '[' }),
                    VK_OEM_5 => buffer.push(if shift { '|' } else { '\\' }),
                    VK_OEM_6 => buffer.push(if shift { '}' } else { ']' }),
                    VK_OEM_7 => buffer.push(if shift { '"' } else { '\'' }),
                    
                    // Numpad оператори
                    VK_MULTIPLY => buffer.push('*'),
                    VK_ADD => buffer.push('+'),
                    VK_SUBTRACT => buffer.push('-'),
                    VK_DECIMAL => buffer.push('.'),
                    VK_DIVIDE => buffer.push('/'),
                    
                    _ => {
                        let code = vk.0;
                        match code {
                            // A-Z
                            0x41..=0x5A => {
                                let c = (code as u8 as char).to_ascii_lowercase();
                                buffer.push(if shift { c.to_ascii_uppercase() } else { c });
                            }
                            // 0-9 (верхній ряд)
                            0x30..=0x39 => {
                                let idx = (code - 0x30) as usize;
                                let no_shift = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
                                let with_shift = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
                                buffer.push(if shift { with_shift[idx] } else { no_shift[idx] });
                            }
                            // Numpad цифри
                            0x60..=0x69 => buffer.push(((code - 0x60) as u8 + b'0') as char),
                            _ => {}
                        }
                    }
                }
                
                if buffer.len() > MAX_BUFFER_LEN {
                    let drain_count = buffer.len() - MAX_BUFFER_LEN;
                    buffer.drain(..drain_count);
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

pub unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let msg = wparam.0 as u32;
        if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN || msg == WM_MBUTTONDOWN {
            lock(&TYPED_BUFFER).clear();
            *lock(&LAST_CONVERSION) = None; // Скидаємо луп при кліку миші
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}
