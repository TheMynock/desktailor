//! Keys that open the panel's own windows.
//!
//! `RegisterHotKey` binds Ctrl+Alt+Space (the launcher) and Ctrl+Alt+S (the
//! settings) to the first bar's window. A single key cannot be bound that way,
//! so a tap of the Windows key comes from a low-level keyboard hook on its own
//! thread. Win+<key> still reaches Windows untouched: only a tap, with no other
//! key while it is held, opens the launcher.
//!
//! The hook runs on its own thread because Windows drops a hook that answers
//! too slowly, and the UI thread can be busy drawing a bar.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, SendInput, UnregisterHotKey, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VIRTUAL_KEY,
    VK_CONTROL, VK_ESCAPE, VK_LEFT, VK_LWIN, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE,
    VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP, VK_R, VK_RIGHT, VK_RWIN, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PostMessageW, SetWindowsHookExW,
    TranslateMessage, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN,
    WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// Ids of the hotkeys, as `WM_HOTKEY` reports them.
pub const HOTKEY_LAUNCHER: i32 = 1;
pub const HOTKEY_SETTINGS: i32 = 2;
pub const HOTKEY_MEDIA_PLAY: i32 = 3;
pub const HOTKEY_MEDIA_NEXT: i32 = 4;
pub const HOTKEY_MEDIA_PREV: i32 = 5;
pub const HOTKEY_MEDIA_STOP: i32 = 6;

/// Posted to the bar window when the Windows key was tapped.
pub const WM_WIN_TAP: u32 = WM_APP + 10;

/// The key that opens the settings window, with Ctrl and Alt.
const KEY_SETTINGS: u16 = 0x53; // S

/// Marks our own injected keys, so the hook leaves them alone.
const MARK: usize = 0x0FF1CE;

/// True while a Windows key tap opens the launcher. A tap passes to Windows
/// when the option is off, so its Start menu opens instead.
static WIN_ENABLED: AtomicBool = AtomicBool::new(true);
/// The bar window that receives `WM_WIN_TAP` and `WM_HOTKEY`.
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// The hotkeys are bound to the window in `TARGET` already.
static BOUND: AtomicBool = AtomicBool::new(false);
/// The hook thread was started once.
static HOOK_STARTED: AtomicBool = AtomicBool::new(false);
/// A Windows key is held down now, and no other key came with it.
static WIN_DOWN: AtomicBool = AtomicBool::new(false);
static OTHER_KEY: AtomicBool = AtomicBool::new(false);

/// Take the option from the config. The hook is made the first time it is on.
pub fn apply(windows_key: bool) {
    WIN_ENABLED.store(windows_key, Ordering::SeqCst);
    if windows_key {
        start_hook();
    }
}

/// Bind the hotkeys to the window that should hear them: a bar's window lasts
/// as long as the bars do, so the keys work again after a rebuild.
pub fn bind(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    if BOUND.load(Ordering::SeqCst) && TARGET.load(Ordering::SeqCst) == hwnd.0 as isize {
        return;
    }
    unsafe {
        let old = TARGET.swap(hwnd.0 as isize, Ordering::SeqCst);
        if old != 0 && old != hwnd.0 as isize {
            let old = HWND(old as *mut _);
            for id in [
                HOTKEY_LAUNCHER,
                HOTKEY_SETTINGS,
                HOTKEY_MEDIA_PLAY,
                HOTKEY_MEDIA_NEXT,
                HOTKEY_MEDIA_PREV,
                HOTKEY_MEDIA_STOP,
            ] {
                let _ = UnregisterHotKey(old, id);
            }
        }
        let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        for (id, vk, what) in [
            (HOTKEY_LAUNCHER, VK_SPACE.0, "launcher"),
            (HOTKEY_SETTINGS, KEY_SETTINGS, "settings"),
        ] {
            if let Err(e) = RegisterHotKey(hwnd, id, mods, vk as u32) {
                crate::warn!("Ctrl+Alt+{what}: another program owns that key ({e})");
            }
        }
        // The media keys on the keyboard. Another program may own them.
        for (id, vk, what) in [
            (HOTKEY_MEDIA_PLAY, VK_MEDIA_PLAY_PAUSE.0, "play/pause"),
            (HOTKEY_MEDIA_NEXT, VK_MEDIA_NEXT_TRACK.0, "next track"),
            (HOTKEY_MEDIA_PREV, VK_MEDIA_PREV_TRACK.0, "previous track"),
            (HOTKEY_MEDIA_STOP, VK_MEDIA_STOP.0, "stop"),
        ] {
            if let Err(e) = RegisterHotKey(hwnd, id, MOD_NOREPEAT, vk as u32) {
                crate::warn!("media key {what}: another program owns that key ({e})");
            }
        }
        BOUND.store(true, Ordering::SeqCst);
    }
}

