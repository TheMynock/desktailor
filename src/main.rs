//! Step 3: Slint-rendered modules inside our own Win32 appbar window.
//! This file owns the window, appbar registration, config reloading and
//! message routing. Drawing lives in host.rs, modules in modules/.

mod apps;
mod autostart;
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

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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

use config::{BarCfg, Config, Edge, Mode, PanelCfg, TaskbarMode};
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
/// Watches for a fullscreen app, which hides the bars.
/// 4 is the tooltip's timer, so this one takes the next free id.
const TIMER_FULLSCREEN: usize = 5;
/// Pulls the auto-hide bars out and puts them away.
const TIMER_AUTOHIDE: usize = 6;
/// How close the pointer must come to an edge to pull a hidden bar out.
const AUTOHIDE_BAND: i32 = 3;
/// The pointer may wobble this far outside the bar before it goes away.
const AUTOHIDE_FRINGE: i32 = 2;

/// True when at least one bar uses auto-hide, so the pointer timer can return
/// at once when none does.
static AUTOHIDE_IN_USE: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Counts the auto-hide ticks, for the report line.
    static REPORT_TICKS: Cell<u32> = const { Cell::new(0) };
}

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// One bar's window, with what the popups and the dock need to know about it.
struct BarWindow {
    hwnd: HWND,
    /// The visible rectangle, in screen pixels.
    rect: Option<RECT>,
    /// The length the dock needs to fit its content, in device pixels along
    /// the main axis. The task list sets it. 0 means "no request".
    dock_want: i32,
    /// The rectangle the bar takes when it is out, for auto-hide.
    full: Option<RECT>,
    /// False while an auto-hide bar waits past its edge.
    shown: bool,
    /// True while the shell knows this bar as an appbar, so it keeps room for
    /// it. An auto-hide bar is not registered: it keeps no room.
    registered: bool,
}

// Slint objects aren't Send, so the bars live on the UI thread only.
thread_local! {
    /// The bars' windows, in config order.
    static WINDOWS: RefCell<Vec<BarWindow>> = const { RefCell::new(Vec::new()) };
    /// The Slint host of each bar, in the same order.
    static HOSTS: RefCell<Vec<Option<Rc<Host>>>> = RefCell::new(Vec::new());
    /// The bar whose modules run now. A module, or a popup it opened, reads
    /// this to know which bar it belongs to.
    static ACTIVE_BAR: Cell<usize> = const { Cell::new(0) };
    /// True while every window is made again, so closing one is not "quit".
    static REBUILDING: Cell<bool> = const { Cell::new(false) };
    /// True while a fullscreen app is in front. The bars hide then, and the
    /// panel touches neither the taskbar nor the work area.
    static FULLSCREEN: Cell<bool> = const { Cell::new(false) };
}

/// The bar whose modules run now.
pub fn active_bar() -> usize {
    ACTIVE_BAR.with(|b| b.get())
}

/// Let a popup window work on the bar it belongs to.
pub fn set_active_bar(index: usize) {
    ACTIVE_BAR.with(|b| b.set(index));
}

/// Run `f` as if the modules of bar `index` were the active ones.
pub fn with_bar<R>(index: usize, f: impl FnOnce() -> R) -> R {
    let previous = ACTIVE_BAR.with(|b| b.replace(index));
    let out = f();
    ACTIVE_BAR.with(|b| b.set(previous));
    out
}

/// Every bar's window, in config order. A wake-up for the modules must reach
/// all of them: each bar has its own modules and its own window.
pub fn bar_windows() -> Vec<HWND> {
    WINDOWS.with(|w| w.borrow().iter().map(|b| b.hwnd).collect())
}

/// The window of one bar.
pub fn bar_hwnd(index: usize) -> HWND {
    WINDOWS.with(|w| w.borrow().get(index).map(|b| b.hwnd).unwrap_or_default())
}

/// Where the active bar is on screen, for the popup windows.
pub fn bar_rect() -> Option<RECT> {
    WINDOWS.with(|w| w.borrow().get(active_bar()).and_then(|b| b.rect))
}

/// The place a bar takes when it is out: what auto-hide slides it back to.
fn set_bar_full(index: usize, rect: RECT) {
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.full = Some(rect);
        }
    });
}

fn bar_registered(index: usize) -> bool {
    WINDOWS.with(|w| w.borrow().get(index).map(|b| b.registered).unwrap_or(false))
}

fn set_bar_registered(index: usize, registered: bool) {
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.registered = registered;
        }
    });
}

fn bar_shown(index: usize) -> bool {
    WINDOWS.with(|w| w.borrow().get(index).map(|b| b.shown).unwrap_or(true))
}

