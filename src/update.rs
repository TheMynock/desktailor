//! Update check and self-update from GitHub releases.
//!
//! The checker asks the GitHub API for the latest release of `REPO`. It uses
//! `curl.exe`, which Windows 10 and 11 ship, so the program needs no extra
//! library and follows GitHub's download redirects on its own.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// The GitHub repository that hosts releases, as "owner/name". Fill this in
/// when the repository exists; an empty value turns update checks off.
const REPO: &str = "TheMynock/desktailor";

/// Windows' flag to start a helper program without a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub asset: String,
    pub url: String,
}

struct State {
    text: String,
    release: Option<Release>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn configured() -> Option<&'static str> {
    let repo = REPO.trim();
    if repo.is_empty() {
        None
    } else {
        Some(repo)
    }
}

/// The version of this program.
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn set_state(state: State) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(state);
}

/// What the About page says about updates, without asking GitHub first.
pub fn status_text() -> String {
    if configured().is_none() {
        return "Update checks are not set up for this build yet.".to_string();
    }
    match STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(state) => state.text.clone(),
        None => "Updates have not been checked yet.".to_string(),
    }
}

/// The newer release that is ready to install, if one was found.
pub fn available() -> Option<Release> {
    STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|state| state.release.clone())
}

/// Run `curl.exe` with no window and return what it printed.
fn curl(args: &[&str]) -> Result<std::process::Output, String> {
    use std::os::windows::process::CommandExt;
    let out = Command::new("curl.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run curl.exe: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("the server answered {}", out.status)
        } else {
            err
        });
    }
    Ok(out)
}

fn api_url(repo: &str) -> String {
    format!("https://api.github.com/repos/{repo}/releases/latest")
}

/// Read the latest-release answer of the GitHub API.
fn parse_release(json: &str) -> Result<Release, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("the answer does not read: {e}"))?;
    let tag = value
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag.is_empty() {
        return Err("the release has no version tag".into());
    }
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let mut asset = String::new();
    let mut url = String::new();
    if let Some(list) = value.get("assets").and_then(|v| v.as_array()) {
        let is_exe = |a: &&serde_json::Value| {
            a.get("name")
                .and_then(|n| n.as_str())
                .is_some_and(|n| n.to_ascii_lowercase().ends_with(".exe"))
        };
        let is_zip = |a: &&serde_json::Value| {
            a.get("name")
                .and_then(|n| n.as_str())
                .is_some_and(|n| n.to_ascii_lowercase().ends_with(".zip"))
        };
        let pick = list
            .iter()
            .find(is_exe)
            .or_else(|| list.iter().find(is_zip))
            .or_else(|| list.first());
        if let Some(a) = pick {
            asset = a
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            url = a
                .get("browser_download_url")
                .and_then(|u| u.as_str())
                .unwrap_or("")
                .to_string();
        }
    }
    Ok(Release {
        version,
        asset,
        url,
    })
}

fn version_parts(version: &str) -> Vec<u32> {
    let core = version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let mut parts: Vec<u32> = core
        .split('.')
        .map(|p| p.parse::<u32>().unwrap_or(0))
        .collect();
    while parts.len() < 3 {
        parts.push(0);
    }
    parts
}

/// True when `remote` is a newer version than `local`.
fn is_newer(remote: &str, local: &str) -> bool {
    version_parts(remote) > version_parts(local)
}

/// Ask GitHub for the latest release and keep the answer for the About page.
pub fn check_now() -> String {
    let Some(repo) = configured() else {
        let text = "Update checks are not set up for this build yet.".to_string();
        set_state(State {
            text: text.clone(),
            release: None,
        });
        return text;
    };
    let url = api_url(repo);
    let result = curl(&[
        "-sS",
        "-f",
        "-L",
        "--max-time",
        "20",
        "-H",
        "User-Agent: Desktailor",
        "-H",
        "Accept: application/vnd.github+json",
        &url,
    ])
    .and_then(|out| parse_release(&String::from_utf8_lossy(&out.stdout)));
    match result {
        Ok(release) => {
            if is_newer(&release.version, current_version()) {
                let text = format!(
                    "Version {} is available. You have {}.",
                    release.version,
                    current_version()
                );
                set_state(State {
                    text: text.clone(),
                    release: Some(release),
                });
                text
            } else {
                let text = format!("You have the latest version ({}).", current_version());
                set_state(State {
                    text: text.clone(),
                    release: None,
                });
                text
            }
        }
        Err(e) => {
            let text = format!("Could not check for updates: {e}");
            set_state(State {
                text: text.clone(),
                release: None,
            });
            text
        }
    }
}

/// The downloaded files of an update, ready to copy in place at restart.
#[derive(Clone)]
struct Prepared {
    exe: PathBuf,
    dll: Option<PathBuf>,
    version: String,
}

/// The update that is downloaded and waiting for a restart, if any.
static PREPARED: Mutex<Option<Prepared>> = Mutex::new(None);
/// One download at a time: the startup check and the button may ask together.
static PREPARING: Mutex<()> = Mutex::new(());

/// The new version that is downloaded and waiting for a restart.
pub fn restart_ready() -> Option<String> {
    PREPARED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|p| p.version.clone())
}

