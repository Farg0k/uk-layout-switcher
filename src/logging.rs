use std::fs;
use std::io::Write;

/// Максимальний розмір error.log. Коли файл більший — лишаємо останні рядки.
/// Без цього повторювана помилка (наприклад, «F24 не відпущена») ростила б лог безкінечно.
const MAX_LOG_BYTES: u64 = 256 * 1024;
/// Скільки байт лишати після обрізання (половина ліміту).
const KEEP_LOG_BYTES: u64 = 128 * 1024;

pub fn log_error(msg: &str) {
    let timestamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let log_line = format!("[{timestamp}] {msg}\n");

    // Основний шлях — %APPDATA%\uk-switcher\error.log (той самий каталог, що й конфіг).
    let log_dir = crate::config::config_dir();
    let _ = fs::create_dir_all(&log_dir);
    let log_path = log_dir.join("error.log");
    if append(&log_path, &log_line) {
        trim_log(&log_path);
        return;
    }

    let log_path = std::env::temp_dir().join("uk_switcher_error.log");
    if append(&log_path, &log_line) {
        trim_log(&log_path);
    }
}

fn append(path: &std::path::Path, line: &str) -> bool {
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        return file.write_all(line.as_bytes()).is_ok();
    }
    false
}

/// Якщо лог переріс ліміт — лишаємо тільки хвіст (останні KEEP_LOG_BYTES),
/// починаючи з наступного повного рядка.
fn trim_log(path: &std::path::Path) {
    let Ok(meta) = fs::metadata(path) else { return };
    if meta.len() <= MAX_LOG_BYTES {
        return;
    }
    let Ok(bytes) = fs::read(path) else { return };
    let start = bytes.len().saturating_sub(KEEP_LOG_BYTES as usize);
    // Не рвати рядок посередині: шукаємо перший '\n' після start.
    let start = bytes[start..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|p| start + p + 1)
        .unwrap_or(start);
    let _ = fs::write(path, &bytes[start..]);
}