fn set_bar_shown(index: usize, shown: bool) {
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.shown = shown;
        }
    });
}

fn set_bar_rect(index: usize, rect: RECT) {
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.rect = Some(rect);
        }
    });
}

/// Ask for a dock `px` device pixels long, on the active bar. The host adds up
/// what the modules need, so the request never depends on the bar's current
/// length: a value that did would make the bar resize for ever.
pub fn set_dock_want(px: i32) {
    let px = px.max(0);
    let index = active_bar();
    let changed = WINDOWS.with(|w| {
        let mut w = w.borrow_mut();
        match w.get_mut(index) {
            Some(b) if b.dock_want != px => {
                b.dock_want = px;
                true
            }
            _ => false,
        }
    });
    if changed {
        let hwnd = bar_hwnd(index);
        if !hwnd.0.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_REPOSITION, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Ask the bars to read the config file again. The settings window calls this
/// after it saves: the file watcher also does this, but a change made by our
/// own window must not depend on the watcher.
pub fn request_reload() {
    let hwnd = bar_hwnd(0);
    if !hwnd.0.is_null() {
        unsafe {
            let _ = PostMessageW(hwnd, WM_CONFIG_CHANGED, WPARAM(0), LPARAM(0));
        }
    }
}

/// Close the bars, as a click on their X would: the taskbar comes back the
/// same way. Used by the gear menu.
pub fn shut_down() {
    let hwnds: Vec<HWND> = WINDOWS.with(|w| w.borrow().iter().map(|b| b.hwnd).collect());
    for hwnd in hwnds {
        if !hwnd.0.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// The primary monitor's rectangle, to keep the popup on screen.
pub fn monitor_rect() -> RECT {
    primary_monitor_rect()
}

/// Which screen edge the active bar sits on, so the popup opens the right way.
pub fn bar_edge() -> Edge {
    current_config()
        .bars
        .get(active_bar())
        .map(|b| b.panel.edge)
        .unwrap_or(Edge::Bottom)
}

pub fn current_config() -> Config {
    CONFIG
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(Config::builtin)
}

/// The settings of the active bar, for a module that reads them at run time.
pub fn current_bar() -> BarCfg {
    let cfg = current_config();
    cfg.bars.get(active_bar()).cloned().unwrap_or_default()
}

/// Clone the Rc out so no RefCell borrow is held while we call into the host
/// (window messages can re-enter wnd_proc).
fn host_of(index: usize) -> Option<Rc<Host>> {
    HOSTS.with(|h| h.borrow().get(index).cloned().flatten())
}

fn set_config(cfg: Config) {
    let autohide = cfg.bars.iter().filter(|b| b.panel.autohide).count();
    if autohide != 0 && !AUTOHIDE_IN_USE.load(Ordering::SeqCst) {
        eprintln!("auto-hide: {autohide} bar(s) use it");
    }
    AUTOHIDE_IN_USE.store(autohide != 0, Ordering::SeqCst);
    *CONFIG.lock().unwrap() = Some(cfg);
}

fn panel_dpi(hwnd: HWND) -> i32 {
    (unsafe { GetDpiForWindow(hwnd) } as i32).max(96)
}

// -------------------------------------------------------------- cleanup ----

/// Everything that must happen on any exit path. Safe to call repeatedly.
fn cleanup() {
    let hwnds: Vec<HWND> = WINDOWS.with(|w| w.borrow().iter().map(|b| b.hwnd).collect());
    for hwnd in hwnds {
        unregister_appbar(hwnd);
    }
    taskbar::restore();
}

/// Give the reserved space back to the desktop before the window goes.
fn unregister_appbar(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        ..Default::default()
    };
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut abd) };
}

unsafe extern "system" fn ctrl_handler(_ctrl_type: u32) -> BOOL {
    cleanup();
    FALSE
}

// ------------------------------------------------------------ fullscreen ----

/// Hide every bar: a fullscreen app owns the screen.
fn hide_all_bars() {
    for hwnd in bar_windows() {
        if !hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

/// Give the bars back, registered and placed as they should be.
fn show_all_bars() {
    let count = WINDOWS.with(|w| w.borrow().len());
    for i in 0..count {
        let hwnd = bar_hwnd(i);
        if hwnd.0.is_null() {
            continue;
        }
        position_appbar(hwnd, i, true);
    }
}

/// Once a second: a fullscreen app hides the bars, and the bars come back when
/// it is gone. While it is in front the panel touches neither the taskbar nor
/// the work area: that changes the space under the app, and Windows can move
/// the app in answer (it came back on another monitor for one user).
fn fullscreen_tick() {
    let details = taskbar::fullscreen_app_details();
    let full = details.is_some();
    if full == FULLSCREEN.with(|f| f.get()) {
        return;
    }
    FULLSCREEN.with(|f| f.set(full));
    if full {
        let what = details.as_deref().unwrap_or("?");
        eprintln!("fullscreen app in front ({what}): bars hidden");
        hide_all_bars();
    } else {
        eprintln!("fullscreen app gone: bars back");
        // The repairs that waited for the app now have a free desktop.
        taskbar::recover_stale_state();
        taskbar::undo_stale_autohide();
        let cfg = current_config();
        let mode = cfg
            .bars
            .iter()
            .map(|b| b.panel.hide_native_taskbar)
            .fold(TaskbarMode::Off, strictest);
        taskbar::apply(mode);
        show_all_bars();
    }
}

/// Pull an auto-hide bar out when the pointer touches its edge, and put it away
/// when the pointer leaves it. One bar at a time: each bar has its own edge.
fn autohide_tick() {
    if FULLSCREEN.with(|f| f.get()) || !AUTOHIDE_IN_USE.load(Ordering::SeqCst) {
        return;
    }
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return;
    }
    let cfg = current_config();
    let mon = primary_monitor_rect();
    let count = WINDOWS.with(|w| w.borrow().len()).min(cfg.bars.len());
    // A menu or the settings window keeps the bar out: the pointer leaves the
    // bar to use it.
    let blocked = popup::any_open();
    // One line every two seconds: this is the only place that moves a bar, so
    // its numbers say why a bar stays where it is.
    REPORT_TICKS.with(|n| {
        let v = n.get().wrapping_add(1);
        n.set(v);
        if v % 20 != 0 {
            return;
        }
        for index in 0..count {
            if !cfg.bars[index].panel.autohide {
                continue;
            }
            let full = WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.full));
            let place = match full {
                Some(r) => format!(
                    "{},{} {}x{}",
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top
                ),
                None => "not placed yet".into(),
            };
            eprintln!(
                "auto-hide: bar {index} {}, pointer {},{} on bar {place}, popup {blocked}",
                if bar_shown(index) { "out" } else { "away" },
                pt.x,
                pt.y
            );
        }
    });
    if blocked {
        return;
    }
    for index in 0..count {
        let p = &cfg.bars[index].panel;
        if !p.autohide {
            continue;
        }
        let Some(full) = WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.full)) else {
            continue;
        };
        let shown = bar_shown(index);
        let near_edge = match p.edge {
            Edge::Top => pt.y <= mon.top + AUTOHIDE_BAND,
            Edge::Bottom => pt.y >= mon.bottom - AUTOHIDE_BAND,
            Edge::Left => pt.x <= mon.left + AUTOHIDE_BAND,
            Edge::Right => pt.x >= mon.right - AUTOHIDE_BAND,
        };
        // The pointer must touch the part of the edge the bar lives on, not
        // the edge another bar holds.
        let along_edge = match p.edge {
            Edge::Top | Edge::Bottom => pt.x >= full.left && pt.x < full.right,
            Edge::Left | Edge::Right => pt.y >= full.top && pt.y < full.bottom,
        };
        let inside = pt.x >= full.left - AUTOHIDE_FRINGE
            && pt.x < full.right + AUTOHIDE_FRINGE
            && pt.y >= full.top - AUTOHIDE_FRINGE
            && pt.y < full.bottom + AUTOHIDE_FRINGE;
        // The edge itself holds the bar out. A dock sits a little away from
        // the edge, so without this the pointer at the very edge would put the
        // bar away and pull it out again, tick after tick.
        let touch = near_edge && along_edge;
        let want = inside || touch;
        if want != shown {
            eprintln!(
                "auto-hide: bar {index} {}",
                if want { "back" } else { "away" }
            );
            set_bar_shown(index, want);
            position_appbar(bar_hwnd(index), index, true);
        }
    }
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
    if FULLSCREEN.with(|f| f.get()) {
        return;
    }
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: WM_APPBAR_CALLBACK,
        ..Default::default()
    };
    unsafe {
        SHAppBarMessage(ABM_NEW, &mut abd);
    }
}

