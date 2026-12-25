#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod convert;
mod hooks;
mod layout;
mod logging;
mod registry;
mod state;
mod update;

use convert::{toggle_and_convert, toggle_layout_only};
use layout::current_lang;
use logging::log_error;
use registry::set_auto_start;
use state::{lock_state, send_user_event, UserEvent, CAPS_HOOK_ENABLED, PROXY};

use anyhow::Context;
use arboard::Clipboard;
use enigo::{Enigo, Settings};
use global_hotkey::{
    hotkey::{Code, HotKey},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use std::time;
use tao::event::Event;
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem},
    Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
};

use windows::Win32::Foundation::{CloseHandle, GetLastError};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetMessageW, SetWindowsHookExW, UnhookWindowsHookEx, MSG, WH_KEYBOARD_LL,
    WH_MOUSE_LL,
};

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
    // Хендл тримаємо в змінній до кінця роботи: покладатися на те, що windows 0.58
    // не закриває HANDLE при drop, небезпечно — якщо колись закриє, м'ютекс зникне.
    // Після автооновлення (`--restarted`) старий процес ще може тримати м'ютекс кілька
    // десятків мс: чекаємо до 3 с, а не виходимо одразу, інакше програма зникла б після оновлення.
    let restarted = std::env::args().any(|a| a == "--restarted");
    let _mutex = unsafe {
        let mut attempts = 0;
        loop {
            let h = CreateMutexW(None, false, windows::core::w!("Local\\UK_Switcher_Mutex"));
            if GetLastError().0 != 183 {
                break h;
            }
            // Це хендл на чужий м'ютекс: закриваємо його перед наступною спробою.
            if let Ok(existing) = h {
                let _ = CloseHandle(existing);
            }
            attempts += 1;
            if !restarted || attempts > 30 {
                std::process::exit(0);
            }
            std::thread::sleep(time::Duration::from_millis(100));
        }
    };
    let _ = &_mutex;

    // Початковий стан CapsLock для буфера (далі хук веде його сам).
    hooks::init_caps_state();

    // --- ІНІЦІАЛІЗАЦІЯ РІДНИХ ХУКІВ ---
    // Хуки ставимо ОДИН раз і тримаємо, поки живий потік. Перевстановлювати їх
    // не можна: потік прокидається саме на подію клавіатури, і зняття хука в цей
    // момент пропускає натискання повз нас (CapsLock стає звичайним CapsLock).
    std::thread::spawn(|| {
        // SAFETY: SetWindowsHookExW/UnhookWindowsHookEx — Win32 API для глобальних хуків.
        // Цикл GetMessageW тримає хуки активними.
        unsafe {
            let h_inst = match GetModuleHandleW(None) {
                Ok(h) => h,
                Err(e) => {
                    log_error(&format!("Не вдалося отримати дескриптор модуля: {:?}", e));
                    state::HOOKS_READY.store(true, std::sync::atomic::Ordering::SeqCst);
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
                        k_err.err(),
                        m_err.err()
                    ));
                    state::HOOKS_READY.store(true, std::sync::atomic::Ordering::SeqCst);
                    return;
                }
            };
            state::HOOKS_OK.store(true, std::sync::atomic::Ordering::SeqCst);
            state::HOOKS_READY.store(true, std::sync::atomic::Ordering::SeqCst);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                // Цикл повідомлень тримає хуки активними
            }

            let _ = UnhookWindowsHookEx(kb_hook);
            let _ = UnhookWindowsHookEx(mouse_hook);
        }
    });

    // Прибираємо .old, що лишився від попереднього оновлення (якщо було).
    if let Ok(exe) = std::env::current_exe() {
        update::cleanup_old(&exe);
    }

    let (mut config, config_had_error) = config::load_config();

    CAPS_HOOK_ENABLED.store(config.capslock_hook, std::sync::atomic::Ordering::Relaxed);

    // Автоперевірка оновлень при старті — у фоні, щоб не гальмувати запуск.
    // Тільки в релізній збірці: dev-збірка не має сама себе підміняти.
    // Вмикається/вимикається в меню трею («Перевіряти оновлення»).
    #[cfg(not(debug_assertions))]
    if config.auto_check_updates {
        let skipped = config.skipped_version.clone();
        std::thread::spawn(move || {
            if let Err(e) = update::check_and_apply(APP_VERSION, &skipped, false) {
                log_error(&format!("Автоперевірка оновлень: {e}"));
            }
        });
    }

    if config.auto_start {
        if let Err(e) = set_auto_start(true) {
            log_error(&format!(
                "Не вдалося застосувати автозапуск при старті: {e}"
            ));
        }
    }

    let icon_en_bytes = include_bytes!("../assets/en_icon.png");
    let icon_ua_bytes = include_bytes!("../assets/ua_icon.png");

    let icon_en = load_tray_icon(icon_en_bytes);
    let icon_ua = load_tray_icon(icon_ua_bytes);

    let manager = GlobalHotKeyManager::new()?;
    let hotkey = HotKey::new(None, Code::F24);

    let hotkey_ok = match manager.register(hotkey) {
        Ok(()) => true,
        Err(e) => {
            log_error(&format!("Не вдалося зареєструвати F24: {e}"));
            false
        }
    };

    let tray_menu = Menu::new();

    let title_item = MenuItem::new(format!("UK Layout Switcher v{}", APP_VERSION), false, None);
    // Хук встановлюється в окремому потоці: даємо йому трохи часу, щоб статус
    // у меню був чесним на момент побудови трею.
    for _ in 0..50 {
        if state::HOOKS_READY.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(time::Duration::from_millis(10));
    }
    let hooks_ok = state::HOOKS_OK.load(std::sync::atomic::Ordering::SeqCst);

    // Статус: чи встановлено хук і чи зареєстровано F24. Якщо щось не так —
    // користувач бачить це в меню, а не лише в error.log.
    let mut status_text = if hooks_ok && hotkey_ok {
        "Статус: працює".to_string()
    } else {
        format!(
            "Статус: хук {}, F24 {}",
            if hooks_ok {
                "OK"
            } else {
                "НЕ ВСТАНОВЛЕНО"
            },
            if hotkey_ok {
                "OK"
            } else {
                "НЕ ЗАРЕЄСТРОВАНО"
            }
        )
    };
    if config_had_error {
        status_text.push_str(" | конфіг пошкоджено, копія .json.bad");
    }
    let status_item = MenuItem::new(status_text, false, None);
    let auto_start_item = CheckMenuItem::new("Запускати з Windows", true, config.auto_start, None);
    let sound_item = CheckMenuItem::new("Звук перемикання", true, config.sound_enabled, None);
    let remap_item = CheckMenuItem::new(
        "CapsLock як перемикач (Shift+CapsLock — звичайний)",
        true,
        config.capslock_hook,
        None,
    );
    let auto_check_item = CheckMenuItem::new(
        "Перевіряти оновлення при старті",
        true,
        config.auto_check_updates,
        None,
    );
    let update_item = MenuItem::new("Перевірити оновлення", true, None);
    let quit_item = MenuItem::new("Вийти", true, None);

    tray_menu.append(&title_item)?;
    tray_menu.append(&status_item)?;
    tray_menu.append(&auto_start_item)?;
    tray_menu.append(&sound_item)?;
    tray_menu.append(&remap_item)?;
    tray_menu.append(&auto_check_item)?;
    tray_menu.append(&update_item)?;
    tray_menu.append(&quit_item)?;

    let mut tray = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip(format!("UK Switcher — {}", config.current_lang))
        .with_icon(if config.current_lang == "EN" {
            icon_en.clone()
        } else {
            icon_ua.clone()
        })
        .build()?;

    // Ініціалізація Clipboard та Enigo ОДИН раз — перевикористовуються при кожному натисканні F24
    let mut clipboard = Clipboard::new().context("Не вдалося ініціалізувати Clipboard API")?;
    let mut enigo =
        Enigo::new(&Settings::default()).context("Не вдалося ініціалізувати Enigo API")?;

    let quit_id = quit_item.id().clone();
    let auto_start_id = auto_start_item.id().clone();
    let sound_id = sound_item.id().clone();
    let remap_id = remap_item.id().clone();
    let update_id = update_item.id().clone();
    let auto_check_id = auto_check_item.id().clone();

    const DEBOUNCE_MS: u64 = 300;
    const POLL_MS: u64 = 500;
    let mut last_action = time::Instant::now() - time::Duration::from_millis(DEBOUNCE_MS + 10);
    let mut last_lang_check = time::Instant::now() - time::Duration::from_millis(POLL_MS);

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let _ = PROXY.set(event_loop.create_proxy());

    // Події бібліотек пересилаємо в головний цикл: він спить, поки нічого не відбувається
    GlobalHotKeyEvent::set_event_handler(Some(|e| send_user_event(UserEvent::Hotkey(e))));
    TrayIconEvent::set_event_handler(Some(|e| send_user_event(UserEvent::Tray(e))));
    MenuEvent::set_event_handler(Some(|e| send_user_event(UserEvent::Menu(e))));

    let hotkey_id = hotkey.id();
    let _manager = manager;

    event_loop.run(move |event, _, control_flow| {
        // Будимося лише раз на POLL_MS: перевірити мову ОС і активне вікно.
        // Решта — події через проксі (хоткей, трей, меню, CapsLock).
        if last_lang_check.elapsed() >= time::Duration::from_millis(POLL_MS) {
            last_lang_check = time::Instant::now();

            // Тільки EN/UA. На третій розкладці іконку не змінюємо.
            if let Some(os_lang) = current_lang() {
                if os_lang != config.current_lang {
                    config.current_lang = os_lang.to_string();
                    let _ = tray.set_icon(Some(if config.current_lang == "EN" {
                        icon_en.clone()
                    } else {
                        icon_ua.clone()
                    }));
                    let _ =
                        tray.set_tooltip(Some(&format!("UK Switcher — {}", config.current_lang)));
                }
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

        *control_flow =
            ControlFlow::WaitUntil(last_lang_check + time::Duration::from_millis(POLL_MS));

        let Event::UserEvent(user_event) = event else {
            return;
        };

        let run_convert = match &user_event {
            UserEvent::CapsTrigger => true,
            UserEvent::Hotkey(e) => e.id == hotkey_id && e.state == HotKeyState::Pressed,
            _ => false,
        };

        if run_convert {
            if last_action.elapsed() >= time::Duration::from_millis(DEBOUNCE_MS) {
                last_action = time::Instant::now();
                lock_state().is_converting = true;

                if let Err(e) = toggle_and_convert(
                    &mut config,
                    &mut tray,
                    &icon_en,
                    &icon_ua,
                    &mut clipboard,
                    &mut enigo,
                ) {
                    log_error(&format!("Помилка конвертації: {:?}", e));
                }

                lock_state().is_converting = false;
            }
            return;
        }

        match user_event {
            UserEvent::Tray(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }) => {
                if last_action.elapsed() >= time::Duration::from_millis(DEBOUNCE_MS) {
                    last_action = time::Instant::now();
                    lock_state().is_converting = true;

                    if let Err(e) = toggle_layout_only(&mut config, &mut tray, &icon_en, &icon_ua) {
                        log_error(&format!("Помилка перемикання: {:?}", e));
                    }

                    lock_state().is_converting = false;
                }
            }
            UserEvent::Menu(event) => {
                if event.id == quit_id {
                    if let Err(e) = config::save_config(&config) {
                        log_error(&format!("Не вдалося зберегти конфіг: {e}"));
                    }
                    let _ = tray.set_visible(false);
                    std::process::exit(0);
                } else if event.id == auto_start_id {
                    config.auto_start = !config.auto_start;
                    auto_start_item.set_checked(config.auto_start);
                    if let Err(e) = set_auto_start(config.auto_start) {
                        log_error(&format!("Не вдалося змінити автозапуск: {e}"));
                    }
                    if let Err(e) = config::save_config(&config) {
                        log_error(&format!("Не вдалося зберегти конфіг: {e}"));
                    }
                } else if event.id == sound_id {
                    config.sound_enabled = !config.sound_enabled;
                    sound_item.set_checked(config.sound_enabled);
                    if let Err(e) = config::save_config(&config) {
                        log_error(&format!("Не вдалося зберегти конфіг: {e}"));
                    }
                } else if event.id == remap_id {
                    config.capslock_hook = !config.capslock_hook;
                    CAPS_HOOK_ENABLED
                        .store(config.capslock_hook, std::sync::atomic::Ordering::Relaxed);
                    remap_item.set_checked(config.capslock_hook);
                    if let Err(e) = config::save_config(&config) {
                        log_error(&format!("Не вдалося зберегти конфіг: {e}"));
                    }
                } else if event.id == auto_check_id {
                    config.auto_check_updates = !config.auto_check_updates;
                    auto_check_item.set_checked(config.auto_check_updates);
                    if let Err(e) = config::save_config(&config) {
                        log_error(&format!("Не вдалося зберегти конфіг: {e}"));
                    }
                } else if event.id == update_id {
                    // Перевірка й завантаження блокують потік: робимо це поза головним циклом,
                    // щоб трей не зависав на час мережі.
                    let skipped = config.skipped_version.clone();
                    std::thread::spawn(move || {
                        match update::check_and_apply(APP_VERSION, &skipped, true) {
                            Ok(Some(tag)) => {
                                log_error(&format!("Оновлення до {tag} встановлено, перезапуск"));
                            }
                            Ok(None) => {}
                            Err(e) => {
                                log_error(&format!("Помилка оновлення: {e}"));
                            }
                        }
                    });
                }
            }
            UserEvent::SkippedVersion(tag) => {
                config.skipped_version = tag;
                if let Err(e) = config::save_config(&config) {
                    log_error(&format!("Не вдалося зберегти конфіг: {e}"));
                }
            }
            _ => {}
        }
    });
}
