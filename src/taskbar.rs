//! Hiding and restoring the native Windows taskbar.
//!
//! Modes:
//!  * Off      - untouched
//!  * Autohide - ABS_AUTOHIDE set (taskbar still appears on mouse-over)
//!  * Full     - autohide + the taskbar windows themselves are hidden, and a
//!               WinEvent hook re-hides them if Explorer shows them again.
//!
//! Crash safety: before changing anything we write the original state to
//! `taskbar_state.txt`. If that file exists at startup, a previous run died
//! without restoring, and `recover_stale_state` puts everything back.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::GetCurrentProcessId;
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

unsafe extern "system" fn find_taskbar(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut buf);
    if n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == "Shell_TrayWnd" && !is_ours(hwnd) {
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
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&buf[..n as usize]);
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
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut abd) };
}

/// Remember the pre-change state once, in memory and on disk.
fn record_original() {
    let current = get_state();
    if ORIGINAL_STATE
        .compare_exchange(usize::MAX, current, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let _ = std::fs::create_dir_all(config_dir());
        let _ = std::fs::write(state_file(), current.to_string());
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

/// Apply a mode. Idempotent; safe to call again after config reloads or an
/// Explorer restart.
pub fn apply(mode: TaskbarMode) {
    match mode {
        TaskbarMode::Off => restore(),
        TaskbarMode::Autohide => {
            record_original();
            record_autohide(get_state());
            HIDE_FULL.store(false, Ordering::SeqCst);
            set_state(get_state() | ABS_AUTOHIDE);
            set_tray_windows_visible(true);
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
    if let Ok(original) = text.trim().parse::<usize>() {
        set_state(original);
    }
    let _ = std::fs::remove_file(state_file());
    true
}