/// Register one bar with the shell, so the shell keeps room for its edge.
/// An auto-hide bar gets none.
fn shell_register_bar(index: usize, cfg: &Config) {
    let hwnd = bar_hwnd(index);
    if hwnd.0.is_null() {
        return;
    }
    let Some((p, rc)) = bar_strip(cfg, index, panel_dpi(hwnd)) else {
        return;
    };
    if p.autohide {
        return;
    }
    register_appbar(hwnd);
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uEdge: abe(p.edge),
        rc,
        ..Default::default()
    };
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        // Ask for our own rectangle again, whatever the shell answered.
        abd.rc = rc;
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    }
    set_bar_registered(index, true);
}

/// Make every bar's place with the shell again, in config order. A bar that
/// auto-hides stays unregistered, so it keeps no room.
fn rebuild_shell(cfg: &Config) {
    let count = WINDOWS.with(|w| w.borrow().len());
    for index in 0..count {
        let hwnd = bar_hwnd(index);
        if hwnd.0.is_null() {
            continue;
        }
        if bar_registered(index) {
            unregister_appbar(hwnd);
        }
        set_bar_registered(index, false);
    }
    // The shell works out the work area from the appbars it has when its own
    // taskbar changes, and not on a bare SETPOS. Bring the native taskbar
    // back, register the bars, then hide it again: that recompute counts them.
    taskbar::set_tray_windows_visible(true);
    for index in 0..count {
        shell_register_bar(index, cfg);
    }
    // The shell works out the work area only when its own taskbar changes.
    // Hiding the native taskbar again makes it count the bars we just
    // registered, which is the order that works at startup.
    let mode = cfg
        .bars
        .iter()
        .map(|b| b.panel.hide_native_taskbar)
        .fold(TaskbarMode::Off, strictest);
    taskbar::apply(mode);
    apply_work_area(cfg);
    let mut wa = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut wa as *mut RECT as *mut _),
            Default::default(),
        );
    }
    let mut bars = String::new();
    for b in &cfg.bars {
        bars.push_str(&format!(
            " [{} {} auto-hide {}]",
            b.panel.name,
            b.panel.edge.word(),
            b.panel.autohide
        ));
    }
    eprintln!(
        "shell rebuilt: work area {},{} {}x{};{bars}",
        wa.left,
        wa.top,
        wa.right - wa.left,
        wa.bottom - wa.top
    );
}

