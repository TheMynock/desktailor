//! Step 3: Slint-rendered modules inside our own Win32 appbar window.
//! This file owns the window, appbar registration, config reloading and
//! message routing. Drawing lives in host.rs, modules in modules/.

mod apps;
mod config;
mod host;
mod jumplist;
mod layout;
mod menu;
mod modules;
mod popup;
mod power;
mod taskbar;
mod tooltip;
mod ui;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use slint::platform::PointerEventButton;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use config::{Config, Edge, Mode};
use host::Host;

// ---------------------------------------------------------------- state ----

const WM_APPBAR_CALLBACK: u32 = WM_APP + 1;
const WM_CONFIG_CHANGED: u32 = WM_APP + 2;
/// A module needs the bar placed again with a new length (dock mode).
const WM_REPOSITION: u32 = WM_APP + 5;
// Not exported by the windows-crate modules we import. Without this constant
// the name in a `match` arm becomes a catch-all variable binding!
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_RELOAD: usize = 1;
const TIMER_REAPPLY: usize = 2;

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);
static PANEL_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// The visible bar rectangle, in screen pixels.
static BAR_RECT: Mutex<Option<RECT>> = Mutex::new(None);
/// The length the dock needs to fit its content, in device pixels along the
/// main axis. The task list sets it; a dock grows with its buttons, up to
/// `dock_max_length`. 0 means "no request": `dock_length` is used.
static DOCK_WANT: AtomicI32 = AtomicI32::new(0);

/// Where the bar is on screen, for the popup window.
pub fn bar_rect() -> Option<RECT> {
    *BAR_RECT.lock().unwrap()
}

