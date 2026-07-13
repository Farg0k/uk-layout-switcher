use std::fs;
use std::io::Write;

pub fn log_error(msg: &str) {
    let timestamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let log_line = format!("[{timestamp}] {msg}\n");
    
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(parent) = exe_path.parent() {
            let log_path = parent.join("error.log");
            if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&log_path) {
                let _ = file.write_all(log_line.as_bytes());
                return;
            }
        }
    }
    
    if let Some(config_dir) = dirs::config_dir() {
        let log_dir = config_dir.join("uk-switcher");
        let _ = fs::create_dir_all(&log_dir);
        let log_path = log_dir.join("error.log");
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&log_path) {
            let _ = file.write_all(log_line.as_bytes());
            return;
        }
    }
    
    let log_path = std::env::temp_dir().join("uk_switcher_error.log");
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = file.write_all(log_line.as_bytes());
    }
}