/// The space the bars that do not auto-hide keep. Everything else gets it.
fn work_area_for(cfg: &Config, dpi: i32) -> RECT {
    let mut rc = primary_monitor_rect();
    let depth = |edge: Edge| {
        let s = |v: i32| v * dpi / 96;
        cfg.bars
            .iter()
            .filter(|b| b.panel.edge == edge && !b.panel.autohide)
            .map(|b| {
                let margin = if b.panel.mode == Mode::Dock {
                    s(b.panel.dock_margin)
                } else {
                    0
                };
                s(b.panel.thickness) + margin
            })
            .max()
            .unwrap_or(0)
    };
    rc.top += depth(Edge::Top);
    rc.bottom -= depth(Edge::Bottom);
    rc.left += depth(Edge::Left);
    rc.right -= depth(Edge::Right);
    rc
}

/// Set the work area ourselves. The shell answers SETPOS but keeps the old
/// work area when a bar registers again, so a maximized window would stay over
/// the bar. SPIF_SENDCHANGE makes Windows resize those windows at once.
fn apply_work_area(cfg: &Config) {
    let hwnd = bar_hwnd(0);
    let dpi = if hwnd.0.is_null() {
        96
    } else {
        panel_dpi(hwnd)
    };
    let wa = work_area_for(cfg, dpi);
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(&wa as *const RECT as *mut _),
            SPIF_SENDCHANGE,
        )
    };
    eprintln!(
        "work area asked {},{} {}x{}: {}",
        wa.left,
        wa.top,
        wa.right - wa.left,
        wa.bottom - wa.top,
        if ok.is_ok() { "taken" } else { "refused" }
    );
}

/// How much of the screen the bars on one edge keep, in device pixels at `dpi`.
/// 0 when no bar sits there.
fn edge_reserved(cfg: &Config, edge: Edge, dpi: i32) -> i32 {
    let s = |v: i32| v * dpi / 96;
    cfg.bars
        .iter()
        .filter(|b| b.panel.edge == edge)
        .map(|b| {
            let margin = if b.panel.mode == Mode::Dock {
                s(b.panel.dock_margin)
            } else {
                0
            };
            s(b.panel.thickness) + margin
        })
        .max()
        .unwrap_or(0)
}

