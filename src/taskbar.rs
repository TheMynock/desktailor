//! Hiding and restoring the native Windows taskbar.
//!
//! Modes:
//!  * Off      - untouched
//!  * Autohide - ABS_AUTOHIDE set (taskbar still appears on mouse-over)
//!  * Full     - autohide + the taskbar windows hidden, and a WinEvent hook
//!    re-hides them if Explorer shows them again.
//!
//! Crash safety: before changing anything we write the original state to
//! `taskbar_state.txt`. If that file exists at startup, a previous run died
//! without restoring, and `recover_stale_state` puts everything back.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, WaitForSingleObject, CREATE_NEW_PROCESS_GROUP,
    CREATE_NO_WINDOW, INFINITE, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{config_dir, TaskbarMode};

const ABS_AUTOHIDE: usize = 0x1;

/// Native taskbar state before we touched it. usize::MAX = untouched.
static ORIGINAL_STATE: AtomicUsize = AtomicUsize::new(usize::MAX);
/// True while mode == Full; the event hook only acts when this is set.
static HIDE_FULL: AtomicBool = AtomicBool::new(false);
static HOOK: AtomicIsize = AtomicIsize::new(0);
/// True once this run has started its taskbar guard process.
static GUARD_STARTED: AtomicBool = AtomicBool::new(false);

fn state_file() -> std::path::PathBuf {
    config_dir().join("taskbar_state.txt")
}

/// Whether auto-hide was on before this panel changed it. A run that is killed
/// cannot put this back, so the next start reads it.
fn autohide_file() -> std::path::PathBuf {
    config_dir().join("autohide_before.txt")
}

fn record_autohide(state: usize) {
    let on = state & ABS_AUTOHIDE != 0;
    let _ = std::fs::create_dir_all(config_dir());
    let _ = std::fs::write(autohide_file(), if on { "on" } else { "off" });
}

fn forget_autohide() {
    let _ = std::fs::remove_file(autohide_file());
}

/// Turn auto-hide off after a killed run. Does nothing after a clean exit,
/// because a clean exit already did it and removed the note.
///
/// The panel turns auto-hide on only to get the native taskbar out of the way,
/// so it turns it off again when it gives the taskbar back. Keeping the saved
/// value going the other way let one killed run leave auto-hide on for good.
pub fn undo_stale_autohide() {
    let Ok(_note) = std::fs::read_to_string(autohide_file()) else {
        return;
    };
    let mut state = get_state();
    if state & ABS_AUTOHIDE != 0 {
        state &= !ABS_AUTOHIDE;
        set_state(state);
    }
    let _ = std::fs::remove_file(autohide_file());
}

/// The tray module makes a window of the same class as the taskbar, so every
/// lookup here must skip our own windows.
fn is_ours(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid == unsafe { GetCurrentProcessId() }
}

fn class_name_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

unsafe extern "system" fn find_taskbar(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if class_name_of(hwnd) == "Shell_TrayWnd" && !is_ours(hwnd) {
        *(lparam.0 as *mut isize) = hwnd.0 as isize;
        return FALSE;
    }
    TRUE
}

fn primary_taskbar() -> HWND {
    let mut found: isize = 0;
    unsafe {
        let _ = EnumWindows(
            Some(find_taskbar),
            LPARAM(&mut found as *mut isize as isize),
        );
    }
    HWND(found as *mut _)
}

fn is_tray_window(hwnd: HWND) -> bool {
    let name = class_name_of(hwnd);
    name == "Shell_TrayWnd" || name == "Shell_SecondaryTrayWnd"
}

unsafe extern "system" fn enum_tray(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if is_tray_window(hwnd) && !is_ours(hwnd) {
        let cmd = if lparam.0 != 0 { SW_SHOWNA } else { SW_HIDE };
        let _ = ShowWindow(hwnd, cmd);
    }
    TRUE
}

/// Show or hide the primary taskbar and every secondary-monitor taskbar.
pub fn set_tray_windows_visible(visible: bool) {
    unsafe {
        let _ = EnumWindows(Some(enum_tray), LPARAM(visible as isize));
    }
}

fn get_state() -> usize {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) }
}

fn set_state(state: usize) {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: primary_taskbar(),
        lParam: LPARAM(state as isize),
        ..Default::default()
    };
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut abd);
    }
}

/// The saved state text: the taskbar state, then the process id that wrote
/// it on the next line. A guard from an earlier run checks the owner, so a
/// new run's save is never put back under it.
fn state_text_for(state: usize, pid: u32) -> String {
    format!("{state}\n{pid}")
}

fn state_text(state: usize) -> String {
    state_text_for(state, std::process::id())
}

/// The saved state and the process that wrote it. `None` when the text is not
/// a saved state. Files from older builds hold only the state.
fn parse_saved_state(text: &str) -> Option<(usize, Option<u32>)> {
    let mut lines = text.lines();
    let state = lines.next()?.trim().parse::<usize>().ok()?;
    let owner = lines
        .next()
        .and_then(|line| line.trim().parse::<u32>().ok());
    Some((state, owner))
}

