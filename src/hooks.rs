use crate::state::{TYPED_BUFFER, IS_CONVERTING, LAST_CONVERSION, MAX_BUFFER_LEN};

use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, KBDLLHOOKSTRUCT, HC_ACTION, WM_KEYDOWN, WM_SYSKEYDOWN,
    WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_MBUTTONDOWN,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};

pub unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            if !*IS_CONVERTING.lock().unwrap() {
                let mut buffer = TYPED_BUFFER.lock().unwrap();
                let vk = kb.vkCode;
                
                // Перевіряємо Shift через WinAPI
                let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
                
                match vk {
                    0x08 => { 
                        buffer.pop(); 
                        *LAST_CONVERSION.lock().unwrap() = None; // Скидаємо луп при редагуванні
                    } // Backspace
                    0x0D | 0x1B => { 
                        buffer.clear(); 
                        *LAST_CONVERSION.lock().unwrap() = None; // Скидаємо луп при Enter/Esc
                    } // Return | Escape
                    0x20 => buffer.push(' '), // Space (не скидаємо луп, щоб можна було циклити після пробілу)
                    0x09 => { 
                        buffer.clear(); 
                        *LAST_CONVERSION.lock().unwrap() = None; 
                    } // Tab
                    0x25 | 0x26 | 0x27 | 0x28 => { 
                        buffer.clear(); 
                        *LAST_CONVERSION.lock().unwrap() = None; 
                    } // Arrows
                    0x24 | 0x23 => { 
                        buffer.clear(); 
                        *LAST_CONVERSION.lock().unwrap() = None; 
                    } // Home | End
                    
                    // A-Z
                    v if (0x41..=0x5A).contains(&v) => {
                        let c = (v as u8 as char).to_ascii_lowercase();
                        buffer.push(if shift { c.to_ascii_uppercase() } else { c });
                    }
                    
                    // 0-9 (верхній ряд)
                    v if (0x30..=0x39).contains(&v) => {
                        let idx = (v - 0x30) as usize;
                        let no_shift = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
                        let with_shift = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
                        buffer.push(if shift { with_shift[idx] } else { no_shift[idx] });
                    }
                    
                    // OEM Спеціальні символи
                    0xBA => buffer.push(if shift { ':' } else { ';' }),
                    0xBB => buffer.push(if shift { '+' } else { '=' }),
                    0xBC => buffer.push(if shift { '<' } else { ',' }),
                    0xBD => buffer.push(if shift { '_' } else { '-' }),
                    0xBE => buffer.push(if shift { '>' } else { '.' }),
                    0xBF => buffer.push(if shift { '?' } else { '/' }),
                    0xC0 => buffer.push(if shift { '~' } else { '`' }),
                    0xDB => buffer.push(if shift { '{' } else { '[' }),
                    0xDC => buffer.push(if shift { '|' } else { '\\' }),
                    0xDD => buffer.push(if shift { '}' } else { ']' }),
                    0xDE => buffer.push(if shift { '"' } else { '\'' }),
                    
                    // Numpad цифри
                    0x60..=0x69 => buffer.push(((vk - 0x60) as u8 + b'0') as char),
                    0x6A => buffer.push('*'),
                    0x6B => buffer.push('+'),
                    0x6D => buffer.push('-'),
                    0x6E => buffer.push('.'),
                    0x6F => buffer.push('/'),
                    
                    _ => {}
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
            TYPED_BUFFER.lock().unwrap().clear();
            *LAST_CONVERSION.lock().unwrap() = None; // Скидаємо луп при кліку миші
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}