/// The space one bar asks the shell to keep, in screen pixels. It comes from
/// the monitor and the config only, so the order in which the bars are placed
/// cannot change the result.
fn bar_strip(cfg: &Config, index: usize, dpi: i32) -> Option<(PanelCfg, RECT)> {
    let p = cfg.bars.get(index)?.panel.clone();
    let s = |v: i32| v * dpi / 96;
    let margin = if p.mode == Mode::Dock {
        s(p.dock_margin)
    } else {
        0
    };
    let reserved = s(p.thickness) + margin;

    let mut rc = primary_monitor_rect();
    match p.edge {
        Edge::Left => rc.right = rc.left + reserved,
        Edge::Right => rc.left = rc.right - reserved,
        Edge::Top => rc.bottom = rc.top + reserved,
        Edge::Bottom => rc.top = rc.bottom - reserved,
    }
    // Top and bottom bars come first: they keep the whole width, so a bar on
    // the left or the right stops where one of them begins. No two bars
    // overlap.
    if !p.edge.is_horizontal() {
        let top = edge_reserved(cfg, Edge::Top, dpi);
        let bottom = edge_reserved(cfg, Edge::Bottom, dpi);
        rc.top = (rc.top + top).min(rc.bottom);
        rc.bottom = (rc.bottom - bottom).max(rc.top);
    }
    Some((p, rc))
}

/// Where a hidden bar waits: past its edge, one pixel inside the screen.
fn off_screen(mut win: RECT, edge: Edge, mon: RECT) -> RECT {
    match edge {
        Edge::Top => {
            let h = win.bottom - win.top;
            win.top = mon.top + 1 - h;
            win.bottom = win.top + h;
        }
        Edge::Bottom => {
            let h = win.bottom - win.top;
            win.top = mon.bottom - 1;
            win.bottom = win.top + h;
        }
        Edge::Left => {
            let w = win.right - win.left;
            win.left = mon.left + 1 - w;
            win.right = win.left + w;
        }
        Edge::Right => {
            let w = win.right - win.left;
            win.left = mon.right - 1;
            win.right = win.left + w;
        }
    }
    win
}

/// Reserve space with the shell (QUERYPOS/SETPOS), then place the window.
/// The resulting WM_SIZE tells the host to re-layout and redraw.
/// `show` is false for the first placement at startup: it gives the bar the
/// size it will have, so the first frame drawn is already the right layout.
fn position_appbar(hwnd: HWND, index: usize, show: bool) {
    // The screen belongs to the fullscreen app: no shell call at all now. The
    // bars are placed again when the app is gone (see `fullscreen_tick`).
    if FULLSCREEN.with(|f| f.get()) {
        return;
    }
    let cfg = current_config();
    let dpi = panel_dpi(hwnd);
    let Some((p, rc)) = bar_strip(&cfg, index, dpi) else {
        return;
    };
    let p = &p;
    let s = |v: i32| v * dpi / 96;
    let margin = if p.mode == Mode::Dock {
        s(p.dock_margin)
    } else {
        0
    };

    // Visible rectangle: for a dock, shrink along the edge and pull off it.
    let mut win = rc;
    if p.mode == Mode::Dock {
        // A dock is only as long as its modules need. A module that sizes
        // itself (the task list) asks for the length with `set_dock_want`;
        // until it has asked, the sizes in the config say what is needed.
        // `dock_max_length` caps it, and 0 means one third of the edge: there
        // the task list hides its extra buttons behind the chevron.
        let edge_len = if p.edge.is_horizontal() {
            win.right - win.left
        } else {
            win.bottom - win.top
        };
        let limit = if p.dock_max_length > 0 {
            s(p.dock_max_length).min(edge_len)
        } else {
            (edge_len / 3).max(1)
        };
        let asked = WINDOWS
            .with(|w| w.borrow().get(index).map(|b| b.dock_want))
            .unwrap_or(0)
            .max(0);
        let content = cfg
            .bars
            .get(index)
            .map(|b| b.content_length(dpi))
            .unwrap_or(0);
        let want = if asked > 0 { asked } else { content }.min(limit);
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

    // A bar never leaves the screen, whatever the shell or a module asked
    // for.
    let mon = primary_monitor_rect();
    win.left = win.left.max(mon.left);
    win.top = win.top.max(mon.top);
    win.right = win.right.min(mon.right).max(win.left);
    win.bottom = win.bottom.min(mon.bottom).max(win.top);

    // Auto-hide works like the Windows taskbar: the bar keeps no room, so a
    // maximized window uses the whole edge, and the bar covers that window
    // when it comes out. It waits just past its edge while away, with one
    // pixel left inside the screen so the pointer can find it.
    if p.autohide {
        set_bar_full(index, win);
        if !bar_shown(index) {
            win = off_screen(win, p.edge, mon);
        }
    } else if !bar_shown(index) {
        // The setting is off: the bar stays out, whatever it did before.
        set_bar_shown(index, true);
    }

    // An auto-hide bar is no appbar: the shell keeps no room for it at all,
    // which is how a maximized window gets the whole edge. The shell ignores a
    // reserved rectangle of no depth, so dropping the registration is the way
    // to give the space back. Turning auto-hide off registers it again.
    //
    // Registering one bar again is not enough: the shell answers the new
    // rectangle but keeps the old work area. Making every bar again gives the
    // same state as a fresh start, and there the work area is right.
    let shell_changed = !p.autohide != bar_registered(index);
    if shell_changed {
        rebuild_shell(&cfg);
    }

    // Nothing moved: do not ask the shell again. A second SETPOS for the same
    // rectangle makes the shell tell every bar to place itself again, and that
    // would never end.
    let same = WINDOWS.with(|w| w.borrow().get(index).map(|b| b.rect) == Some(Some(win)));
    let mut now = RECT::default();
    let in_place = unsafe {
        GetWindowRect(hwnd, &mut now).is_ok()
            && IsWindowVisible(hwnd).as_bool()
            && now.left == win.left
            && now.top == win.top
            && now.right == win.right
            && now.bottom == win.bottom
    };
    if same && in_place && !shell_changed {
        return;
    }

    if !p.autohide {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            uEdge: abe(p.edge),
            rc,
            ..Default::default()
        };
        unsafe {
            SHAppBarMessage(ABM_QUERYPOS, &mut abd);
            // Ask for our own rectangle again, whatever the shell answered. Its
            // answer depends on the bars that already exist and on the work
            // area, so taking it made a bar shift or shrink after another bar
            // was made.
            abd.rc = rc;
            SHAppBarMessage(ABM_SETPOS, &mut abd);
        }
    }

    let changed = WINDOWS.with(|w| w.borrow().get(index).map(|b| b.rect) != Some(Some(win)));
    set_bar_rect(index, win);
    if changed {
        eprintln!(
            "bar {index} {}: {},{} {}x{}",
            p.edge.word(),
            win.left,
            win.top,
            win.right - win.left,
            win.bottom - win.top
        );
    }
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
        // What Windows really did, not only what we asked for.
        let mut real = RECT::default();
        if GetWindowRect(hwnd, &mut real).is_ok() {
            eprintln!(
                "bar {index} window: {},{} {}x{}",
                real.left,
                real.top,
                real.right - real.left,
                real.bottom - real.top
            );
        }
    }
}

