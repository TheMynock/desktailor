//! Start the bar with Windows.
//!
//! One value in the user's Run key does it:
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. Windows starts the
//! program when the user signs in.
//!
//! There is no config key for this: the registry is the truth. The settings
//! window reads it, so its switch shows what Windows will do, even when the
//! value was changed somewhere else.

use windows::core::w;
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

/// The Run key, under the current user.
const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// The value name. One bar per user, so one name.
const VALUE: windows::core::PCWSTR = w!("Desktailor");
/// The values older builds wrote, under the old names of the program.
const OLD_VALUES: [windows::core::PCWSTR; 4] = [
    w!("Barscape"),
    w!("Officiumsera"),
    w!("Edgewright"),
    w!("PlasmaPanel"),
];

/// Move the start with Windows setting of an older build to the name used now.
/// Windows would otherwise start the old program file, next to this one.
pub fn migrate_old_name() {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            0,
            KEY_READ | KEY_SET_VALUE,
            &mut key,
        )
        .is_err()
        {
            return;
        }
        for old_name in OLD_VALUES {
            let mut len = 0u32;
            let mut kind = REG_SZ;
            let old = RegQueryValueExW(key, old_name, None, Some(&mut kind), None, Some(&mut len));
            if old.is_err() {
                continue;
            }
            // The old value names the old program file; point at this one.
            if let Ok(exe) = std::env::current_exe() {
                let data = crt_command(&exe.display().to_string());
                let _ = RegSetValueExW(key, VALUE, 0, REG_SZ, Some(&data));
            }
            let _ = RegDeleteValueW(key, old_name);
        }
        let _ = RegCloseKey(key);
    }
}

/// True when Windows starts this program at sign-in.
pub fn enabled() -> bool {
    command_line().is_some()
}

/// The command Windows runs, if the value is in the Run key.
fn command_line() -> Option<String> {
    unsafe {
        let mut key = HKEY::default();
        let open = RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_READ, &mut key);
        if open.is_err() {
            return None;
        }
        let mut len = 0u32;
        let mut kind = REG_SZ;
        // A first call with no buffer gives the length of the data.
        let probe = RegQueryValueExW(key, VALUE, None, Some(&mut kind), None, Some(&mut len));
        if probe.is_err() || len == 0 {
            let _ = RegCloseKey(key);
            return None;
        }
        let mut data = vec![0u8; len as usize];
        let read = RegQueryValueExW(
            key,
            VALUE,
            None,
            Some(&mut kind),
            Some(data.as_mut_ptr()),
            Some(&mut len),
        );
        let _ = RegCloseKey(key);
        if read.is_err() {
            return None;
        }
        data.truncate(len as usize);
        // REG_SZ is UTF-16 with a zero at the end.
        let mut units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        Some(String::from_utf16_lossy(&units))
    }
}

/// Turn the start with Windows on or off. On stores the path of the program
/// that is running now, so a moved program is set right when it is turned on
/// again.
pub fn set_enabled(on: bool) {
    unsafe {
        let mut key = HKEY::default();
        let open = RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_SET_VALUE, &mut key);
        if let Err(e) = open.ok() {
            crate::warn!("start with Windows: could not open the Run key: {e}");
            return;
        }
        if on {
            match std::env::current_exe() {
                Ok(exe) => {
                    let data = crt_command(&exe.display().to_string());
                    let res = RegSetValueExW(key, VALUE, 0, REG_SZ, Some(&data));
                    if let Err(e) = res.ok() {
                        crate::warn!("start with Windows: could not save the value: {e}");
                    }
                }
                Err(e) => crate::warn!("start with Windows: could not find the program path: {e}"),
            }
        } else {
            let res = RegDeleteValueW(key, VALUE);
            // A value that is not there is already off.
            if res.is_err() && res != ERROR_FILE_NOT_FOUND {
                crate::warn!("start with Windows: could not remove the value: {res:?}");
            }
        }
        let _ = RegCloseKey(key);
    }
}

/// The Run value as Windows takes it: the program path in quotes, and a zero
/// at the end. Quoted, a path with spaces still starts.
fn crt_command(exe: &str) -> Vec<u8> {
    let units: Vec<u16> = format!("\"{exe}\"")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut bytes = Vec::with_capacity(units.len() * 2);
    for u in units {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_value_is_a_quoted_path_with_a_zero() {
        let bytes = crt_command("C:\\Program Files\\panel\\officiumsera.exe");
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let text = String::from_utf16(&units[..units.len() - 1]).unwrap();
        assert_eq!(text, "\"C:\\Program Files\\panel\\officiumsera.exe\"");
        assert_eq!(*units.last().unwrap(), 0, "a zero ends the string");
        assert_eq!(bytes.len(), (text.chars().count() + 1) * 2);
    }
}