/// Ask for a dock `px` device pixels long. The caller computes this from the
/// bar's own length, so it does not change when the bar grows: a value that
/// depended on the result would make the bar resize for ever.
pub fn set_dock_want(px: i32) {
    let px = px.max(0);
    if DOCK_WANT.swap(px, Ordering::SeqCst) != px {
        let hwnd = host::panel_hwnd();
        if !hwnd.0.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_REPOSITION, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Close the bar, as a click on its X would: the taskbar comes back the same
/// way. Used by the gear menu.
pub fn shut_down() {
    let hwnd = HWND(PANEL_HWND.load(Ordering::SeqCst) as *mut _);
    if !hwnd.0.is_null() {
        unsafe {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// The primary monitor's rectangle, to keep the popup on screen.
pub fn monitor_rect() -> RECT {
    primary_monitor_rect()
}

/// Which screen edge the bar sits on, so the popup opens the right way.
pub fn bar_edge() -> Edge {
    current_config().panel.edge
}

// Slint objects aren't Send, so the host lives on the UI thread only.
thread_local! {
    static HOST: RefCell<Option<Rc<Host>>> = RefCell::new(None);
}

/// Clone the Rc out so no RefCell borrow is held while we call into the host
/// (window messages can re-enter wnd_proc).
fn host() -> Option<Rc<Host>> {
    HOST.with(|h| h.borrow().clone())
}

pub fn current_config() -> Config {
    CONFIG
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(Config::builtin)
}

fn set_config(cfg: Config) {
    *CONFIG.lock().unwrap() = Some(cfg);
}

fn panel_dpi(hwnd: HWND) -> i32 {
    (unsafe { GetDpiForWindow(hwnd) } as i32).max(96)
}

// -------------------------------------------------------------- cleanup ----

/// Everything that must happen on any exit path. Safe to call repeatedly.
fn cleanup() {
    let hwnd = HWND(PANEL_HWND.swap(0, Ordering::SeqCst) as *mut _);
    if !hwnd.0.is_null() {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            ..Default::default()
        };
        unsafe { SHAppBarMessage(ABM_REMOVE, &mut abd) };
    }
    taskbar::restore();
}

unsafe extern "system" fn ctrl_handler(_ctrl_type: u32) -> BOOL {
    cleanup();
    FALSE
}

// -------------------------------------------------------------- appbar -----

fn abe(edge: Edge) -> u32 {
    match edge {
        Edge::Left => ABE_LEFT,
        Edge::Top => ABE_TOP,
        Edge::Right => ABE_RIGHT,
        Edge::Bottom => ABE_BOTTOM,
    }
}

fn primary_monitor_rect() -> RECT {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        mi.rcMonitor
    }
}

fn register_appbar(hwnd: HWND) {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: WM_APPBAR_CALLBACK,
        ..Default::default()
    };
    unsafe { SHAppBarMessage(ABM_NEW, &mut abd) };
}

/// Reserve space with the shell (QUERYPOS/SETPOS), then place the window.
/// The resulting WM_SIZE tells the host to re-layout and redraw.
/// `show` is false for the first placement at startup: it gives the bar the
/// size it will have, so the first frame drawn is already the right layout.
fn position_appbar(hwnd: HWND, show: bool) {
    let cfg = current_config();
    let p = &cfg.panel;
    let dpi = panel_dpi(hwnd);
    let s = |v: i32| v * dpi / 96;

    let thickness = s(p.thickness);
    let margin = if p.mode == Mode::Dock {
        s(p.dock_margin)
    } else {
        0
    };
    let reserved = thickness + margin;

    let apply_size = |rc: &mut RECT| match p.edge {
        Edge::Left => rc.right = rc.left + reserved,
        Edge::Right => rc.left = rc.right - reserved,
        Edge::Top => rc.bottom = rc.top + reserved,
        Edge::Bottom => rc.top = rc.bottom - reserved,
    };

    let mut rc = primary_monitor_rect();
    apply_size(&mut rc);

    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uEdge: abe(p.edge),
        rc,
        ..Default::default()
    };
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        apply_size(&mut abd.rc);
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    }

    // Visible rectangle: for a dock, shrink along the edge and pull off it.
    let mut win = abd.rc;
    if p.mode == Mode::Dock {
        // `dock_length` is only the smallest size: the bar grows with its
        // content (see set_dock_want), up to `dock_max_length`, or the whole
        // screen edge when that is 0.
        let edge_len = if p.edge.is_horizontal() {
            win.right - win.left
        } else {
            win.bottom - win.top
        };
        let limit = if p.dock_max_length > 0 {
            s(p.dock_max_length).min(edge_len)
        } else {
            edge_len
        };
        let asked = DOCK_WANT.load(Ordering::SeqCst).max(0);
        let want = s(p.dock_length).max(asked).min(limit);
        if p.edge.is_horizontal() {
            let len = want.min(win.right - win.left);
            let mid = (win.left + win.right) / 2;
            win.left = mid - len / 2;
            win.right = mid + len / 2;
        } else {
            let len = want.min(win.bottom - win.top);
            let mid = (win.top + win.bottom) / 2;
            win.top = mid - len / 2;
            win.bottom = mid + len / 2;
        }
        match p.edge {
            Edge::Left => win.left += margin,
            Edge::Right => win.right -= margin,
            Edge::Top => win.top += margin,
            Edge::Bottom => win.bottom -= margin,
        }
    }

    *BAR_RECT.lock().unwrap() = Some(win);
    unsafe {
        // Already there: a second call would only make the whole UI lay out
        // and repaint for nothing.
        let mut now = RECT::default();
        if GetWindowRect(hwnd, &mut now).is_ok()
            && IsWindowVisible(hwnd).as_bool()
            && now.left == win.left
            && now.top == win.top
            && now.right == win.right
            && now.bottom == win.bottom
        {
            return;
        }
        let mut flags = SWP_NOACTIVATE;
        if show {
            flags |= SWP_SHOWWINDOW;
        }
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            win.left,
            win.top,
            win.right - win.left,
            win.bottom - win.top,
            flags,
        );
    }
}

// --------------------------------------------------------- config reload ---