// --------------------------------------------------------- config reload ---

/// The taskbar setting of every bar, as one: a bar that wants the taskbar
/// hidden hides it for all of them.
pub fn strictest(a: TaskbarMode, b: TaskbarMode) -> TaskbarMode {
    match (a, b) {
        (TaskbarMode::Full, _) | (_, TaskbarMode::Full) => TaskbarMode::Full,
        (TaskbarMode::Autohide, _) | (_, TaskbarMode::Autohide) => TaskbarMode::Autohide,
        _ => TaskbarMode::Off,
    }
}

fn reload_config() {
    let path = config::config_path();
    match Config::load(&path) {
        Ok(cfg) => {
            let mode = cfg
                .bars
                .iter()
                .map(|b| b.panel.hide_native_taskbar)
                .fold(TaskbarMode::Off, strictest);
            set_config(cfg.clone());
            taskbar::apply(mode);
            popup::hide();
            unsafe {
                // A bar that came or went needs a window made or dropped. The
                // windows that stay are kept: the bars never all vanish, and
                // the modules keep what they hold (the tray keeps its icons).
                sync_windows(&cfg);
                for i in 0..cfg.bars.len() {
                    apply_bar(i, &cfg);
                }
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
                // Any bar redraws all of them, so the first one is enough.
                let hwnd = bar_hwnd(0);
                if !hwnd.0.is_null() {
                    unsafe {
                        let _ = PostMessageW(hwnd, WM_CONFIG_CHANGED, WPARAM(0), LPARAM(0));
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

/// The bar's own window class. One class serves every bar.
unsafe fn register_panel_class() -> windows::core::Result<()> {
    let hinstance = GetModuleHandleW(None)?;
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: w!("OfficiumseraPanelWindow"),
        hCursor: LoadCursorW(None, IDC_ARROW)?,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    Ok(())
}

/// Create one bar's window and its Slint host, still hidden. The modules start
/// later, when the popups exist.
unsafe fn open_bar(index: usize) -> bool {
    let hinstance = match GetModuleHandleW(None) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("bar {index}: no module handle: {e}");
            return false;
        }
    };
    let hwnd = match CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        w!("OfficiumseraPanelWindow"),
        w!("Officiumsera Panel"),
        WS_POPUP,
        0,
        0,
        100,
        100,
        None,
        None,
        hinstance,
        None,
    ) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("bar {index}: could not create the window: {e}");
            return false;
        }
    };
    // The slot comes first: the host's first resize needs to find it.
    WINDOWS.with(|w| {
        w.borrow_mut().push(BarWindow {
            hwnd,
            rect: None,
            dock_want: 0,
            full: None,
            shown: true,
            registered: false,
        })
    });
    HOSTS.with(|h| h.borrow_mut().push(None));
    let host = match Host::new(hwnd, index) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("bar {index}: UI initialisation failed: {e}");
            let _ = DestroyWindow(hwnd);
            return false;
        }
    };
    HOSTS.with(|h| {
        let mut h = h.borrow_mut();
        if index < h.len() {
            h[index] = Some(host);
        }
    });
    // `position_appbar` registers the bar with the shell unless it auto-hides.
    position_appbar(hwnd, index, false);
    true
}

