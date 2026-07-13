use std::sync::{LazyLock, Mutex, MutexGuard};

#[derive(Clone)]
pub struct LastConversion {
    pub pasted_text: String,
    pub converted_to_ua: bool,
}

pub static TYPED_BUFFER: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(String::new()));
pub static IS_CONVERTING: LazyLock<Mutex<bool>> = LazyLock::new(|| Mutex::new(false));
pub static LAST_ACTIVE_HWND: LazyLock<Mutex<isize>> = LazyLock::new(|| Mutex::new(0));
pub static LAST_CONVERSION: LazyLock<Mutex<Option<LastConversion>>> = LazyLock::new(|| Mutex::new(None));

pub const MAX_BUFFER_LEN: usize = 100;

/// Безпечний lock: при отруєному м'ютексі відновлює доступ замість паніки.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
