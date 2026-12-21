use std::fs;
use std::io::Write;

pub fn log_error(msg: &str) {
    let timestamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let log_line = format!("[{timestamp}] {msg}\n");
    
    // Основний шлях — %APPDATA%\uk-switcher\error.log (той самий каталог, що й конфіг).
    let log_dir = crate::config::config_dir();
    let _ = fs::create_dir_all(&log_dir);
    let log_path = log_dir.join("error.log");
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = file.write_all(log_line.as_bytes());
        return;
    }
    
    let log_path = std::env::temp_dir().join("uk_switcher_error.log");
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = file.write_all(log_line.as_bytes());
    }
}