/// Give one bar its settings, then show it.
unsafe fn apply_bar(index: usize, cfg: &Config) {
    let hwnd = bar_hwnd(index);
    if hwnd.0.is_null() {
        return;
    }
    with_bar(index, || {
        if let Some(h) = host_of(index) {
            h.apply_config(&cfg.bars[index], panel_dpi(hwnd));
        }
    });
    position_appbar(hwnd, index, true);
}

/// Make the windows match the config: one per bar, in config order. A window
/// that stays is kept as it is, so a bar never disappears for a moment when
/// another bar is added or removed.
unsafe fn sync_windows(cfg: &Config) {
    let count = WINDOWS.with(|w| w.borrow().len());
    // A bar that was added gets its window at the end.
    for i in count..cfg.bars.len() {
        if !open_bar(i) {
            break;
        }
    }
    // A bar that was removed gives up its window. The last ones go, so every
    // remaining window keeps its place in the list.
    let extra = count.saturating_sub(cfg.bars.len());
    if extra > 0 {
        REBUILDING.with(|r| r.set(true));
        for _ in 0..extra {
            let hwnd = WINDOWS
                .with(|w| w.borrow().last().map(|b| b.hwnd))
                .unwrap_or_default();
            if hwnd.0.is_null() {
                WINDOWS.with(|w| {
                    w.borrow_mut().pop();
                });
                HOSTS.with(|h| {
                    h.borrow_mut().pop();
                });
                continue;
            }
            // Windows does not do this on its own: the reserved space would
            // stay taken and the desktop would keep the gap.
            unregister_appbar(hwnd);
            let _ = DestroyWindow(hwnd);
        }
        REBUILDING.with(|r| r.set(false));
    }
    // The bar that was removed may be the one a popup still points at.
    if active_bar() >= cfg.bars.len() {
        set_active_bar(0);
    }
}

