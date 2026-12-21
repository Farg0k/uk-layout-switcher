//! Оновлення з GitHub Releases: перевірка версії, завантаження exe, звірка SHA256,
//! підміна себе і перезапуск.
//!
//! Логіка побудована так, щоб її можна було перевірити тестами: чиста частина
//! (розбір версії, порівняння, вибір asset) відокремлена від мережі й файлів.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const REPO: &str = "Farg0k/uk-layout-switcher";
const API_LATEST: &str = "https://api.github.com/repos/Farg0k/uk-layout-switcher/releases/latest";
// REPO лишається для документації/майбутніх посилань; URL API зашитий явно.
const _: () = assert!(!REPO.is_empty());
const USER_AGENT: &str = "uk-layout-switcher";

/// Версія з тегу релізу: `v0.3.1` → `(0, 3, 1)`.
/// `None` — тег не схожий на версію.
pub fn parse_version(tag: &str) -> Option<(u64, u64, u64)> {
    let s = tag.trim().trim_start_matches('v');
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Чи `remote` новіша за `current`.
pub fn is_newer(current: &str, remote: &str) -> bool {
    match (parse_version(current), parse_version(remote)) {
        (Some(c), Some(r)) => r > c,
        _ => false,
    }
}

/// Витягує з JSON релізу тег і URL exe-ассета.
/// Розбираємо через serde_json: ручний пошук по дужках ламався на вкладених
/// об'єктах (uploader усередині asset) і не знаходив browser_download_url.
pub fn parse_release(json: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let tag = v.get("tag_name")?.as_str()?.to_string();
    let assets = v.get("assets")?.as_array()?;
    let exe = assets
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some("uk-layout-switcher.exe"))?;
    let url = exe.get("browser_download_url")?.as_str()?.to_string();
    Some((tag, url))
}

/// SHA256 із файлу .sha256 (формат `hash  filename`).
pub fn parse_sha256(text: &str) -> Option<String> {
    let hash = text.split_whitespace().next()?;
    if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(hash.to_ascii_lowercase())
    } else {
        None
    }
}

pub struct ReleaseInfo {
    pub tag: String,
    pub exe_url: String,
}

/// Ходить у GitHub API за останнім релізом. Блокує потік, тому викликати не з хука.
pub fn fetch_latest() -> anyhow::Result<ReleaseInfo> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent(USER_AGENT)
        .build()
        .into();
    let mut resp = agent.get(API_LATEST).call()?;
    let json = resp.body_mut().read_to_string()?;
    let (tag, exe_url) = parse_release(&json)
        .ok_or_else(|| anyhow::anyhow!("Не вдалося розібрати відповідь GitHub"))?;
    Ok(ReleaseInfo { tag, exe_url })
}

/// Завантажує exe і .sha256 у тимчасовий файл поруч з поточним exe.
/// Повертає шлях до завантаженого exe.
pub fn download_release(info: &ReleaseInfo, current_exe: &Path) -> anyhow::Result<PathBuf> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(USER_AGENT)
        .build()
        .into();

    let sha_url = format!("{}.sha256", info.exe_url);
    let mut sha_resp = agent.get(&sha_url).call()?;
    let sha_text = sha_resp.body_mut().read_to_string()?;
    let expected =
        parse_sha256(&sha_text).ok_or_else(|| anyhow::anyhow!("Некоректний формат .sha256"))?;

    let mut resp = agent.get(&info.exe_url).call()?;
    let bytes = resp.body_mut().read_to_vec()?;

    let actual = sha256_hex(&bytes);
    if actual != expected {
        anyhow::bail!("SHA256 не збігається: очікувалось {expected}, отримано {actual}");
    }

    let dir = current_exe.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!("uk-layout-switcher-{}.exe.new", info.tag));
    let mut f = fs::File::create(&tmp)?;
    f.write_all(&bytes)?;
    f.flush()?;
    Ok(tmp)
}

/// SHA256 у hex (крейт `sha2`).
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let out = hasher.finalize();
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// Замінює поточний exe новим і перезапускає програму.
/// Windows не дає перезаписати запущений exe, тому:
/// 1) старий exe перейменовуємо в .old (це дозволено),
/// 2) новий кладемо на його місце,
/// 3) запускаємо новий і виходимо.
///
/// `.old` прибираємо при наступному старті (див. `cleanup_old`).
pub fn apply_and_restart(new_exe: &Path, current_exe: &Path) -> anyhow::Result<()> {
    let old = current_exe.with_extension("exe.old");
    let _ = fs::remove_file(&old);
    fs::rename(current_exe, &old)?;
    if let Err(e) = fs::rename(new_exe, current_exe) {
        // Відкат: повертаємо старий exe на місце.
        let _ = fs::rename(&old, current_exe);
        return Err(e.into());
    }
    std::process::Command::new(current_exe).spawn()?;
    std::process::exit(0);
}

/// Прибирає .old, що лишився від попереднього оновлення.
pub fn cleanup_old(current_exe: &Path) {
    let old = current_exe.with_extension("exe.old");
    let _ = fs::remove_file(old);
}

/// Рішення користувача на запит про оновлення.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// Оновити зараз.
    Update,
    /// Не зараз: спитати при наступному запуску.
    Later,
    /// Пропустити цю версію: більше не питати про неї.
    Skip,
}

/// Чи варто пропонувати оновлення.
/// `skipped` — версія, яку користувач уже пропустив (порожній рядок — немає).
/// При ручному запиті (`manual = true`) пропущена версія теж пропонується.
pub fn should_offer(current: &str, remote: &str, skipped: &str, manual: bool) -> bool {
    if !is_newer(current, remote) {
        return false;
    }
    if !manual && !skipped.is_empty() && parse_version(skipped) == parse_version(remote) {
        return false;
    }
    true
}

