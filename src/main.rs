#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod state;
mod config;
mod hooks;
mod layout;
mod registry;
mod convert;
mod logging;

use config::Config;
use convert::{toggle_and_convert, toggle_layout_only};
use layout::get_current_os_lang;
use logging::log_error;
use registry::{set_auto_start, set_capslock_remap, get_capslock_remap_status};
use state::lock_state;

use anyhow::Context;
use arboard::Clipboard;
use enigo::{Enigo, Settings};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::{HotKey, Code}};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::{
    menu::{Menu, MenuItem, MenuEvent, CheckMenuItem},
    TrayIconBuilder, TrayIconEvent, Icon, MouseButton, MouseButtonState,
};
use std::{fs, time};

use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowsHookExW, UnhookWindowsHookEx, GetMessageW, MSG,
    WH_KEYBOARD_LL, WH_MOUSE_LL, GetForegroundWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::Foundation::GetLastError;

pub const APP_NAME: &str = "UK Layout Switcher";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SWITCH_SOUND_BYTES: &[u8] = include_bytes!("../assets/switch.wav");

fn load_tray_icon(bytes: &[u8]) -> Icon {
    let img = image::load_from_memory(bytes).expect("Не вдалося декодувати зображення");
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    let pixels = rgba.into_raw();
    Icon::from_rgba(pixels, width, height).expect("Не вдалося створити іконку")
}

