//! What a first start copies from Windows: the apps pinned to the taskbar and
//! to the Start menu, and the tray icons the user hid in Windows. A config
//! file is written once, so this runs on the first start, or when the file was
//! deleted.

use std::path::{Path, PathBuf};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_NO_MORE_ITEMS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    REG_SZ,
};

use crate::apps;

/// The apps pinned to the Windows taskbar, as commands for a task list.
pub fn taskbar_pins() -> Vec<String> {
    pins_in(pinned_dir("TaskBar"))
}

/// The apps pinned to the Start menu, as commands for the launcher.
pub fn start_pins() -> Vec<String> {
    pins_in(pinned_dir("StartMenu"))
}

/// One of the two folders Windows keeps pinned shortcuts in.
fn pinned_dir(name: &str) -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    let dir = PathBuf::from(appdata)
        .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned")
        .join(name);
    dir.is_dir().then_some(dir)
}

/// The programs behind the shortcuts in one folder, in the order Windows shows
/// them (by shortcut name). The program file is used, not the shortcut: the
/// task list matches its buttons to windows by the program file.
fn pins_in(dir: Option<PathBuf>) -> Vec<String> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        .collect();
    // Windows shows them in the order of the shortcut names, and it does not
    // care about case.
    files.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    let mut out: Vec<String> = Vec::new();
    for file in files {
        let target = apps::program(&file);
        // A shortcut that points at no program file (a Store app shortcut,
        // say) would become a button that does nothing.
        if target == file {
            continue;
        }
        let text = target.to_string_lossy().into_owned();
        if !out.iter().any(|e| e.eq_ignore_ascii_case(&text)) {
            out.push(text);
        }
    }
    out
}

