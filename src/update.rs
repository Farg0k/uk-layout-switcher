//! Оновлення з GitHub Releases: перевірка версії, завантаження exe, звірка SHA256,
//! підміна себе і перезапуск.
//!
//! Логіка побудована так, щоб її можна було перевірити тестами: чиста частина
//! (розбір версії, порівняння, вибір asset) відокремлена від мережі й файлів.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const REPO: &str = "Farg0k/uk-layout-switcher";
const API_LATEST: &str = "https://api.github.com/repos/Farg0k/uk-layout-switcher/releases/latest";
// REPO лишається для документації/майбутніх посилань; URL API зашитий явно.
const _: () = assert!(!REPO.is_empty());
const USER_AGENT: &str = "uk-layout-switcher";

/// Публічний ключ ed25519 (hex), яким підписується кожен реліз.
/// Приватний ключ зберігається тільки в GitHub Secrets і ніколи не потрапляє в репо.
/// Підпис захищає від підміни релізу: SHA256 береться з того самого релізу, тож
/// хто зможе опублікувати реліз, замінить і хеш. Підпис — ні.
pub const UPDATE_PUBKEY_HEX: &str =
    "d3b5c5bbec8f8c494b334051e7ca3c7d1feec23d7a73d310cd0df1d6d4347522";

/// Перевіряє ed25519-підпис `sig_hex` над `data` вбудованим публічним ключем.
pub fn verify_signature(data: &[u8], sig_hex: &str) -> bool {
    use ed25519_dalek::{Signature, VerifyingKey};

    let Ok(pk_bytes) = hex_decode(UPDATE_PUBKEY_HEX) else {
        return false;
    };
    let Ok(pk_arr) = <[u8; 32]>::try_from(pk_bytes.as_slice()) else {
        return false;
    };
    let Ok(pk) = VerifyingKey::from_bytes(&pk_arr) else {
        return false;
    };
    let Ok(sig_bytes) = hex_decode(sig_hex) else {
        return false;
    };
    let Ok(sig) = Signature::from_slice(&sig_bytes) else {
        return false;
    };
    pk.verify_strict(data, &sig).is_ok()
}

fn hex_decode(s: &str) -> Result<Vec<u8>, ()> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return Err(());
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| ()))
        .collect()
}

/// Завантажувати exe дозволено лише з релізів цього репозиторію на github.com:
/// URL береться з JSON відповіді API, тож перевіряємо, куди саме він веде.
pub fn is_trusted_url(url: &str) -> bool {
    let prefix = format!("https://github.com/{REPO}/releases/download/").to_ascii_lowercase();
    url.to_ascii_lowercase().starts_with(&prefix)
}

/// Не даємо запустити дві перевірки/завантаження одночасно (подвійний клік по меню).
static CHECK_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

struct CheckGuard;

impl Drop for CheckGuard {
    fn drop(&mut self) {
        CHECK_IN_PROGRESS.store(false, Ordering::SeqCst);
    }
}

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
    if !is_trusted_url(&info.exe_url) {
        anyhow::bail!("Підозріле посилання на завантаження: {}", info.exe_url);
    }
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
    // За замовчуванням ureq 3 обмежує тіло 10 МБ: exe з rustls уже поруч із цим порогом,
    // і оновлення ламалося б без зрозумілої причини.
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()?;

    let actual = sha256_hex(&bytes);
    if actual != expected {
        anyhow::bail!("SHA256 не збігається: очікувалось {expected}, отримано {actual}");
    }

    // Підпис ed25519 над байтами exe: захищає від підміни релізу.
    let sig_url = format!("{}.sig", info.exe_url);
    let mut sig_resp = agent.get(&sig_url).call()?;
    let sig_text = sig_resp.body_mut().read_to_string()?;
    if !verify_signature(&bytes, &sig_text) {
        anyhow::bail!("Підпис релізу не збігається: оновлення відхилено");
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
    if let Err(e) = fs::rename(current_exe, &old) {
        // Наприклад, Program Files без прав запису: не лишаємо завантажений файл на диску.
        let _ = fs::remove_file(new_exe);
        return Err(e.into());
    }
    if let Err(e) = fs::rename(new_exe, current_exe) {
        // Відкат: повертаємо старий exe на місце.
        let _ = fs::rename(&old, current_exe);
        let _ = fs::remove_file(new_exe);
        return Err(e.into());
    }
    // `--restarted`: новий процес трохи почекає на м'ютекс одного екземпляра, який ще тримає
    // цей процес, інакше він міг би вирішити, що програма вже запущена, і одразу вийти.
    std::process::Command::new(current_exe)
        .arg("--restarted")
        .spawn()?;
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
        MessageBoxW, IDCANCEL, IDNO, IDYES, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST,
        MB_YESNOCANCEL,
    };

    let text = format!(
        "Доступна нова версія {tag}.\n\nТак — оновити зараз\nНі — пізніше\nСкасувати — пропустити цю версію"
    );
    // SAFETY: MessageBoxW — штатний Win32 виклик; рядки живуть до кінця виклику.
    // MB_TOPMOST | MB_SETFOREGROUND: вікно створюється з фонового потоку без власника
    // і інакше могло б з'явитися позаду інших вікон.
    let result = unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from("UK Layout Switcher"),
            MB_YESNOCANCEL | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND,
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

