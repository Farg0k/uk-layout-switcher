use std::sync::{LazyLock, Mutex, MutexGuard};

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

pub static STATE: LazyLock<Mutex<AppState>> = LazyLock::new(|| Mutex::new(AppState {
    typed_buffer: String::new(),
    is_converting: false,
    last_active_hwnd: 0,
    last_conversion: None,
}));

pub const MAX_BUFFER_LEN: usize = 100;

pub fn lock_state() -> MutexGuard<'static, AppState> {
    STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
