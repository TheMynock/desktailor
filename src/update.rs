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
    /// The `.sha256` file of the program file, when the release has one.
    pub sha_url: String,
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
    let mut sha_url = String::new();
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
        if !asset.is_empty() {
            // The checksum release asset is named after the program file, with
            // `.sha256` after it.
            let want = format!("{}.sha256", asset.to_ascii_lowercase());
            if let Some(a) = list.iter().find(|a| {
                a.get("name")
                    .and_then(|n| n.as_str())
                    .is_some_and(|n| n.to_ascii_lowercase() == want)
            }) {
                sha_url = a
                    .get("browser_download_url")
                    .and_then(|u| u.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }
    }
    Ok(Release {
        version,
        asset,
        url,
        sha_url,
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

/// The other files in the release zip that sit beside the bar program: the
/// hook DLLs (named with their build tag) and the 32-bit helper.
fn is_hook_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (lower.starts_with("desktailor_hook") && lower.ends_with(".dll"))
        || lower == "desktailor_titlebar32.exe"
}

/// The downloaded files of an update, ready to copy in place at restart.
#[derive(Clone)]
struct Prepared {
    exe: PathBuf,
    /// Hook files that the release holds beside the program.
    extra: Vec<PathBuf>,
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
    verify_checksum(&file, &release.sha_url)?;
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
    // A release zip also holds the hook files. Replace them beside the
    // program when they are part of this update, so hook changes arrive with
    // the update. The 32-bit helper sits in a support folder in the zip.
    let search = new_exe.parent().unwrap_or(&dir);
    let mut extra: Vec<PathBuf> = Vec::new();
    find_hook_files(search, &mut extra);
    *PREPARED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Prepared {
        exe: new_exe,
        extra,
        version: release.version,
    });
    Ok(())
}

/// Check the downloaded file against the release's `.sha256` file. A file that
/// does not match is removed and the update stops. A release without a
/// checksum file is not verified; a warning says so in the log.
fn verify_checksum(file: &Path, sha_url: &str) -> Result<(), String> {
    if sha_url.trim().is_empty() {
        crate::warn!("update: the release has no checksum file; the download was not verified");
        return Ok(());
    }
    let out = curl(&[
        "-sS",
        "-f",
        "-L",
        "--max-time",
        "30",
        "-H",
        "User-Agent: Desktailor",
        sha_url,
    ])?;
    let text = String::from_utf8_lossy(&out.stdout);
    let expected = parse_checksum(&text).ok_or("the checksum file has no SHA-256 hash")?;
    let actual = file_sha256(file)?;
    if !sha_matches(&expected, &actual) {
        let _ = std::fs::remove_file(file);
        return Err("the downloaded update does not match its checksum; it was removed".into());
    }
    Ok(())
}

/// The SHA-256 hash in a checksum file: the first word of 64 hex digits, as
/// PowerShell `Get-FileHash` and `sha256sum` write it.
fn parse_checksum(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|word| word.trim_start_matches('*'))
        .find(|word| word.len() == 64 && word.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|word| word.to_ascii_lowercase())
}

fn sha_matches(expected: &str, actual: &str) -> bool {
    expected.trim().eq_ignore_ascii_case(actual.trim())
}

