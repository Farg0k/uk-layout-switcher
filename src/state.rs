use once_cell::sync::Lazy;
use std::sync::Mutex;

#[derive(Clone)]
pub struct LastConversion {
    pub pasted_text: String,
    pub converted_to_ua: bool,
}

pub static TYPED_BUFFER: Lazy<Mutex<String>> = Lazy::new(|| Mutex::new(String::new()));
pub static IS_CONVERTING: Lazy<Mutex<bool>> = Lazy::new(|| Mutex::new(false));
pub static LAST_ACTIVE_HWND: Lazy<Mutex<isize>> = Lazy::new(|| Mutex::new(0));
pub static LAST_CONVERSION: Lazy<Mutex<Option<LastConversion>>> = Lazy::new(|| Mutex::new(None));

pub const MAX_BUFFER_LEN: usize = 100;
