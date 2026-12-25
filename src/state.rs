use std::sync::atomic::AtomicBool;
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};
use tao::event_loop::EventLoopProxy;

#[derive(Clone)]
pub struct LastConversion {
    pub pasted_text: String,
    pub converted_to_ua: bool,
}

pub struct AppState {
    pub typed_buffer: String,
    pub is_converting: bool,
    pub last_active_hwnd: isize,
    pub last_conversion: Option<LastConversion>,
}

pub static STATE: LazyLock<Mutex<AppState>> = LazyLock::new(|| {
    Mutex::new(AppState {
        typed_buffer: String::new(),
        is_converting: false,
        last_active_hwnd: 0,
        last_conversion: None,
    })
});

pub const MAX_BUFFER_LEN: usize = 100;

pub fn lock_state() -> MutexGuard<'static, AppState> {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Чи перехоплювати CapsLock у хуку (без адміна й перезавантаження).
pub static CAPS_HOOK_ENABLED: AtomicBool = AtomicBool::new(true);

/// Чи встановлено клавіатурний/мишачий хуки (для статусу в меню трею).
pub static HOOKS_OK: AtomicBool = AtomicBool::new(false);
/// Чи потік хуків уже спробував їх встановити (щоб не читати HOOKS_OK до часу).
pub static HOOKS_READY: AtomicBool = AtomicBool::new(false);

/// Події, які будять головний цикл: хоткей, трей, меню і CapsLock з хука.
#[derive(Clone, Debug)]
pub enum UserEvent {
    Hotkey(global_hotkey::GlobalHotKeyEvent),
    Tray(tray_icon::TrayIconEvent),
    Menu(tray_icon::menu::MenuEvent),
    CapsTrigger,
    /// Користувач натиснув «пропустити цю версію»: зберігає головний цикл, бо тільки в нього
    /// актуальний `Config` (запис з іншого потоку затирався б наступним збереженням).
    SkippedVersion(String),
}

/// Проксі циклу подій. Хук CapsLock і обробники бібліотек шлють сюди події,
/// щоб головний цикл спав, а не прокидався 33 рази на секунду.
pub static PROXY: OnceLock<EventLoopProxy<UserEvent>> = OnceLock::new();

pub fn send_user_event(event: UserEvent) {
    if let Some(proxy) = PROXY.get() {
        let _ = proxy.send_event(event);
    }
}