/// The SHA-256 hash of a file, from certutil.exe, which Windows ships.
fn file_sha256(file: &Path) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let out = Command::new("certutil.exe")
        .args(["-hashfile", &file.to_string_lossy(), "SHA256"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run certutil.exe: {e}"))?;
    if !out.status.success() {
        return Err("could not hash the downloaded update".into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    // certutil prints the hash on its own line, between two header lines.
    for line in text.lines() {
        let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.len() == 64 && compact.chars().all(|c| c.is_ascii_hexdigit()) {
            return Ok(compact.to_ascii_lowercase());
        }
    }
    Err("certutil gave no hash".into())
}

/// Start the helper that copies the downloaded files in place after this
/// program exits, then starts the new version. The old files are kept as
/// backups and put back if a copy fails or its size is wrong.
fn apply() -> Result<(), String> {
    let prepared = PREPARED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or("the update has not been downloaded")?;
    let dir = std::env::temp_dir().join("desktailor-update");
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let script = dir.join("apply-update.cmd");
    let text = apply_script(&prepared, &exe, std::process::id());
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

/// The batch script that copies the downloaded files in place after the bar
/// exits. The old hook DLL stays loaded in the programs it skins even after
/// the bar closes, so the old file is renamed first (Windows allows this for
/// a DLL in use) and the new file takes its name. The old files go to
/// `<name>.<pid>.bak` and are put back if any copy fails.
fn apply_script(prepared: &Prepared, exe: &Path, pid: u32) -> String {
    let mut hook_sets = String::new();
    let mut hook_calls = String::new();
    let mut hook_restore = String::new();
    let mut hook_cleanup = String::new();
    for (i, src) in prepared.extra.iter().enumerate() {
        let Some(name) = src.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let dst = exe.with_file_name(name);
        hook_sets.push_str(&format!(
            "set \"HOOKSRC{i}={src}\"\r\nset \"HOOKDST{i}={dst}\"\r\n",
            src = src.display(),
            dst = dst.display()
        ));
        hook_calls.push_str(&format!(
            "call :swap \"%HOOKSRC{i}%\" \"%HOOKDST{i}%\"\r\nif errorlevel 1 goto rollback\r\n"
        ));
        hook_restore.push_str(&format!("call :restore \"%HOOKDST{i}%\"\r\n"));
        hook_cleanup.push_str(&format!(
            "del /f /q \"%HOOKDST{i}%.{pid}.bak\" >nul 2>nul\r\n"
        ));
    }
    format!(
        "@echo off\r\n\
         setlocal\r\n\
         set \"SRC={src}\"\r\n\
         set \"DST={dst}\"\r\n\
         {hook_sets}\n         for /L %%i in (1,1,120) do (\r\n\
         \x20 tasklist /FI \"PID eq {pid}\" 2>nul | find \"{pid}\" >nul\r\n\
         \x20 if errorlevel 1 goto copy\r\n\
         \x20 timeout /t 1 /nobreak >nul\r\n\
         )\r\n\
         :copy\r\n\
         call :swap \"%SRC%\" \"%DST%\"\r\n\
         if errorlevel 1 goto rollback\r\n\
         {hook_calls}\n         start \"\" \"%DST%\"\r\n\
         del /f /q \"%DST%.{pid}.bak\" >nul 2>nul\r\n\
         {hook_cleanup}\n         goto done\r\n\
         :rollback\r\n\
         call :restore \"%DST%\"\r\n\
         {hook_restore}\n         start \"\" \"%DST%\"\r\n\
         goto done\r\n\
         :swap\r\n\
         set /a TRIES=0\r\n\
         :swaploop\r\n\
         set /a TRIES+=1\r\n\
         if not exist \"%~2\" goto swapcopy\r\n\
         move /Y \"%~2\" \"%~2.{pid}.bak\" >nul 2>nul\r\n\
         if not errorlevel 1 goto swapcopy\r\n\
         if %TRIES% GEQ 20 exit /b 1\r\n\
         timeout /t 1 /nobreak >nul\r\n\
         goto swaploop\r\n\
         :swapcopy\r\n\
         copy /Y \"%~1\" \"%~2\" >nul 2>nul\r\n\
         if errorlevel 1 goto swaprestore\r\n\
         for %%A in (\"%~1\") do set \"SRCSIZE=%%~zA\"\r\n\
         for %%A in (\"%~2\") do set \"DSTSIZE=%%~zA\"\r\n\
         if \"%SRCSIZE%\"==\"%DSTSIZE%\" exit /b 0\r\n\
         :swaprestore\r\n\
         if exist \"%~2.{pid}.bak\" del /f /q \"%~2\" >nul 2>nul\r\n\
         if exist \"%~2.{pid}.bak\" move /Y \"%~2.{pid}.bak\" \"%~2\" >nul 2>nul\r\n\
         if exist \"%~2.{pid}.bak\" if not exist \"%~2\" copy /Y \"%~2.{pid}.bak\" \"%~2\" >nul 2>nul\r\n\
         if %TRIES% GEQ 20 exit /b 1\r\n\
         timeout /t 1 /nobreak >nul\r\n\
         goto swaploop\r\n\
         :restore\r\n\
         if not exist \"%~1.{pid}.bak\" exit /b 0\r\n\
         del /f /q \"%~1\" >nul 2>nul\r\n\
         move /Y \"%~1.{pid}.bak\" \"%~1\" >nul 2>nul\r\n\
         if not exist \"%~1\" copy /Y \"%~1.{pid}.bak\" \"%~1\" >nul 2>nul\r\n\
         exit /b 0\r\n\
         :done\r\n\
         del \"%~f0\" >nul 2>nul\r\n",
        src = prepared.exe.display(),
        dst = exe.display(),
        hook_sets = hook_sets,
        hook_calls = hook_calls,
        hook_restore = hook_restore,
        hook_cleanup = hook_cleanup,
        pid = pid
    )
}

/// Add every hook DLL and the 32-bit helper in a folder tree, for an unpacked
/// release.
fn find_hook_files(dir: &Path, out: &mut Vec<PathBuf>) {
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
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_hook_file)
            {
                out.push(path);
            }
        }
    }
}

/// A file with this name in a folder tree, for an unpacked release.
#[cfg(test)]
fn find_named(dir: &Path, wanted: &str) -> Option<PathBuf> {
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(folder) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.file_name().and_then(|name| name.to_str()) == Some(wanted) {
                return Some(path);
            }
        }
    }
    None
}