/// Remember the pre-change state once, in memory and on disk.
fn record_original() {
    let current = get_state();
    if ORIGINAL_STATE
        .compare_exchange(usize::MAX, current, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let _ = std::fs::create_dir_all(config_dir());
        let _ = std::fs::write(state_file(), state_text(current));
        ensure_guard();
    }
}

/// Start a helper of this same program with `args`, without a window.
fn spawn_helper(args: &[&str]) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0 | CREATE_NEW_PROCESS_GROUP.0)
        .spawn()
        .is_ok()
}

/// Start the small guard process that puts the taskbar back if this program
/// ends without restoring it. It waits for this process and reads the saved
/// state file, so a crash, a kill or "End task" still restores the taskbar.
fn ensure_guard() {
    if GUARD_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    // An intermediate process starts the guard and exits at once, so the guard
    // is not in this program's process tree and "End process tree" misses it.
    let pid = std::process::id().to_string();
    if !spawn_helper(&["--taskbar-guard-spawn", &pid]) {
        // Try again on the next apply instead of giving up for this run.
        GUARD_STARTED.store(false, Ordering::SeqCst);
    }
}

/// Start the guard on its own and exit at once.
pub fn guard_spawn(pid: u32) {
    let pid = pid.to_string();
    let _ = spawn_helper(&["--taskbar-guard", &pid]);
}

