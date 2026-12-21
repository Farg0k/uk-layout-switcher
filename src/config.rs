use std::fs;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Config {
    #[serde(default = "default_lang")]
    pub current_lang: String,
    #[serde(default)]
    pub auto_start: bool,
    /// CapsLock як перемикач через клавіатурний хук (без адміна й перезавантаження).
    /// `alias` — старі конфіги мали ключ `remap_capslock` (Scancode Map).
    #[serde(default = "default_capslock_hook", alias = "remap_capslock")]
    pub capslock_hook: bool,
    #[serde(default = "default_sound_enabled")]
    pub sound_enabled: bool,
    /// Версія, яку користувач пропустив у запиті про оновлення (наприклад, "v0.4.1").
    #[serde(default)]
    pub skipped_version: String,
}

fn default_lang() -> String {
    "EN".into()
}
fn default_sound_enabled() -> bool {
    true
}
fn default_capslock_hook() -> bool {
    true
}

/// Каталог для конфігу й логів: %APPDATA%\uk-switcher (не поруч з exe).
/// Поруч з exe писати не можна: у Program Files запис заборонено, а
/// помилки запису раніше тихо ігнорувалися — налаштування не зберігалися.
pub fn config_dir() -> std::path::PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("uk-switcher")
}

pub fn config_path() -> std::path::PathBuf {
    config_dir().join("config.json")
}

pub fn save_config(config: &Config) -> std::io::Result<()> {
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join("config.json"),
        serde_json::to_string_pretty(config)?,
    )
}

/// Запам'ятовує версію, яку користувач попросив пропустити.
/// Читаємо конфіг з диска, щоб не затерти інші поля, що їх міг змінити головний цикл.
pub fn set_skipped_version(tag: &str) -> std::io::Result<()> {
    let (mut cfg, _) = load_config();
    cfg.skipped_version = tag.to_string();
    save_config(&cfg)
}

/// Старе розташування конфіга: поруч з exe (так робила версія 0.2.x).
/// Потрібне лише для одноразової міграції налаштувань.
pub fn legacy_config_path() -> Option<std::path::PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|p| p.join("config.json"))
}

/// Читає конфіг: спочатку нове місце, потім старе (поруч з exe).
/// Якщо знайдено тільки старий — переносить його в %APPDATA%, щоб налаштування
/// (автозапуск, звук) не скинулися в дефолти після оновлення.
/// Повертає (конфіг, чи був битий файл).
pub fn load_config() -> (Config, bool) {
    let default_config = || Config {
        current_lang: default_lang(),
        auto_start: false,
        capslock_hook: default_capslock_hook(),
        sound_enabled: default_sound_enabled(),
        skipped_version: String::new(),
    };

    let new_path = config_path();
    if let Ok(bytes) = fs::read(&new_path) {
        match serde_json::from_slice::<Config>(&bytes) {
            Ok(cfg) => return (cfg, false),
            Err(e) => {
                crate::logging::log_error(&format!(
                    "Не вдалося прочитати конфіг {}: {e}",
                    new_path.display()
                ));
                // Не даємо наступному збереженню затерти оригінал: лишаємо копію .bad
                let bad_path = new_path.with_extension("json.bad");
                if let Err(e) = fs::copy(&new_path, &bad_path) {
                    crate::logging::log_error(&format!(
                        "Не вдалося зберегти копію битого конфіга {}: {e}",
                        bad_path.display()
                    ));
                }
                return (default_config(), true);
            }
        }
    }

    // Нового конфіга немає — пробуємо старий (поруч з exe).
    if let Some(old_path) = legacy_config_path() {
        if let Ok(bytes) = fs::read(&old_path) {
            match serde_json::from_slice::<Config>(&bytes) {
                Ok(cfg) => {
                    // Переносимо в нове місце, щоб наступний запуск уже читав його.
                    if let Err(e) = save_config(&cfg) {
                        crate::logging::log_error(&format!(
                            "Не вдалося перенести старий конфіг {}: {e}",
                            old_path.display()
                        ));
                    }
                    return (cfg, false);
                }
                Err(e) => {
                    crate::logging::log_error(&format!(
                        "Старий конфіг {} пошкоджений: {e}",
                        old_path.display()
                    ));
                    let bad_path = old_path.with_extension("json.bad");
                    if let Err(e) = fs::copy(&old_path, &bad_path) {
                        crate::logging::log_error(&format!(
                            "Не вдалося зберегти копію битого конфіга {}: {e}",
                            bad_path.display()
                        ));
                    }
                    return (default_config(), true);
                }
            }
        }
    }

    (default_config(), false)
}