/// Check once at startup, off the main thread, so the bars start at once.
/// When `automatic` is true, a newer version is also downloaded, so the
/// restart dialog can offer it.
pub fn check_at_startup(automatic: bool) {
    if configured().is_none() {
        return;
    }
    let _ = std::thread::spawn(move || {
        check_now();
        if automatic && available().is_some() {
            if let Err(e) = prepare() {
                crate::warn!("update: could not download the update: {e}");
            }
        }
    });
}

/// Download the newer release into the update folder and unpack it, so it is
/// ready to copy in place. A second call keeps the files already there.
fn prepare() -> Result<(), String> {
    let _guard = PREPARING.lock().unwrap_or_else(|e| e.into_inner());
    if PREPARED.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        return Ok(());
    }
    let release = available().ok_or("there is no update to install")?;
    if release.url.trim().is_empty() {
        return Err("the release has no program file".into());
    }
    let dir = std::env::temp_dir().join("desktailor-update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = if release.asset.trim().is_empty() {
        "update.exe".to_string()
    } else {
        release.asset.clone()
    };
    let file = dir.join(&name);
    let file_arg = file.to_string_lossy().to_string();
    curl(&[
        "-sS",
        "-f",
        "-L",
        "--max-time",
        "300",
        "-H",
        "User-Agent: Desktailor",
        "-o",
        &file_arg,
        &release.url,
    ])?;
    let new_exe = if name.to_ascii_lowercase().ends_with(".zip") {
        let unpacked = dir.join("unpacked");
        std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
        use std::os::windows::process::CommandExt;
        let status = Command::new("tar.exe")
            .args(["-xf", &file_arg, "-C", &unpacked.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("could not unpack the update".into());
        }
        find_exe(&unpacked).ok_or("the update has no program file")?
    } else {
        file
    };
    // A release zip also holds the hook DLL. Replace it beside the program
    // when it is part of this update, so hook changes arrive with the update.
    let new_dll = new_exe.with_file_name("officiumsera_hook.dll");
    let new_dll = new_dll.is_file().then_some(new_dll);
    *PREPARED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Prepared {
        exe: new_exe,
        dll: new_dll,
        version: release.version,
    });
    Ok(())
}

/// Start the helper that copies the downloaded files in place after this
/// program exits, then starts the new version.
fn apply() -> Result<(), String> {
    let prepared = PREPARED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or("the update has not been downloaded")?;
    let dir = std::env::temp_dir().join("desktailor-update");
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let script = dir.join("apply-update.cmd");
    let pid = std::process::id();
    let dll_sets = match &prepared.dll {
        Some(dll) => {
            let dst = exe.with_file_name("officiumsera_hook.dll");
            format!(
                "set \"DLLSRC={src}\"\r\nset \"DLLDST={dst}\"\r\n",
                src = dll.display(),
                dst = dst.display()
            )
        }
        None => String::new(),
    };
    let text = format!(
        "@echo off\r\n\
         setlocal\r\n\
         set \"SRC={src}\"\r\n\
         set \"DST={dst}\"\r\n\
         {dll_sets}\
         for /L %%i in (1,1,120) do (\r\n\
         \x20 tasklist /FI \"PID eq {pid}\" 2>nul | find \"{pid}\" >nul\r\n\
         \x20 if errorlevel 1 goto copy\r\n\
         \x20 timeout /t 1 /nobreak >nul\r\n\
         )\r\n\
         :copy\r\n\
         copy /Y \"%SRC%\" \"%DST%\" >nul\r\n\
         if defined DLLSRC copy /Y \"%DLLSRC%\" \"%DLLDST%\" >nul\r\n\
         start \"\" \"%DST%\"\r\n\
         del \"%~f0\"\r\n",
        src = prepared.exe.display(),
        dst = exe.display(),
        dll_sets = dll_sets,
        pid = pid
    );
    std::fs::write(&script, text).map_err(|e| e.to_string())?;
    use std::os::windows::process::CommandExt;
    Command::new("cmd.exe")
        .arg("/C")
        .arg(&script)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start the update helper: {e}"))?;
    Ok(())
}

/// Download the newer release and start a small helper that replaces the
/// program and hook files after it exits, then starts the new version.
pub fn install() -> Result<(), String> {
    prepare()?;
    apply()
}

/// The first .exe in a folder tree, for an unpacked release.
fn find_exe(dir: &Path) -> Option<PathBuf> {
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(folder) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            {
                return Some(path);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_tag_is_an_update() {
        assert!(is_newer("v0.5.0", "0.4.0"));
        assert!(is_newer("0.4.1", "0.4.0"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("v0.4.0", "0.4.0"));
        assert!(!is_newer("0.3.9", "0.4.0"));
    }

    #[test]
    fn the_latest_release_picks_the_program_file() {
        let json = r#"{
            "tag_name": "v0.5.0",
            "assets": [
                {"name": "notes.txt", "browser_download_url": "https://example.com/notes.txt"},
                {"name": "desktailor.exe", "browser_download_url": "https://example.com/desktailor.exe"},
                {"name": "desktailor.zip", "browser_download_url": "https://example.com/desktailor.zip"}
            ]
        }"#;
        let release = parse_release(json).unwrap();
        assert_eq!(release.version, "0.5.0");
        assert_eq!(release.asset, "desktailor.exe");
        assert_eq!(release.url, "https://example.com/desktailor.exe");
        assert!(parse_release("{\"tag_name\": \"\"}").is_err());
    }
}
