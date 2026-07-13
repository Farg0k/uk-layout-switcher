use std::sync::{LazyLock, Mutex};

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