/// Показує питання «Оновити зараз?» з кнопками Так / Ні / Скасувати.
/// Так = оновити, Ні = пізніше, Скасувати = пропустити цю версію.
fn ask_user(tag: &str) -> Decision {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDCANCEL, IDNO, IDYES, MB_ICONQUESTION, MB_YESNOCANCEL,
    };

    let text = format!(
        "Доступна нова версія {tag}.\n\nТак — оновити зараз\nНі — пізніше\nСкасувати — пропустити цю версію"
    );
    // SAFETY: MessageBoxW — штатний Win32 виклик; рядки живуть до кінця виклику.
    let result = unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from("UK Layout Switcher"),
            MB_YESNOCANCEL | MB_ICONQUESTION,
        )
    };
    if result == IDYES {
        Decision::Update
    } else if result == IDNO {
        Decision::Later
    } else if result == IDCANCEL {
        Decision::Skip
    } else {
        Decision::Later
    }
}

/// Повний цикл: перевірити, спитати, завантажити, звірити SHA256, підмінити й перезапустити.
/// `Ok(Some(tag))` — оновлення встановлено (виклик не повертається: process::exit).
/// `Ok(None)` — оновлень немає або користувач відмовився.
/// `manual = true` — запущено з меню (тоді питаємо завжди, навіть про пропущену версію).
pub fn check_and_apply(
    current_version: &str,
    skipped_version: &str,
    manual: bool,
) -> anyhow::Result<Option<String>> {
    let info = fetch_latest()?;
    if !should_offer(current_version, &info.tag, skipped_version, manual) {
        return Ok(None);
    }
    match ask_user(&info.tag) {
        Decision::Update => {}
        Decision::Later => return Ok(None),
        Decision::Skip => {
            crate::config::set_skipped_version(&info.tag)?;
            return Ok(None);
        }
    }
    let current_exe = std::env::current_exe()?;
    let new_exe = download_release(&info, &current_exe)?;
    apply_and_restart(&new_exe, &current_exe)?;
    Ok(Some(info.tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(parse_version("v0.3.1"), Some((0, 3, 1)));
        assert_eq!(parse_version("0.3.1"), Some((0, 3, 1)));
        assert_eq!(parse_version("v1.0"), Some((1, 0, 0)));
        assert_eq!(parse_version("nonsense"), None);
        assert_eq!(parse_version("v1.2.3.4"), None);
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.3.1", "v0.3.2"));
        assert!(is_newer("0.3.1", "v0.4.0"));
        assert!(is_newer("0.3.1", "v1.0.0"));
        assert!(!is_newer("0.3.1", "v0.3.1"));
        assert!(!is_newer("0.3.1", "v0.3.0"));
        assert!(!is_newer("0.3.1", "garbage"));
    }

    #[test]
    fn parses_release_json() {
        let json = r#"{"tag_name":"v0.3.2","assets":[{"name":"uk-layout-switcher.exe","browser_download_url":"https://example.com/app.exe"},{"name":"uk-layout-switcher.exe.sha256","browser_download_url":"https://example.com/app.exe.sha256"}]}"#;
        let (tag, url) = parse_release(json).unwrap();
        assert_eq!(tag, "v0.3.2");
        assert_eq!(url, "https://example.com/app.exe");
    }

    #[test]
    fn parses_release_json_with_spaces() {
        let json = r#"{ "tag_name": "v0.4.0", "assets": [ { "name": "uk-layout-switcher.exe", "browser_download_url": "https://example.com/a.exe" } ] }"#;
        let (tag, url) = parse_release(json).unwrap();
        assert_eq!(tag, "v0.4.0");
        assert_eq!(url, "https://example.com/a.exe");
    }

    #[test]
    fn parses_release_json_with_nested_uploader() {
        // Реальна відповідь GitHub: у asset є вкладений об'єкт uploader,
        // і browser_download_url стоїть ПІСЛЯ нього.
        let json = r#"{"tag_name":"v0.4.2","assets":[{"url":"https://api.github.com/x","id":1,"name":"uk-layout-switcher.exe","uploader":{"login":"github-actions[bot]","id":41898282},"browser_download_url":"https://github.com/x/uk-layout-switcher.exe"}]}"#;
        let (tag, url) = parse_release(json).unwrap();
        assert_eq!(tag, "v0.4.2");
        assert_eq!(url, "https://github.com/x/uk-layout-switcher.exe");
    }

    #[test]
    fn parses_release_json_without_exe_asset() {
        let json = r#"{"tag_name":"v0.4.2","assets":[{"name":"other.txt","browser_download_url":"https://example.com/o.txt"}]}"#;
        assert!(parse_release(json).is_none());
    }

    #[test]
    fn offers_only_newer_and_not_skipped() {
        assert!(should_offer("0.4.0", "v0.4.1", "", false));
        assert!(!should_offer("0.4.0", "v0.4.0", "", false));
        // Пропущену версію авто-перевірка не пропонує…
        assert!(!should_offer("0.4.0", "v0.4.1", "v0.4.1", false));
        // …але ручна — так.
        assert!(should_offer("0.4.0", "v0.4.1", "v0.4.1", true));
        // Пропущена 0.4.1 не блокує 0.4.2.
        assert!(should_offer("0.4.0", "v0.4.2", "v0.4.1", false));
    }

    #[test]
    fn parses_sha256_file() {
        let hash = "a".repeat(64);
        assert_eq!(
            parse_sha256(&format!("{hash}  uk-layout-switcher.exe")),
            Some(hash.clone())
        );
        assert_eq!(parse_sha256("not a hash"), None);
        assert_eq!(parse_sha256(""), None);
    }
}