/// Which bar a window belongs to.
fn bar_of(hwnd: HWND) -> Option<usize> {
    WINDOWS.with(|w| w.borrow().iter().position(|b| b.hwnd == hwnd))
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match bar_of(hwnd) {
        Some(index) => with_bar(index, || handle_message(hwnd, index, msg, wparam, lparam)),
        // A window that is not a bar's yet is still being created. Its size
        // message must not reach bar 0: that would give bar 0's buffer the new
        // window's small size, and bar 0 would show only that part of itself.
        None => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn handle_message(
    hwnd: HWND,
    index: usize,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            match host_of(index) {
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
            if let Some(h) = host_of(index) {
                let w = (lparam.0 & 0xFFFF) as i32;
                let ht = ((lparam.0 >> 16) & 0xFFFF) as i32;
                h.resize(w, ht);
            }
            LRESULT(0)
        }
        WM_APPBAR_CALLBACK => {
            if wparam.0 as u32 == ABN_POSCHANGED {
                position_appbar(hwnd, index, true);
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            position_appbar(hwnd, index, true);
            LRESULT(0)
        }
        WM_CONFIG_CHANGED => {
            // Debounce: editors fire several events per save.
            SetTimer(hwnd, TIMER_RELOAD, 200, None);
            LRESULT(0)
        }
        WM_REPOSITION => {
            position_appbar(hwnd, index, true);
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_RELOAD => {
                    let _ = KillTimer(hwnd, TIMER_RELOAD);
                    reload_config();
                }
                TIMER_FULLSCREEN => fullscreen_tick(),
                TIMER_AUTOHIDE => autohide_tick(),
                TIMER_REAPPLY => {
                    // Explorer restarted: its new taskbar is visible again and
                    // every bar lost its registration.
                    let _ = KillTimer(hwnd, TIMER_REAPPLY);
                    let cfg = current_config();
                    let mode = cfg
                        .bars
                        .iter()
                        .map(|b| b.panel.hide_native_taskbar)
                        .fold(TaskbarMode::Off, strictest);
                    taskbar::apply(mode);
                    // The shell forgot every appbar: place each bar again, and
                    // let it register itself with the shell.
                    WINDOWS.with(|w| {
                        for b in w.borrow_mut().iter_mut() {
                            b.registered = false;
                        }
                    });
                    for i in 0..WINDOWS.with(|w| w.borrow().len()) {
                        let other = bar_hwnd(i);
                        if other.0.is_null() {
                            continue;
                        }
                        position_appbar(other, i, true);
                    }
                }
                host::TIMER_SLINT => {
                    if let Some(h) = host_of(index) {
                        h.pump();
                    }
                }
                tooltip::TIMER_TIP => tooltip::tick(),
                _ => {}
            }
            LRESULT(0)
        }
        host::WM_PUMP => {
            if let Some(h) = host_of(index) {
                h.on_wake();
            }
            LRESULT(0)
        }
        host::WM_RELAYOUT => {
            if let Some(h) = host_of(index) {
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
            if let Some(h) = host_of(index) {
                let (x, y) = mouse_pos(lparam);
                h.pointer_moved(x, y);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(h) = host_of(index) {
                h.pointer_exited();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            SetCapture(hwnd);
            if let Some(h) = host_of(index) {
                let (x, y) = mouse_pos(lparam);
                h.pointer_button(x, y, button_for(msg), true);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let _ = ReleaseCapture();
            if let Some(h) = host_of(index) {
                let (x, y) = mouse_pos(lparam);
                h.pointer_button(x, y, button_for(msg), false);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => {
            WINDOWS.with(|w| {
                let mut w = w.borrow_mut();
                if index < w.len() {
                    w.remove(index);
                }
            });
            HOSTS.with(|h| {
                let mut h = h.borrow_mut();
                if index < h.len() {
                    h.remove(index);
                }
            });
            // A bar that was removed is not the end of the program.
            let rebuilding = REBUILDING.with(|r| r.get());
            let empty = WINDOWS.with(|w| w.borrow().is_empty());
            if empty && !rebuilding {
                cleanup();
                PostQuitMessage(0);
            }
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
    // `officiumsera --restore-taskbar`: emergency repair, then exit.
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
    let _single =
        unsafe { CreateMutexW(None, false, w!("Local\\OfficiumseraPanelSingleInstance"))? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        eprintln!("Officiumsera Panel is already running.");
        return Ok(());
    }

    // Panic hook: put the user's taskbar back before dying.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        cleanup();
        default_hook(info);
    }));

    // An older build wrote its start with Windows value under another name.
    autostart::migrate_old_name();

    // A game or another fullscreen app owns the screen: the panel keeps off the
    // desktop until it ends. Every repair of the taskbar waits for that, because
    // it changes the work area under the app, and Windows can move the app in
    // answer (it came back on another monitor for one user).
    let behind_game = taskbar::fullscreen_app_details();
    FULLSCREEN.with(|f| f.set(behind_game.is_some()));
    if let Some(what) = &behind_game {
        eprintln!("a fullscreen app is in front ({what}): the bars and the taskbar wait");
    } else {
        // A previous run may have died with the taskbar hidden.
        if taskbar::recover_stale_state() {
            eprintln!("Recovered taskbar from a previous crash.");
        }
        // A run that was killed had no chance to undo its auto-hide change.
        taskbar::undo_stale_autohide();
    }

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

        register_panel_class()?;

        // One window and one host per bar, all still hidden.
        for i in 0..cfg.bars.len() {
            open_bar(i);
        }
        // The popups must exist before the modules start: the launcher hooks
        // its callbacks up while starting.
        popup::init();
        let mode = cfg
            .bars
            .iter()
            .map(|b| b.panel.hide_native_taskbar)
            .fold(TaskbarMode::Off, strictest);
        taskbar::apply(mode);
        // If a fullscreen app was in front, the mode waits; this timer tries it
        // again until the app is gone.
        let first = bar_hwnd(0);
        if !first.0.is_null() {
            SetTimer(first, TIMER_FULLSCREEN, 1000, None);
            SetTimer(first, TIMER_AUTOHIDE, 100, None);
        }
        // Now the modules know the real size of their bar, and the task list
        // knows how long its dock must be. Each bar shows once, at that length.
        for i in 0..cfg.bars.len() {
            apply_bar(i, &cfg);
        }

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
