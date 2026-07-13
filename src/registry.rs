use anyhow::{Result, bail, Context};

pub fn set_auto_start(enable: bool) -> Result<()> {
    use windows::Win32::System::Registry::*;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::core::PCWSTR;

    let key_path = windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    
    let mut app_name_wide: Vec<u16> = crate::APP_NAME.encode_utf16().collect();
    app_name_wide.push(0);

    let exe_path = std::env::current_exe().context("Не вдалося отримати шлях до виконуваного файлу")?;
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
            bail!("Не вдалося відкрити ключ реєстру автозапуску (код {})", open_result.0);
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
                bail!("Не вдалося записати значення автозапуску (код {})", set_result.0);
            }
        } else {
            let del_result = RegDeleteValueW(h_key, PCWSTR(app_name_wide.as_ptr()));
            let _ = RegCloseKey(h_key);
            if del_result != ERROR_SUCCESS && del_result.0 != 2 { // 2 = ERROR_FILE_NOT_FOUND
                bail!("Не вдалося видалити значення автозапуску (код {})", del_result.0);
            }
        }
    }
    Ok(())
}

pub fn set_capslock_remap(enable: bool) -> Result<()> {
    use windows::Win32::System::Registry::*;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::core::PCWSTR;

    let key_path = windows::core::w!("SYSTEM\\CurrentControlSet\\Control\\Keyboard Layout");
    let value_name = windows::core::w!("Scancode Map");
    
    // SAFETY: Win32 Registry API для запису/видалення Scancode Map.
    // Потребує права адміністратора для HKEY_LOCAL_MACHINE.
    unsafe {
        let mut h_key = Default::default();
        
        let open_result = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key_path.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut h_key,
        );

        if open_result != ERROR_SUCCESS {
            bail!("Не вдалося відкрити ключ реєстру (код {}: потрібні права Адміністратора?)", open_result.0);
        }

        if enable {
            let data: [u8; 20] = [
                0x00, 0x00, 0x00, 0x00, 
                0x00, 0x00, 0x00, 0x00, 
                0x02, 0x00, 0x00, 0x00, 
                0x76, 0x00, 0x3a, 0x00, 
                0x00, 0x00, 0x00, 0x00  
            ];

            let set_result = RegSetValueExW(
                h_key,
                PCWSTR(value_name.as_ptr()),
                0,
                REG_BINARY,
                Some(&data),
            );
            
            if set_result != ERROR_SUCCESS {
                let _ = RegCloseKey(h_key);
                bail!("Не вдалося записати значення (код {})", set_result.0);
            }
        } else {
            let del_result = RegDeleteValueW(h_key, PCWSTR(value_name.as_ptr()));
            if del_result != ERROR_SUCCESS && del_result.0 != 2 {
                let _ = RegCloseKey(h_key);
                bail!("Не вдалося видалити значення (код {})", del_result.0);
            }
        }

        let close_result = RegCloseKey(h_key);
        if close_result != ERROR_SUCCESS {
            bail!("Не вдалося закрити ключ реєстру (код {})", close_result.0);
        }
    }
    Ok(())
}

pub fn get_capslock_remap_status() -> bool {
    use windows::Win32::System::Registry::*;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::core::PCWSTR;

    let key_path = windows::core::w!("SYSTEM\\CurrentControlSet\\Control\\Keyboard Layout");
    let value_name = windows::core::w!("Scancode Map");

    // SAFETY: Win32 Registry API для читання Scancode Map (KEY_READ).
    unsafe {
        let mut h_key = Default::default();
        
        let open_result = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key_path.as_ptr()),
            0,
            KEY_READ,
            &mut h_key,
        );

        if open_result != ERROR_SUCCESS {
            return false;
        }

        let mut data: [u8; 20] = [0; 20];
        let mut data_len: u32 = 20;

        let query_result = RegQueryValueExW(
            h_key,
            PCWSTR(value_name.as_ptr()),
            None,
            None,
            Some(data.as_mut_ptr()),
            Some(&mut data_len as *mut u32),
        );

        let _ = RegCloseKey(h_key);

        if query_result != ERROR_SUCCESS || data_len != 20 {
            return false; 
        }

        let expected_data: [u8; 20] = [
            0x00, 0x00, 0x00, 0x00, 
            0x00, 0x00, 0x00, 0x00, 
            0x02, 0x00, 0x00, 0x00, 
            0x76, 0x00, 0x3a, 0x00, 
            0x00, 0x00, 0x00, 0x00  
        ];

        data == expected_data
    }
}
