use std::fs;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Config {
    #[serde(default = "default_lang")]
    pub current_lang: String,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub remap_capslock: bool,
    #[serde(default = "default_sound_enabled")]
    pub sound_enabled: bool,
}

fn default_lang() -> String { "EN".into() }
fn default_sound_enabled() -> bool { true }

pub fn save_config(config: &Config) -> std::io::Result<()> {
    let path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join("config.json")))
        .unwrap_or_else(|| dirs::config_dir().unwrap().join("uk-switcher/config.json"));
    fs::write(path, serde_json::to_string_pretty(config)?)
}
