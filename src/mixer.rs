//! App sound sessions on the default output: list them, and set the volume
//! and mute of one app. The volume panel shows them (see src/popup.rs).
//!
//! Everything here runs on the UI thread, where COM is started already. Each
//! call reads the sessions again, so an app that starts or stops playing sound
//! shows up or goes away by itself.

use windows::core::Interface;
use windows::Win32::Foundation::BOOL;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

/// One app that plays sound on the default output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSound {
    /// Windows' name for this sound session. It stays the same while the app
    /// runs, so a row can follow its app when the list changes.
    pub id: String,
    /// The program's name, such as "Firefox".
    pub name: String,
    /// The app's volume, 0 to 100.
    pub percent: i32,
    /// True while the app's own sound is muted.
    pub muted: bool,
}

/// The apps that play sound on the default output now, sorted by name.
pub fn sessions() -> Vec<AppSound> {
    let mut out = Vec::new();
    let Some(manager) = manager() else {
        return out;
    };
    unsafe {
        let Ok(list) = manager.GetSessionEnumerator() else {
            return out;
        };
        let Ok(count) = list.GetCount() else {
            return out;
        };
        for i in 0..count {
            let Ok(ctrl) = list.GetSession(i) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            // System sounds belong to Windows itself, not to an app. The call
            // returns S_OK (0) for them and S_FALSE (1) for every other
            // session, and both count as success, so check the code itself.
            if ctrl2.IsSystemSoundsSession().0 == 0 {
                continue;
            }
            let Ok(pid) = ctrl2.GetProcessId() else {
                continue;
            };
            if pid == 0 {
                continue;
            }
            let expired = ctrl
                .GetState()
                .map(|s| s == AudioSessionStateExpired)
                .unwrap_or(false);
            if expired {
                continue;
            }
            let Ok(raw_id) = ctrl2.GetSessionInstanceIdentifier() else {
                continue;
            };
            let id = crate::jumplist::take_string(raw_id);
            if id.is_empty() {
                continue;
            }
            let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            let percent = vol
                .GetMasterVolume()
                .map(|v| (v * 100.0).round() as i32)
                .unwrap_or(0)
                .clamp(0, 100);
            let muted = vol.GetMute().map(|m| m.as_bool()).unwrap_or(false);
            out.push(AppSound {
                id,
                name: app_name(pid),
                percent,
                muted,
            });
        }
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// Set one app's volume, 0 to 100. Returns true when the app was found.
pub fn set_percent(id: &str, percent: i32) -> bool {
    let level = percent.clamp(0, 100) as f32 / 100.0;
    with_session(id, |vol| unsafe {
        let _ = vol.SetMasterVolume(level, std::ptr::null());
    })
}

/// Mute or unmute one app. Returns true when the app was found.
pub fn toggle_mute(id: &str) -> bool {
    with_session(id, |vol| unsafe {
        let muted = vol.GetMute().map(|m| m.as_bool()).unwrap_or(false);
        let _ = vol.SetMute(BOOL(if muted { 0 } else { 1 }), std::ptr::null());
    })
}

/// The sound session manager of the default output now.
fn manager() -> Option<IAudioSessionManager2> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).ok()?;
        Some(manager)
    }
}

/// Find the session with Windows' name `id` and run `f` on its volume.
fn with_session(id: &str, f: impl FnOnce(&ISimpleAudioVolume)) -> bool {
    let Some(manager) = manager() else {
        return false;
    };
    unsafe {
        let Ok(list) = manager.GetSessionEnumerator() else {
            return false;
        };
        let Ok(count) = list.GetCount() else {
            return false;
        };
        for i in 0..count {
            let Ok(ctrl) = list.GetSession(i) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(raw_id) = ctrl2.GetSessionInstanceIdentifier() else {
                continue;
            };
            let this = crate::jumplist::take_string(raw_id);
            if this != id {
                continue;
            }
            let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() else {
                return false;
            };
            f(&vol);
            return true;
        }
    }
    false
}

/// The name a program shows with: its file name without ".exe", with the first
/// letter in upper case. "C:\...\firefox.exe" gives "Firefox".
fn app_name(pid: u32) -> String {
    name_from_path(&crate::processes::path_of(pid), pid)
}

fn name_from_path(path: &str, pid: u32) -> String {
    let stem = std::path::Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => format!("App ({pid})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_path_gives_a_short_name() {
        assert_eq!(name_from_path(r"C:\Program Files\Mozilla Firefox\firefox.exe", 7), "Firefox");
        assert_eq!(name_from_path(r"C:\Windows\System32\notepad.exe", 9), "Notepad");
        assert_eq!(name_from_path("", 42), "App (42)");
    }
}