/// Try to open the program so the guard can wait for it to end. `Ok(None)`
/// means the program has already ended; `Err(())` means it is still there and
/// cannot be watched.
fn open_to_wait(pid: u32) -> Result<Option<HANDLE>, ()> {
    for attempt in 0..50 {
        match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
            Ok(process) => return Ok(Some(process)),
            Err(e) => {
                let code = e.code().0 as u32 & 0xFFFF;
                // ERROR_INVALID_PARAMETER: no process has this id.
                if code == 87 {
                    return Ok(None);
                }
                // ERROR_ACCESS_DENIED or a lasting error: leave the saved
                // state for the next start to repair.
                if code == 5 || attempt == 49 {
                    return Err(());
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Err(())
}

/// The guard process: wait for the program to end, then put the taskbar back
/// if the state file still says it was changed. It keeps trying for ten
/// minutes while Explorer is down.
///
/// This is a separate helper program made from the same file, run with
/// `--taskbar-guard <pid>`.
pub fn guard_wait(pid: u32) {
    match open_to_wait(pid) {
        Ok(Some(process)) => unsafe {
            let _ = WaitForSingleObject(process, INFINITE);
            let _ = CloseHandle(process);
        },
        // The program ended before the guard could open it: check the file.
        Ok(None) => {}
        Err(()) => return,
    }
    for attempt in 0..600 {
        let Ok(text) = std::fs::read_to_string(state_file()) else {
            // A clean exit removed the file: nothing to put back.
            return;
        };
        let Some((original, owner)) = parse_saved_state(&text) else {
            let _ = std::fs::remove_file(state_file());
            return;
        };
        // A later run wrote the file; it puts the taskbar back itself.
        if owner.is_some_and(|owner| owner != pid) {
            return;
        }
        set_tray_windows_visible(true);
        // Explorer may be down: the taskbar window is missing then, and the
        // request would go nowhere. Keep the file and try again.
        if !primary_taskbar().0.is_null() {
            set_state(original & !ABS_AUTOHIDE);
            if get_state() & ABS_AUTOHIDE == 0 {
                let _ = std::fs::remove_file(state_file());
                let _ = std::fs::remove_file(autohide_file());
                return;
            }
        }
        if attempt == 599 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // id_object 0 == OBJID_WINDOW
    if HIDE_FULL.load(Ordering::SeqCst)
        && id_object == 0
        && !hwnd.0.is_null()
        && is_tray_window(hwnd)
        && !is_ours(hwnd)
        && IsWindowVisible(hwnd).as_bool()
    {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn ensure_hook() {
    if HOOK.load(Ordering::SeqCst) != 0 {
        return;
    }
    unsafe {
        // Runs on this thread's message loop (WINEVENT_OUTOFCONTEXT).
        let h = SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            HMODULE::default(),
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        HOOK.store(h.0 as isize, Ordering::SeqCst);
    }
}

fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// A recording tool, an overlay or a widget can cover the screen and still be
/// see-through. Such a window is no app the panel has to make room for.
fn is_see_through(hwnd: HWND) -> bool {
    let mut alpha = 0u8;
    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS::default();
    let ok = unsafe { GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)) };
    ok.is_ok() && flags.contains(LWA_ALPHA) && alpha < 255
}

unsafe extern "system" fn find_fullscreen(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return TRUE;
    }
    if is_ours(hwnd) || is_tray_window(hwnd) {
        return TRUE;
    }
    let class = class_name_of(hwnd);
    // The desktop and the shell cover their monitor too, but they are no app.
    if matches!(class.as_str(), "Progman" | "WorkerW") {
        return TRUE;
    }
    // Windows keeps a window of this class over the whole screen for the input
    // panel, the Start menu and other shell pieces. None of them is an app.
    if class == "Windows.UI.Core.CoreWindow" {
        return TRUE;
    }
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    // A maximized window that still has a title bar can fill the whole screen
    // when the native taskbar is out of the way, but it is no fullscreen app.
    // A game in "windowed fullscreen" is maximized too, and it has no title bar.
    if IsZoomed(hwnd).as_bool() && style & WS_CAPTION.0 != 0 {
        return TRUE;
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    // Tool windows, overlays and click-through windows are helpers, not apps.
    let skip = WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0;
    if ex & skip != 0 || is_see_through(hwnd) {
        return TRUE;
    }
    let title = window_title(hwnd);
    // Every app the user opens has a title. An overlay often has none.
    if title.is_empty() {
        return TRUE;
    }
    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_err() {
        return TRUE;
    }
    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(mon, &mut info).as_bool() {
        return TRUE;
    }
    // Any screen counts: the bars on the screen the app fills hide, and the
    // bars on the other screens stay.
    let m = info.rcMonitor;
    if rc.left <= m.left && rc.top <= m.top && rc.right >= m.right && rc.bottom >= m.bottom {
        *(lparam.0 as *mut Option<(String, RECT)>) = Some((format!("{class}: {title}"), m));
        return FALSE;
    }
    TRUE
}

/// The window that covers a whole screen, as class and title, if there is one:
/// a game or another app in fullscreen. The panel leaves the desktop
/// alone then: hiding the taskbar or reserving space changes the work area
/// under that window, and Windows can move the window in answer.
///
/// This looks at every window, not at the one in front. A game keeps its
/// fullscreen window when the user clicks another screen, and the panel must
/// stay out of the way then too.
///
/// The screen the window fills comes with the name, so the panel hides only
/// the bars on that screen.
pub fn fullscreen_app_full() -> Option<(String, RECT)> {
    let mut found: Option<(String, RECT)> = None;
    unsafe {
        let _ = EnumWindows(
            Some(find_fullscreen),
            LPARAM(&mut found as *mut Option<(String, RECT)> as isize),
        );
    }
    found
}

pub fn fullscreen_app_details() -> Option<String> {
    fullscreen_app_full().map(|(details, _)| details)
}

pub fn fullscreen_app_present() -> bool {
    fullscreen_app_details().is_some()
}

/// Apply a mode. Idempotent; safe to call again after config reloads or an
/// Explorer restart.
pub fn apply(mode: TaskbarMode) {
    // The screen belongs to the fullscreen app: leave the taskbar alone. The
    // panel asks again when the app is gone (see `main::fullscreen_tick`).
    if fullscreen_app_present() {
        return;
    }
    match mode {
        TaskbarMode::Off => restore(),
        TaskbarMode::Autohide => {
            record_original();
            record_autohide(get_state());
            HIDE_FULL.store(false, Ordering::SeqCst);
            set_tray_windows_visible(true);
            set_state(get_state() | ABS_AUTOHIDE);
        }
        TaskbarMode::Full => {
            record_original();
            ensure_hook();
            record_autohide(get_state());
            set_state(get_state() | ABS_AUTOHIDE);
            HIDE_FULL.store(true, Ordering::SeqCst);
            set_tray_windows_visible(false);
        }
    }
}

/// Put the taskbar back as we found it, but with auto-hide off: the panel turned
/// it on to hide the native taskbar, and a taskbar that comes back auto-hiding is
/// not what the user expects. Safe to call repeatedly.
pub fn restore() {
    HIDE_FULL.store(false, Ordering::SeqCst);
    let original = ORIGINAL_STATE.swap(usize::MAX, Ordering::SeqCst);
    if original != usize::MAX {
        set_tray_windows_visible(true);
        // Auto-hide was our doing, so it goes off again. Everything else comes
        // back as we found it.
        set_state(original & !ABS_AUTOHIDE);
        let _ = std::fs::remove_file(state_file());
        forget_autohide();
    }
}

/// If a previous run crashed, restore from the saved state file.
/// Returns true if a stale state was found and repaired.
pub fn recover_stale_state() -> bool {
    let Ok(text) = std::fs::read_to_string(state_file()) else {
        return false;
    };
    set_tray_windows_visible(true);
    if let Some((original, _)) = parse_saved_state(&text) {
        set_state(original);
    }
    let _ = std::fs::remove_file(state_file());
    true
}

#[cfg(test)]
mod tests {
    use super::{parse_saved_state, state_text_for};

    #[test]
    fn saved_state_names_its_owner() {
        assert_eq!(
            parse_saved_state(&state_text_for(2, 1234)),
            Some((2, Some(1234)))
        );
        // A file from an older build holds only the state.
        assert_eq!(parse_saved_state("2\r\n"), Some((2, None)));
        assert_eq!(parse_saved_state(""), None);
        assert_eq!(parse_saved_state("not a number"), None);
    }
}