/// The bar program in an unpacked release. The zip also holds the 32-bit
/// helper program in a support folder, so prefer desktailor.exe and leave
/// the helper out.
fn find_exe(dir: &Path) -> Option<PathBuf> {
    let mut other = None;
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
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| name.to_ascii_lowercase());
                if name.as_deref() == Some("desktailor.exe") {
                    return Some(path);
                }
                if name.as_deref() != Some("desktailor_titlebar32.exe") && other.is_none() {
                    other = Some(path);
                }
            }
        }
    }
    other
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
                {"name": "Desktailor.exe.sha256", "browser_download_url": "https://example.com/Desktailor.exe.sha256"},
                {"name": "desktailor.zip", "browser_download_url": "https://example.com/desktailor.zip"}
            ]
        }"#;
        let release = parse_release(json).unwrap();
        assert_eq!(release.version, "0.5.0");
        assert_eq!(release.asset, "desktailor.exe");
        assert_eq!(release.url, "https://example.com/desktailor.exe");
        assert_eq!(release.sha_url, "https://example.com/Desktailor.exe.sha256");
        assert!(parse_release("{\"tag_name\": \"\"}").is_err());
    }

    #[test]
    fn a_checksum_file_gives_its_hash() {
        let hash = "a".repeat(64);
        // The PowerShell format: the hash alone on its line.
        assert_eq!(parse_checksum(&format!("{hash}\n")), Some(hash.clone()));
        // The sha256sum format: the hash, spaces, then the file name.
        assert_eq!(
            parse_checksum(&format!("{}  desktailor.zip\n", hash.to_ascii_uppercase())),
            Some(hash.clone())
        );
        assert_eq!(parse_checksum("no hash here"), None);
        assert!(sha_matches(&hash, &hash.to_ascii_uppercase()));
        assert!(!sha_matches(&hash, &"b".repeat(64)));
    }

    #[test]
    fn the_update_script_renames_files_before_it_copies_new_ones() {
        let dir = std::env::temp_dir().join(format!("desktailor-script-test-{}", std::process::id()));
        let prepared = Prepared {
            exe: dir.join("unpacked").join("desktailor.exe"),
            extra: vec![
                dir.join("unpacked").join("desktailor_hook.dll"),
                dir.join("unpacked").join("desktailor_hook32.dll"),
                dir.join("unpacked").join("support").join("desktailor_titlebar32.exe"),
            ],
            version: "0.16.2".into(),
        };
        let exe = dir.join("desktailor.exe");
        let script = apply_script(&prepared, &exe, 4242);
        // A hooked program keeps the old DLL open, so the old file must move
        // out of the way before the new file takes its name.
        let move_at = script.find("move /Y \"%~2\" \"%~2.4242.bak\"").unwrap();
        let copy_at = script.find("copy /Y \"%~1\" \"%~2\"").unwrap();
        assert!(move_at < copy_at);
        for path in &prepared.extra {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(script.contains("set \"HOOKDST"));
            assert!(script.contains(name));
        }
        assert!(script.contains(":restore"));
        assert!(script.contains("goto rollback"));
    }

    #[test]
    fn the_unpacked_release_picks_the_bar_program_not_the_helper() {
        let dir = std::env::temp_dir().join(format!("desktailor-exe-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("support")).unwrap();
        let helper = dir.join("support").join("desktailor_titlebar32.exe");
        std::fs::write(&helper, b"helper").unwrap();
        std::fs::write(dir.join("desktailor.exe"), b"bar").unwrap();
        std::fs::write(dir.join("desktailor_hook.dll"), b"hook").unwrap();
        let found = find_exe(&dir).unwrap();
        assert_eq!(found.file_name().unwrap(), "desktailor.exe");
        assert_eq!(
            find_named(&dir, "desktailor_titlebar32.exe").unwrap(),
            helper
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