fn main() -> anyhow::Result<()> {
    // --- ПЕРЕВІРКА НА ОДИН ЕЗЕМПЛЯР ---
    // SAFETY: CreateMutexW/GetLastError — стандартний Win32 патерн для single-instance додатку.
    // Код 183 (ERROR_ALREADY_EXISTS) означає, що інший екземпляр вже запущено.
    unsafe {
        let _mutex = CreateMutexW(None, false, windows::core::w!("Local\\UK_Switcher_Mutex"));
        if GetLastError().0 == 183 {
            std::process::exit(0);
        }
    }

    // --- ІНІЦІАЛІЗАЦІЯ РІДНИХ ХУКІВ ---
    std::thread::spawn(|| {
        // SAFETY: SetWindowsHookExW/GetMessageW/UnhookWindowsHookEx — Win32 API для
        // встановлення глобальних хуків клавіатури/миші. Цикл GetMessageW тримає хуки активними.
        unsafe {
            let h_inst = match GetModuleHandleW(None) {
                Ok(h) => h,
                Err(e) => {
                    log_error(&format!("Не вдалося отримати дескриптор модуля: {:?}", e));
                    return;
                }
            };
            let kb_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hooks::keyboard_proc), h_inst, 0);
            let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(hooks::mouse_proc), h_inst, 0);

            let (kb_hook, mouse_hook) = match (kb_hook, mouse_hook) {
                (Ok(k), Ok(m)) => (k, m),
                (k_err, m_err) => {
                    log_error(&format!(
                        "Не вдалося встановити системні хуки. Клавіатура: {:?}, Миша: {:?}",
                        k_err.err(), m_err.err()
                    ));
                    return;
                }
            };

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                // Цикл повідомлень тримає хуки активними
            }

            let _ = UnhookWindowsHookEx(kb_hook);
            let _ = UnhookWindowsHookEx(mouse_hook);
        }
    });

    let config_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| dirs::config_dir().unwrap().join("uk-switcher"));

    let config_path = config_dir.join("config.json");

    let mut config: Config = if config_path.exists() {
        serde_json::from_slice(&fs::read(&config_path)?)
            .unwrap_or(Config { current_lang: "EN".into(), auto_start: false, remap_capslock: false, sound_enabled: true })
    } else {
        Config { current_lang: "EN".into(), auto_start: false, remap_capslock: false, sound_enabled: true }
    };

    config.remap_capslock = get_capslock_remap_status();

    if config.auto_start {
        if let Err(e) = set_auto_start(true) {
            log_error(&format!("Не вдалося застосувати автозапуск при старті: {e}"));
        }
    }

    let icon_en_bytes = include_bytes!("../assets/en_icon.png");
    let icon_ua_bytes = include_bytes!("../assets/ua_icon.png");

    let icon_en = load_tray_icon(icon_en_bytes);
    let icon_ua = load_tray_icon(icon_ua_bytes);

    let tray_menu = Menu::new();

    let title_item = MenuItem::new(format!("UK Layout Switcher v{}", APP_VERSION), false, None);
    let auto_start_item = CheckMenuItem::new("Запускати з Windows", true, config.auto_start, None);
    let sound_item = CheckMenuItem::new("Звук перемикання", true, config.sound_enabled, None);
    let remap_item = CheckMenuItem::new("Remap CapsLock -> F24 (Req. Admin)", true, config.remap_capslock, None);
    let quit_item = MenuItem::new("Вийти", true, None);

    tray_menu.append(&title_item)?;
    tray_menu.append(&auto_start_item)?;
    tray_menu.append(&sound_item)?;
    tray_menu.append(&remap_item)?;
    tray_menu.append(&quit_item)?;

    let mut tray = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip(&format!("UK Switcher — {}", config.current_lang))
        .with_icon(if config.current_lang == "EN" { icon_en.clone() } else { icon_ua.clone() })
        .build()?;

    let manager = GlobalHotKeyManager::new()?;
    let hotkey = HotKey::new(None, Code::F24);

    if let Err(e) = manager.register(hotkey) {
        log_error(&format!("Не вдалося зареєструвати F24: {e}"));
    }

    // Ініціалізація Clipboard та Enigo ОДИН раз — перевикористовуються при кожному натисканні F24
    let mut clipboard = Clipboard::new().context("Не вдалося ініціалізувати Clipboard API")?;
    let mut enigo = Enigo::new(&Settings::default()).context("Не вдалося ініціалізувати Enigo API")?;

    let quit_id = quit_item.id().clone();
    let auto_start_id = auto_start_item.id().clone();
    let sound_id = sound_item.id().clone();
    let remap_id = remap_item.id().clone();

    let hotkey_receiver = GlobalHotKeyEvent::receiver();
    let tray_receiver = TrayIconEvent::receiver();
    let menu_receiver = MenuEvent::receiver();

    const DEBOUNCE_MS: u64 = 300;
    let mut last_action = time::Instant::now() - time::Duration::from_millis(DEBOUNCE_MS + 10);
    let mut last_lang_check = time::Instant::now();

    let event_loop = EventLoopBuilder::new().build();
    let _manager = manager;

    event_loop.run(move |_, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(time::Instant::now() + time::Duration::from_millis(30));
        let _ = &_manager;

        if last_lang_check.elapsed() >= time::Duration::from_millis(500) {
            last_lang_check = time::Instant::now();

            let os_lang = get_current_os_lang();
            if os_lang != config.current_lang {
                config.current_lang = os_lang;
                let _ = tray.set_icon(Some(if config.current_lang == "EN" { icon_en.clone() } else { icon_ua.clone() }));
                let _ = tray.set_tooltip(Some(&format!("UK Switcher — {}", config.current_lang)));
            }

            // SAFETY: GetForegroundWindow — Win32 API для відстеження зміни активного вікна.
            unsafe {
                let current_hwnd = GetForegroundWindow().0 as isize;
                let mut state = lock_state();
                if state.last_active_hwnd == 0 {
                    state.last_active_hwnd = current_hwnd;
                } else if state.last_active_hwnd != current_hwnd {
                    state.typed_buffer.clear();
                    state.last_conversion = None;
                    state.last_active_hwnd = current_hwnd;
                }
            }
        }

        if let Ok(event) = hotkey_receiver.try_recv() {
            if event.id == hotkey.id() && event.state == HotKeyState::Pressed {
                if last_action.elapsed() >= time::Duration::from_millis(DEBOUNCE_MS) {
                    last_action = time::Instant::now();
                    lock_state().is_converting = true;

                    if let Err(e) = toggle_and_convert(&mut config, &mut tray, &icon_en, &icon_ua, &mut clipboard, &mut enigo) {
                        log_error(&format!("Помилка конвертації: {:?}", e));
                    }

                    lock_state().is_converting = false;
                }
            }
        }

        if let Ok(event) = tray_receiver.try_recv() {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                if last_action.elapsed() >= time::Duration::from_millis(DEBOUNCE_MS) {
                    last_action = time::Instant::now();
                    lock_state().is_converting = true;

                    if let Err(e) = toggle_layout_only(&mut config, &mut tray, &icon_en, &icon_ua) {
                        log_error(&format!("Помилка перемикання: {:?}", e));
                    }

                    lock_state().is_converting = false;
                }
            }
        }

        if let Ok(event) = menu_receiver.try_recv() {
            if event.id == quit_id {
                let _ = config::save_config(&config);
                let _ = tray.set_visible(false);
                std::process::exit(0);
            } else if event.id == auto_start_id {
                config.auto_start = !config.auto_start;
                let _ = auto_start_item.set_checked(config.auto_start);
                if let Err(e) = set_auto_start(config.auto_start) {
                    log_error(&format!("Не вдалося змінити автозапуск: {e}"));
                }
                let _ = config::save_config(&config);
            } else if event.id == sound_id {
                config.sound_enabled = !config.sound_enabled;
                let _ = sound_item.set_checked(config.sound_enabled);
                let _ = config::save_config(&config);
            } else if event.id == remap_id {
                let new_state = !config.remap_capslock;
                if let Err(e) = set_capslock_remap(new_state) {
                    log_error(&format!("Помилка зміни Scancode Map (потрібні права Адміна?): {e}"));
                    let _ = remap_item.set_checked(config.remap_capslock);
                } else {
                    config.remap_capslock = new_state;
                    let _ = remap_item.set_checked(config.remap_capslock);
                    let _ = config::save_config(&config);
                }
            }
        }
    });
}