/// The Windows Start menu, as Ctrl+Esc opens it. Used by a right click on the
/// launcher button: the panel has no Start menu of its own.
pub fn show_start_menu() {
    let inputs = [
        key_input(VK_CONTROL.0, false),
        key_input(VK_ESCAPE.0, false),
        key_input(VK_ESCAPE.0, true),
        key_input(VK_CONTROL.0, true),
    ];
    send(&inputs);
}

/// The Windows Run dialog, as Win+R opens it. Used by the Run shortcut of the
/// launcher panel.
pub fn show_run_dialog() {
    let inputs = [
        key_input(VK_LWIN.0, false),
        key_input(VK_R.0, false),
        key_input(VK_R.0, true),
        key_input(VK_LWIN.0, true),
    ];
    send(&inputs);
}

/// Switch to the virtual desktop before (-1) or after (1) this one, with
/// Windows' own keys: Win+Ctrl+Left or Win+Ctrl+Right.
pub fn switch_desktop(direction: i32) {
    let vk = if direction < 0 { VK_LEFT.0 } else { VK_RIGHT.0 };
    let inputs = [
        key_input(VK_LWIN.0, false),
        key_input(VK_CONTROL.0, false),
        key_input(vk, false),
        key_input(vk, true),
        key_input(VK_CONTROL.0, true),
        key_input(VK_LWIN.0, true),
    ];
    send(&inputs);
}

/// True on Windows 11 (build 22000 and later).
fn is_windows_11() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if r != windows::Win32::Foundation::ERROR_SUCCESS {
        return true;
    }
    let len = (size as usize / 2).min(buf.len());
    String::from_utf16_lossy(&buf[..len])
        .trim_matches(char::from(0))
        .parse::<u32>()
        .map(|b| b >= 22000)
        .unwrap_or(true)
}

/// The Windows notification panel: Win+N on Windows 11, Win+A on Windows 10.
pub fn notification_center() {
    let key = if is_windows_11() { 0x4E } else { 0x41 };
    let inputs = [
        key_input(VK_LWIN.0, false),
        key_input(key, false),
        key_input(key, true),
        key_input(VK_LWIN.0, true),
    ];
    send(&inputs);
}

fn key_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: MARK,
            },
        },
    }
}

fn send(inputs: &[INPUT]) {
    unsafe {
        SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Start the keyboard hook thread, once. The hook stays for the whole run;
/// the option only decides what a tap does.
fn start_hook() {
    if HOOK_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("windows-key".into())
        .spawn(|| unsafe {
            match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0) {
                // The hook stays until the process ends.
                Ok(_hook) => {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                Err(e) => crate::warn!("the Windows key: could not watch the keyboard: {e}"),
            }
        });
    if spawned.is_err() {
        HOOK_STARTED.store(false, Ordering::SeqCst);
        crate::warn!("the Windows key: could not start its thread");
    }
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        // Our own injected keys are not the user's.
        if info.flags.0 & LLKHF_INJECTED.0 == 0 {
            let msg = wparam.0 as u32;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            let vk = info.vkCode;
            let win = vk == VK_LWIN.0 as u32 || vk == VK_RWIN.0 as u32;
            if win && down {
                WIN_DOWN.store(true, Ordering::SeqCst);
                OTHER_KEY.store(false, Ordering::SeqCst);
            } else if win && up {
                let tap = WIN_DOWN.swap(false, Ordering::SeqCst)
                    && !OTHER_KEY.load(Ordering::SeqCst)
                    && WIN_ENABLED.load(Ordering::SeqCst);
                if tap {
                    // The key-up is swallowed: Windows would open its Start
                    // menu on a lone tap. The shell gets a Ctrl tap first, so
                    // it sees a chord, and the Windows key is released, so no
                    // key stays down. Win+<key> was let through above.
                    let release = [
                        key_input(VK_CONTROL.0, false),
                        key_input(VK_CONTROL.0, true),
                        key_input(vk as u16, true),
                    ];
                    send(&release);
                    let target = TARGET.load(Ordering::SeqCst);
                    if target != 0 {
                        let _ =
                            PostMessageW(HWND(target as *mut _), WM_WIN_TAP, WPARAM(0), LPARAM(0));
                    }
                    return LRESULT(1);
                }
            } else if down && WIN_DOWN.load(Ordering::SeqCst) {
                // Any other key makes it a shortcut, and the shortcut belongs
                // to Windows.
                OTHER_KEY.store(true, Ordering::SeqCst);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}