/// The tray icons the user hid in Windows. Windows 11 keeps them under
/// `Control Panel\NotifyIconSettings`, one key per icon, with `IsPromoted` 0
/// for an icon in the overflow list. Older versions have no such key, so
/// nothing is copied there.
pub fn hidden_tray_icons() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Control Panel\NotifyIconSettings"),
            0,
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return out;
        }
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let status = RegEnumKeyExW(
                key,
                index,
                PWSTR(name.as_mut_ptr()),
                &mut len,
                None,
                PWSTR::null(),
                None,
                None,
            );
            if status == ERROR_NO_MORE_ITEMS || status.is_err() {
                break;
            }
            index += 1;
            let mut sub = HKEY::default();
            if RegOpenKeyExW(key, PCWSTR(name.as_ptr()), 0, KEY_READ, &mut sub).is_err() {
                continue;
            }
            // An icon without the value is one Windows shows: only 0 is hidden.
            if read_u32(sub, w!("IsPromoted")) == Some(0) {
                if let Some(path) = read_string(sub, w!("ExecutablePath")) {
                    let path = expand_vars(&path);
                    // Only a real program file can match a tray icon. Windows
                    // also writes paths with a known folder place holder, such
                    // as `{6D80337-...}\Windhawk\windhawk.exe`.
                    let file = Path::new(&path);
                    if file.is_absolute()
                        && file.exists()
                        && !out.iter().any(|p| p.eq_ignore_ascii_case(&path))
                    {
                        out.push(path);
                    }
                }
            }
            let _ = RegCloseKey(sub);
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// Replace `%NAME%` with the value of the variable. A name that is not there
/// stays as it is written.
fn expand_vars(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        match std::env::var(name) {
            Ok(value) => out.push_str(&value),
            Err(_) => {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Read a value of a key, as it is stored. A first call with no buffer gives
/// its length.
fn read_value(key: HKEY, name: PCWSTR) -> Option<Vec<u8>> {
    unsafe {
        let mut len = 0u32;
        let mut kind = REG_SZ;
        if RegQueryValueExW(key, name, None, Some(&mut kind), None, Some(&mut len)).is_err()
            || len == 0
        {
            return None;
        }
        let mut data = vec![0u8; len as usize];
        let mut read = len;
        if RegQueryValueExW(
            key,
            name,
            None,
            Some(&mut kind),
            Some(data.as_mut_ptr()),
            Some(&mut read),
        )
        .is_err()
        {
            return None;
        }
        data.truncate(read as usize);
        Some(data)
    }
}

fn read_string(key: HKEY, name: PCWSTR) -> Option<String> {
    let data = read_value(key, name)?;
    // A string value is UTF-16 with a zero at the end.
    let mut units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    if units.is_empty() {
        return None;
    }
    Some(String::from_utf16_lossy(&units))
}

fn read_u32(key: HKEY, name: PCWSTR) -> Option<u32> {
    let data = read_value(key, name)?;
    Some(u32::from_le_bytes(data.get(0..4)?.try_into().ok()?))
}

/// Copy what Windows has into a config file that was just written. A list is
/// written only when it found something, so a config with nothing to copy
/// stays as the default file.
pub fn from_windows(path: &Path) {
    let taskbar = taskbar_pins();
    let start = start_pins();
    let hidden = hidden_tray_icons();
    if taskbar.is_empty() && start.is_empty() && hidden.is_empty() {
        return;
    }
    write_lists(path, &taskbar, &start, &hidden);
    crate::warn!(
        "first run: copied {} taskbar pin(s), {} Start menu pin(s), {} hidden tray icon(s)",
        taskbar.len(),
        start.len(),
        hidden.len()
    );
}

/// Write the three lists into the config file, each one only when it has
/// entries. The lists belong to the whole program, so they are the shared
/// tables.
pub fn write_lists(path: &Path, taskbar: &[String], start: &[String], hidden: &[String]) {
    if !taskbar.is_empty() {
        if let Err(e) = crate::config::set_task_pins(path, taskbar) {
            crate::warn!("first run: could not save the taskbar pins: {e}");
        }
    }
    if !start.is_empty() {
        if let Err(e) = crate::config::set_launcher_list(path, "pinned", start) {
            crate::warn!("first run: could not save the Start menu pins: {e}");
        }
    }
    if !hidden.is_empty() {
        let lists: [(&str, Vec<String>); 1] = [("hidden", hidden.to_vec())];
        if let Err(e) = crate::config::set_shared_lists(path, "tray", &lists) {
            crate::warn!("first run: could not save the hidden tray icons: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variable_in_a_hidden_icon_path_is_replaced() {
        let path = std::env::var("PATH").unwrap();
        assert_eq!(expand_vars("%PATH%\\x"), format!("{path}\\x"));
        assert_eq!(expand_vars("no variables"), "no variables");
        // A name that is not a variable stays as written.
        assert_eq!(expand_vars("%NOT_A_REAL_VAR%\\x"), "%NOT_A_REAL_VAR%\\x");
    }

    #[test]
    fn the_first_run_lists_go_into_the_shared_tables() {
        let path = std::env::temp_dir().join("officiumsera_test_import.toml");
        std::fs::write(&path, crate::config::DEFAULT_CONFIG).unwrap();
        write_lists(
            &path,
            &[r"C:\apps\one.exe".to_string()],
            &[r"C:\apps\two.exe".to_string()],
            &[r"C:\apps\three.exe".to_string()],
        );
        let c = crate::config::Config::load(&path).unwrap();
        // Every bar's task list reads the shared pins and the shared order.
        assert_eq!(c.bars[0].tasks.pinned, vec![r"C:\apps\one.exe".to_string()]);
        assert_eq!(
            c.bars[0].launcher.pinned,
            vec![r"C:\apps\two.exe".to_string()]
        );
        assert_eq!(c.tray.hidden, vec![r"C:\apps\three.exe".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn nothing_found_writes_nothing() {
        let path = std::env::temp_dir().join("officiumsera_test_import_empty.toml");
        std::fs::write(&path, crate::config::DEFAULT_CONFIG).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        write_lists(&path, &[], &[], &[]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        let _ = std::fs::remove_file(&path);
    }
}
