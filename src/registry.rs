use anyhow::{Result, bail};
use winreg::{RegKey, enums::*};

pub fn set_auto_start(enable: bool) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let run_key = hkcu.open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_WRITE)?;
    let exe_path = std::env::current_exe()?;
    let exe_path_quoted = format!("\"{}\"", exe_path.to_string_lossy());
    if enable { run_key.set_value(crate::APP_NAME, &exe_path_quoted)?; } 
    else { let _ = run_key.delete_value(crate::APP_NAME); }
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
