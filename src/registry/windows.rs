use std::iter::once;

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;

pub fn read_install_path() -> Option<String> {
    let key_paths = [
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Steam App 2141910",
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Steam App 2141910",
    ];
    for key in &key_paths {
        let key_wide: Vec<u16> = key.encode_utf16().chain(once(0)).collect();
        let value_wide: Vec<u16> = "InstallLocation\0".encode_utf16().collect();
        let mut hkey = HKEY::default();

        let result = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR::from_raw(key_wide.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if result != ERROR_SUCCESS {
            continue;
        }

        let mut data_size: u32 = 0;
        let result = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR::from_raw(value_wide.as_ptr()),
                None,
                None,
                None,
                Some(&mut data_size as *mut u32),
            )
        };
        if result == ERROR_SUCCESS && data_size > 0 {
            let len = (data_size / 2) as usize;
            let mut buf = vec![0u16; len];
            let result = unsafe {
                RegQueryValueExW(
                    hkey,
                    PCWSTR::from_raw(value_wide.as_ptr()),
                    None,
                    None,
                    Some(buf.as_mut_ptr() as *mut u8),
                    Some(&mut data_size as *mut u32),
                )
            };
            if result == ERROR_SUCCESS {
                let null_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                let path = String::from_utf16_lossy(&buf[..null_pos]);
                let _ = unsafe { RegCloseKey(hkey) };
                if !path.is_empty() {
                    return Some(path);
                }
            }
        }
        let _ = unsafe { RegCloseKey(hkey) };
    }
    None
}
