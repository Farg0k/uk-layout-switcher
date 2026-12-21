use anyhow::{bail, Context, Result};

pub fn set_auto_start(enable: bool) -> Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::*;

    let key_path = windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

    let mut app_name_wide: Vec<u16> = crate::APP_NAME.encode_utf16().collect();
    app_name_wide.push(0);

    let exe_path =
        std::env::current_exe().context("Не вдалося отримати шлях до виконуваного файлу")?;
    let exe_path_quoted = format!("\"{}\"", exe_path.to_string_lossy());
    let mut exe_path_wide: Vec<u16> = exe_path_quoted.encode_utf16().collect();
    exe_path_wide.push(0);

    // SAFETY: Win32 Registry API для автозапуску.
    unsafe {
        let mut h_key = Default::default();
        let open_result = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_path.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut h_key,
        );

        if open_result != ERROR_SUCCESS {
            bail!(
                "Не вдалося відкрити ключ реєстру автозапуску (код {})",
                open_result.0
            );
        }

        if enable {
            let set_result = RegSetValueExW(
                h_key,
                PCWSTR(app_name_wide.as_ptr()),
                0,
                REG_SZ,
                Some(std::slice::from_raw_parts(
                    exe_path_wide.as_ptr() as *const u8,
                    exe_path_wide.len() * 2,
                )),
            );
            let _ = RegCloseKey(h_key);
            if set_result != ERROR_SUCCESS {
                bail!(
                    "Не вдалося записати значення автозапуску (код {})",
                    set_result.0
                );
            }
        } else {
            let del_result = RegDeleteValueW(h_key, PCWSTR(app_name_wide.as_ptr()));
            let _ = RegCloseKey(h_key);
            if del_result != ERROR_SUCCESS && del_result.0 != 2 {
                // 2 = ERROR_FILE_NOT_FOUND
                bail!(
                    "Не вдалося видалити значення автозапуску (код {})",
                    del_result.0
                );
            }
        }
    }
    Ok(())
}