fn reload_config(hwnd: HWND) {
    let path = config::config_path();
    match Config::load(&path) {
        Ok(cfg) => {
            let mode = cfg.panel.hide_native_taskbar;
            set_config(cfg.clone());
            taskbar::apply(mode);
            popup::hide();
            position_appbar(hwnd, true);
            if let Some(h) = host() {
                h.apply_config(&cfg, panel_dpi(hwnd));
            }
            eprintln!("config reloaded");
        }
        // Keep the previous good config running.
        Err(e) => eprintln!("config error (keeping previous config): {e}"),
    }
}

fn start_watcher(path: PathBuf) -> Option<notify::RecommendedWatcher> {
    use notify::{RecursiveMode, Watcher};
    let dir = path.parent()?.to_path_buf();
    let file_name = path.file_name()?.to_owned();
    // Watch the directory: editors often save by replacing the file.
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if ev
                .paths
                .iter()
                .any(|p| p.file_name() == Some(file_name.as_os_str()))
            {
                let h = PANEL_HWND.load(Ordering::SeqCst);
                if h != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(h as *mut _),
                            WM_CONFIG_CHANGED,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
        }
    })
    .ok()?;
    watcher.watch(&dir, RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}

// --------------------------------------------------------------- window ----

fn mouse_pos(lparam: LPARAM) -> (i32, i32) {
    // Signed 16-bit words (coordinates can be negative while captured).
    let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

fn button_for(msg: u32) -> PointerEventButton {
    match msg {
        WM_RBUTTONDOWN | WM_RBUTTONUP => PointerEventButton::Right,
        WM_MBUTTONDOWN | WM_MBUTTONUP => PointerEventButton::Middle,
        _ => PointerEventButton::Left,
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            match host() {
                Some(h) => h.blit(),
                None => {
                    // Still must validate the window or Windows keeps repainting.
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(hwnd, &mut ps);
                    let _ = EndPaint(hwnd, &ps);
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1), // we draw everything; avoids flicker
        WM_SIZE => {
            if let Some(h) = host() {
                let w = (lparam.0 & 0xFFFF) as i32;
                let ht = ((lparam.0 >> 16) & 0xFFFF) as i32;
                h.resize(w, ht, panel_dpi(hwnd));
            }
            LRESULT(0)
        }
        WM_APPBAR_CALLBACK => {
            if wparam.0 as u32 == ABN_POSCHANGED {
                position_appbar(hwnd, true);
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            position_appbar(hwnd, true);
            LRESULT(0)
        }
        WM_CONFIG_CHANGED => {
            // Debounce: editors fire several events per save.
            SetTimer(hwnd, TIMER_RELOAD, 200, None);
            LRESULT(0)
        }
        WM_REPOSITION => {
            position_appbar(hwnd, true);
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_RELOAD => {
                    let _ = KillTimer(hwnd, TIMER_RELOAD);
                    reload_config(hwnd);
                }
                TIMER_REAPPLY => {
                    // Explorer restarted: its new taskbar is visible again and
                    // our appbar registration was lost.
                    let _ = KillTimer(hwnd, TIMER_REAPPLY);
                    taskbar::apply(current_config().panel.hide_native_taskbar);
                    register_appbar(hwnd);
                    position_appbar(hwnd, true);
                }
                host::TIMER_SLINT => {
                    if let Some(h) = host() {
                        h.pump();
                    }
                }
                tooltip::TIMER_TIP => tooltip::tick(),
                _ => {}
            }
            LRESULT(0)
        }
        host::WM_PUMP => {
            if let Some(h) = host() {
                h.on_wake();
            }
            LRESULT(0)
        }
        host::WM_RELAYOUT => {
            if let Some(h) = host() {
                h.on_relayout();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            // Ask Windows to tell us when the pointer leaves the window.
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut track);
            if let Some(h) = host() {
                let (x, y) = mouse_pos(lparam);
                h.pointer_moved(x, y);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(h) = host() {
                h.pointer_exited();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            SetCapture(hwnd);
            if let Some(h) = host() {
                let (x, y) = mouse_pos(lparam);
                h.pointer_button(x, y, button_for(msg), true);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let _ = ReleaseCapture();
            if let Some(h) = host() {
                let (x, y) = mouse_pos(lparam);
                h.pointer_button(x, y, button_for(msg), false);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => {
            HOST.with(|h| h.borrow_mut().take());
            cleanup();
            PostQuitMessage(0);
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::SeqCst) => {
            SetTimer(hwnd, TIMER_REAPPLY, 500, None);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() -> windows::core::Result<()> {
    // `plasma-panel --restore-taskbar`: emergency repair, then exit.
    if std::env::args().any(|a| a == "--restore-taskbar") {
        let recovered = taskbar::recover_stale_state();
        taskbar::set_tray_windows_visible(true);
        taskbar::undo_stale_autohide();
        if recovered {
            println!("Restored the taskbar from the saved state.");
        } else {
            println!(
                "Un-hid the taskbar. No saved state was found; if it still auto-hides, \
                 turn that off in Settings > Personalization > Taskbar > Taskbar behaviors."
            );
        }
        return Ok(());
    }

    // Single instance: a second copy would mistake our state file for a crash.
    let _single = unsafe { CreateMutexW(None, false, w!("Local\\PlasmaPanelSingleInstance"))? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        eprintln!("Plasma Panel is already running.");
        return Ok(());
    }

    // Panic hook: put the user's taskbar back before dying.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        cleanup();
        default_hook(info);
    }));

    // A previous run may have died with the taskbar hidden.
    if taskbar::recover_stale_state() {
        eprintln!("Recovered taskbar from a previous crash.");
    }
    // A run that was killed had no chance to undo its auto-hide change.
    taskbar::undo_stale_autohide();

    // Config: create defaults if missing; fall back to built-in if broken.
    let path = config::config_path();
    config::ensure_default_config(&path);
    let cfg = Config::load(&path).unwrap_or_else(|e| {
        eprintln!("config error, using built-in defaults: {e}");
        Config::builtin()
    });
    set_config(cfg.clone());

    unsafe {
        // COM is needed for shell icon lookups (UWP app icons).
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Jump lists need each app's id, which the Start Menu shortcuts hold.
        jumplist::warm();
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = SetConsoleCtrlHandler(Some(ctrl_handler), true);
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::SeqCst,
        );

        let hinstance = GetModuleHandleW(None)?;
        let class_name = w!("PlasmaPanelWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class_name,
            w!("Plasma Panel"),
            WS_POPUP,
            0,
            0,
            100,
            100,
            None,
            None,
            hinstance,
            None,
        )?;
        PANEL_HWND.store(hwnd.0 as isize, Ordering::SeqCst);

        // Create the UI first: if it fails we exit before touching the taskbar.
        let ui_host = match Host::new(hwnd) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("UI initialisation failed: {e}");
                let _ = DestroyWindow(hwnd);
                return Ok(());
            }
        };
        // The popup must exist before the modules start: the launcher hooks its
        // callbacks up while starting.
        popup::init();
        // The host must exist before the first placement: its WM_SIZE starts
        // the first layout.
        HOST.with(|h| *h.borrow_mut() = Some(ui_host.clone()));

        taskbar::apply(cfg.panel.hide_native_taskbar);
        register_appbar(hwnd);
        // Place the window at the size the bar will have, still hidden, so the
        // modules lay out for the real bar from the start.
        position_appbar(hwnd, false);
        ui_host.apply_config(&cfg, panel_dpi(hwnd));
        // Now the task list knows how long the dock must be. Show the bar once,
        // at that length: no jump and no text that comes and goes.
        position_appbar(hwnd, true);

        let _watcher = start_watcher(path.clone());
        eprintln!("Config: {}", path.display());

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    cleanup();
    Ok(())
}