/// Просте інформаційне вікно (ручна перевірка: «остання версія», помилки встановлення).
fn notify(text: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
    };
    // SAFETY: MessageBoxW — штатний Win32 виклик; рядки живуть до кінця виклику.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from("UK Layout Switcher"),
            MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND,
        );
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
    if CHECK_IN_PROGRESS.swap(true, Ordering::SeqCst) {
        return Ok(None);
    }
    let _guard = CheckGuard;

    let info = match fetch_latest() {
        Ok(info) => info,
        Err(e) => {
            // Автоперевірка при старті мовчить (може не бути інтернету), ручна — пояснює.
            if manual {
                notify(&format!("Не вдалося перевірити оновлення:\n{e}"));
            }
            return Err(e);
        }
    };
    if manual && !is_newer(current_version, &info.tag) {
        notify(&format!("У вас остання версія ({current_version})."));
        return Ok(None);
    }
    if !should_offer(current_version, &info.tag, skipped_version, manual) {
        return Ok(None);
    }
    match ask_user(&info.tag) {
        Decision::Update => {}
        Decision::Later => return Ok(None),
        Decision::Skip => {
            crate::state::send_user_event(crate::state::UserEvent::SkippedVersion(
                info.tag.clone(),
            ));
            return Ok(None);
        }
    }
    let current_exe = std::env::current_exe()?;
    // Користувач уже сказав «Так»: помилку (немає прав запису, обрив мережі) показуємо,
    // а не ховаємо в error.log.
    if let Err(e) = download_release(&info, &current_exe)
        .and_then(|new_exe| apply_and_restart(&new_exe, &current_exe))
    {
        notify(&format!("Не вдалося встановити оновлення:\n{e}"));
        return Err(e);
    }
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
    fn accepts_a_real_signature() {
        // Вектор: openssl pkeyutl -sign -inkey <priv> -rawin над b"hello".
        let sig = "17f34f274c6894b56b2d90e5f4aab0b18904dd1a4deaeec2bff2910266c994afaf9f43cb5eb6a65134bfdefe08dba0bf6c3fdcc5720e0d2e0e6b917e6ec73209";
        assert!(verify_signature(b"hello", sig));
        // Той самий підпис над іншими даними — не проходить.
        assert!(!verify_signature(b"hell0", sig));
    }

    #[test]
    fn rejects_bad_signatures() {
        // Порожній/сміттєвий підпис — не проходить.
        assert!(!verify_signature(b"hello", ""));
        assert!(!verify_signature(b"hello", "zzzz"));
        assert!(!verify_signature(b"hello", &"00".repeat(64)));
    }

    #[test]
    fn hex_decode_works() {
        assert_eq!(hex_decode("00ff10").unwrap(), vec![0x00, 0xff, 0x10]);
        assert!(hex_decode("0").is_err());
        assert!(hex_decode("zz").is_err());
    }

    #[test]
    fn trusts_only_release_urls_of_this_repo() {
        assert!(is_trusted_url(
            "https://github.com/Farg0k/uk-layout-switcher/releases/download/v0.4.5/uk-layout-switcher.exe"
        ));
        assert!(!is_trusted_url(
            "https://example.com/uk-layout-switcher.exe"
        ));
        assert!(!is_trusted_url(
            "http://github.com/Farg0k/uk-layout-switcher/releases/download/v1/x.exe"
        ));
        assert!(!is_trusted_url(
            "https://github.com.evil.example/Farg0k/uk-layout-switcher/releases/download/v1/x.exe"
        ));
        assert!(!is_trusted_url(
            "https://github.com/someone/else/releases/download/v1/x.exe"
        ));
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
