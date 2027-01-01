//! Step 3: Slint-rendered modules inside our own Win32 appbar window.
//! This file owns the window, appbar registration, config reloading and
//! message routing. Drawing lives in host.rs, modules in modules/.

// A release build starts without a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod apps;
mod autostart;
mod calc;
mod calendar;
mod config;
mod cursor;
mod host;
mod import;
mod jumplist;
mod keepawake;
mod keys;
mod layout;
mod log;
mod menu;
mod mixer;
mod modules;
mod monitor;
mod notices;
mod opus;
mod pack;
mod player;
mod popup;
mod processes;
mod power;
mod radio;
mod search;
mod schedule;
mod screenshot;
mod session;
mod smtc;
mod taskbar;
mod theme;
mod titlebar;
mod tooltip;
mod ui;
mod update;
mod volume;
mod volume_osd;
mod weather;
mod world_clock;
mod zones;
mod brightness;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Instant;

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
/// Our own save: reload the config now, without the watcher's wait.
const WM_CONFIG_RELOAD: u32 = WM_APP + 6;
/// Look at the Windows mode after a color change message.
const WM_THEME_CHECK: u32 = WM_APP + 7;
/// Look at the accent after a wallpaper sample or a wallpaper change.
const WM_ACCENT_CHECK: u32 = WM_APP + 8;
/// Windows says the DWM colorization color (the accent color) changed.
const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;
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
/// Sets the shell up again once, after the last bar of a batch is placed.
const TIMER_SHELL: usize = 7;
/// Checks the Windows light or dark mode for a change that no message told.
const TIMER_THEME: usize = 8;
/// A short second look after a color change message.
const TIMER_THEME_RETRY: usize = 9;
/// Checks the time-of-day schedule at each new minute.
const TIMER_SCHEDULE: usize = 10;
/// How close the pointer must come to an edge to pull a hidden bar out.
const AUTOHIDE_BAND: i32 = 3;
/// The pointer may wobble this far outside the bar before it goes away.
const AUTOHIDE_FRINGE: i32 = 2;

/// True when at least one bar uses auto-hide, so the pointer timer can return
/// at once when none does.
static AUTOHIDE_IN_USE: AtomicBool = AtomicBool::new(false);

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);
/// The file stamp of the config last applied, so a reload asked for twice
/// (by our own save and by the watcher) does its work only once.
static LAST_CONFIG_STAMP: Mutex<Option<(u64, u128)>> = Mutex::new(None);
/// The Windows modes last seen, so a look that finds no change does no work.
static THEME_MODES: Mutex<Option<(bool, bool)>> = Mutex::new(None);

/// The accent the bars showed last, so a look that finds no change does no
/// work.
static ACCENT_SHOWN: Mutex<Option<u32>> = Mutex::new(None);
/// True while a look at the Windows mode and accent is waiting in the message
/// queue: several messages about one change need only one look.
static THEME_CHECK_PENDING: AtomicBool = AtomicBool::new(false);
/// Short retries left for a Windows mode change whose registry value lands
/// after the message that announced it.
static THEME_RETRIES: AtomicU8 = AtomicU8::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// True once Windows has ended the session and the cleanup has started.
static SESSION_ENDING: AtomicBool = AtomicBool::new(false);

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
    /// The screen the bar was last placed on.
    monitor: Option<RECT>,
    /// The rectangle the shell keeps for the bar. When it changes, the shell
    /// must work the space out again, or a window stays over the bar.
    reserved: Option<RECT>,
    /// True while an island bar shows its full row of modules.
    island_open: bool,
    /// When the pointer left an open island, for the auto-close.
    island_left: Option<std::time::Instant>,
    /// The peek in the closed capsule, with its end time: (ends, kind).
    island_peek: Option<(std::time::Instant, u8)>,
}

// Slint objects aren't Send, so the bars live on the UI thread only.
thread_local! {
    /// The bars' windows, in config order.
    static WINDOWS: RefCell<Vec<BarWindow>> = const { RefCell::new(Vec::new()) };
    /// The Slint host of each bar, in the same order.
    static HOSTS: RefCell<Vec<Option<Rc<Host>>>> = const { RefCell::new(Vec::new()) };
    /// The bar whose modules run now. A module, or a popup it opened, reads
    /// this to know which bar it belongs to.
    static ACTIVE_BAR: Cell<usize> = const { Cell::new(0) };
    /// True while every window is made again, so closing one is not "quit".
    static REBUILDING: Cell<bool> = const { Cell::new(false) };
    /// True while a fullscreen app is in front. The bars hide then, and the
    /// panel touches neither the taskbar nor the work area.
    static FULLSCREEN: Cell<bool> = const { Cell::new(false) };
    /// The screen the fullscreen app fills, while one is in front. Only the
    /// bars on that screen hide: a game on one screen leaves the rest alone.
    static FULLSCREEN_MON: Cell<Option<RECT>> = const { Cell::new(None) };
    /// True when the shell must be set up again. It waits for the timer, so
    /// the work area is taken and given back once, not once for every bar.
    static SHELL_DIRTY: Cell<bool> = const { Cell::new(false) };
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
    bar_rect_at(active_bar())
}

/// Where one bar is on screen, by its index.
pub fn bar_rect_at(index: usize) -> Option<RECT> {
    WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.rect))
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

/// The screen the bar was placed on, so a move to another screen can be seen.
fn bar_monitor(index: usize) -> Option<RECT> {
    WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.monitor))
}

/// The rectangle the shell last kept for the bar.
fn bar_reserved(index: usize) -> Option<RECT> {
    WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.reserved))
}

fn set_bar_reserved(index: usize, rect: RECT) {
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.reserved = Some(rect);
        }
    });
}

fn set_bar_monitor(index: usize, rect: RECT) {
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.monitor = Some(rect);
        }
    });
}

fn clear_bar_reserved(index: usize) {
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.reserved = None;
        }
    });
}

fn island_is_open(index: usize) -> bool {
    WINDOWS.with(|w| {
        w.borrow()
            .get(index)
            .map(|b| b.island_open)
            .unwrap_or(false)
    })
}

fn island_mark_left(index: usize, at: Option<std::time::Instant>) {
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.island_left = at;
        }
    });
}

fn island_left_at(index: usize) -> Option<std::time::Instant> {
    WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.island_left))
}

/// Open or close an island bar. The host lays its modules out again, and the
/// window takes its new size.
pub fn set_island_open(index: usize, open: bool) {
    let cfg = current_config();
    let Some(bar) = cfg.bars.get(index) else {
        return;
    };
    if bar.panel.mode != Mode::Island || island_is_open(index) == open {
        return;
    }
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.island_open = open;
            b.island_left = None;
            b.island_peek = None;
        }
    });
    if let Some(h) = host_of(index) {
        h.set_island_open(open);
    }
    let hwnd = bar_hwnd(index);
    if !hwnd.0.is_null() {
        position_appbar(hwnd, index, true);
    }
    // The resize already pumps for the new window size; pump again for the
    // case where the window keeps its size (or cannot move now).
    if let Some(h) = host_of(index) {
        h.pump();
    }
}

/// Show a peek in a closed island's capsule for `ms` milliseconds.
pub fn set_island_peek(index: usize, kind: u8, ms: u64) {
    let cfg = current_config();
    let Some(bar) = cfg.bars.get(index) else {
        return;
    };
    if bar.panel.mode != Mode::Island || island_is_open(index) {
        return;
    }
    let until = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    WINDOWS.with(|w| {
        if let Some(b) = w.borrow_mut().get_mut(index) {
            b.island_peek = Some((until, kind));
        }
    });
    let hwnd = bar_hwnd(index);
    if !hwnd.0.is_null() {
        position_appbar(hwnd, index, true);
    }
}

/// Right-click on an island peek: hide it at once, and put the window back
/// to the small pill.
pub fn dismiss_island_peek(index: usize) {
    let had = WINDOWS.with(|w| {
        w.borrow_mut()
            .get_mut(index)
            .and_then(|b| b.island_peek.take())
            .is_some()
    });
    if !had {
        return;
    }
    if let Some(h) = host_of(index) {
        h.dismiss_peek();
    }
    let hwnd = bar_hwnd(index);
    if !hwnd.0.is_null() {
        position_appbar(hwnd, index, true);
    }
}

/// Remove an island's peek, and put its window back to the small pill.
pub fn clear_island_peek(index: usize) {
    let had = WINDOWS.with(|w| {
        w.borrow_mut()
            .get_mut(index)
            .and_then(|b| b.island_peek.take())
            .is_some()
    });
    if !had {
        return;
    }
    if let Some(h) = host_of(index) {
        h.clear_island_peek_ui();
    }
    let hwnd = bar_hwnd(index);
    if !hwnd.0.is_null() {
        position_appbar(hwnd, index, true);
    }
}

/// A click on an island peek: an alert opens its dialog, every other peek
/// opens the module row.
pub fn island_peek_click(index: usize) {
    let kind = WINDOWS.with(|w| {
        w.borrow()
            .get(index)
            .and_then(|b| b.island_peek.map(|(_, kind)| kind))
    });
    if kind == Some(4) {
        clear_island_peek(index);
        with_bar(index, crate::modules::weather::show_alert);
    } else {
        set_island_open(index, true);
    }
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

/// True when the settings window saved only program-wide options (the accent
/// or the wallpaper). The next config reload can skip the bar setup: no bar
/// or module setting changed.
static PROGRAM_SAVE: AtomicBool = AtomicBool::new(false);

/// Mark the next config reload as one that changed no bar. Call it right
/// after the settings window saves the accent or the wallpaper.
pub fn mark_program_save() {
    PROGRAM_SAVE.store(true, Ordering::SeqCst);
}

/// Ask the bars to read the config file again. The settings window calls this
/// after it saves: the file watcher also does this, but a change made by our
/// own window must not depend on the watcher.
pub fn request_reload() {
    let hwnd = bar_hwnd(0);
    if !hwnd.0.is_null() {
        unsafe {
            let _ = PostMessageW(hwnd, WM_CONFIG_RELOAD, WPARAM(0), LPARAM(0));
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

/// The screen of the active bar, to keep the popup on it.
pub fn monitor_rect() -> RECT {
    monitor_of_bar(&current_config(), active_bar())
}

/// Which screen edge the active bar sits on, so the popup opens the right way.
pub fn bar_edge() -> Edge {
    bar_edge_at(active_bar())
}

/// Which screen edge one bar sits on, by its index.
pub fn bar_edge_at(index: usize) -> Edge {
    current_config()
        .bars
        .get(index)
        .map(|b| b.panel.edge)
        .unwrap_or(Edge::Bottom)
}

/// The length of the screen edge one bar sits along, in logical pixels. A dock
/// or island cannot be longer than this: the settings slider stops here.
pub fn monitor_edge_length(cfg: &Config, index: usize, edge: Edge) -> i32 {
    let mon = monitor_of_bar(cfg, index);
    let hwnd = bar_hwnd(index);
    let dpi = if hwnd.0.is_null() { 96 } else { panel_dpi(hwnd) };
    let px = if edge.is_horizontal() {
        mon.right - mon.left
    } else {
        mon.bottom - mon.top
    };
    (px * 96 / dpi).max(1)
}

pub fn current_config() -> Config {
    CONFIG
        .lock()
        .unwrap_or_else(|e| e.into_inner())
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

/// Open or close the launcher, for a hotkey or a tap of the Windows key.
///
/// The first bar on the screen under the pointer answers, so each screen
/// opens its own launcher. A screen with no launcher uses the first bar in
/// the file that has one. Every launcher shows the same app list.
pub fn toggle_launcher() {
    let mut cursor = POINT::default();
    let has_cursor = unsafe { GetCursorPos(&mut cursor) }.is_ok();
    let count = HOSTS.with(|h| h.borrow().len());
    let mut chosen = None;
    for i in 0..count {
        let Some(host) = host_of(i) else {
            continue;
        };
        if !host.shows("launcher") {
            continue;
        }
        if chosen.is_none() {
            chosen = Some(i);
        }
        let here = has_cursor
            && bar_monitor(i).is_some_and(|r| {
                cursor.x >= r.left && cursor.x < r.right && cursor.y >= r.top && cursor.y < r.bottom
            });
        if here {
            chosen = Some(i);
            break;
        }
    }
    let Some(index) = chosen else {
        return;
    };
    if let Some(host) = host_of(index) {
        // The bar's own index, so the app list opens beside that bar.
        with_bar(index, || host.toggle_launcher());
    }
}

fn set_config(cfg: Config) {
    // A tap of the Windows key opens the launcher, unless the config keeps
    // Windows' own Start menu on that key.
    keys::apply(cfg.keys.windows_key);
    // The title bar skin follows its own table, which belongs to the program.
    titlebar::apply(&cfg.titlebar);
    // The mouse wheel volume control belongs to the program too: it works
    // over any bar, whether or not a bar shows the volume module.
    volume::set_wheel(cfg.volume.enabled, cfg.volume.steps);
    let autohide = cfg.bars.iter().filter(|b| b.panel.autohide).count();
    if autohide != 0 && !AUTOHIDE_IN_USE.load(Ordering::SeqCst) {
        crate::warn!("auto-hide: {autohide} bar(s) use it");
    }
    AUTOHIDE_IN_USE.store(autohide != 0, Ordering::SeqCst);
    let accent = crate::theme::accent_rgb();
    *CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some(cfg.clone());
    // The window drop areas belong to the program too: they work over any
    // window, whether or not a bar shows a drop module.
    zones::apply(&cfg, accent);
}

fn panel_dpi(hwnd: HWND) -> i32 {
    (unsafe { GetDpiForWindow(hwnd) } as i32).max(96)
}

// ----------------------------------------------------------- mouse wheel ---

thread_local! {
    /// The low-level mouse hook for the volume wheel, once `main` installs it.
    static MOUSE_HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
}

/// The bar a screen point is on, if any. A word over the app list is not on the
/// bar: a bar's rectangle stops at its own edge.
fn bar_at(x: i32, y: i32) -> Option<usize> {
    WINDOWS.with(|w| {
        w.borrow().iter().position(|b| {
            b.rect
                .is_some_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        })
    })
}

/// One notch of the wheel over a bar changes the volume, unless the option is
/// off. It works on any bar, whether or not the bar shows the volume module.
/// The hook runs on the UI thread, so it can reach the modules.
unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_MOUSEWHEEL && volume::wheel_enabled() {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        if let Some(bar) = bar_at(info.pt.x, info.pt.y) {
            // The high word of `mouseData` holds the notches, 120 each.
            let delta = ((info.mouseData >> 16) & 0xffff) as u16 as i16 as i32;
            if delta != 0 {
                volume::nudge(delta / 120);
                volume_osd::show_for_bar(bar);
                host::request_pump();
            }
            // The bar has nothing to scroll, so the wheel stops here.
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

// -------------------------------------------------------------- cleanup ----

/// Everything that must happen on any exit path. Safe to call repeatedly.
/// Put Windows back as it was, then exit so the update helper can replace this
/// program file and start the new version.
pub fn quit_for_update() {
    cleanup();
    std::process::exit(0);
}

fn cleanup() {
    // Save the playlist now, so a quick exit keeps the last list.
    player::flush();
    // Take the drop area overlays away and stop their mouse hook.
    zones::shutdown();
    // Give every skinned window its own frame back, and put the system sizes
    // back when the skin changed them.
    titlebar::shutdown();
    MOUSE_HOOK.with(|slot| {
        if let Some(hook) = slot.take() {
            unsafe {
                let _ = UnhookWindowsHookEx(hook);
            }
        }
    });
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

/// True when a fullscreen app covers the screen this bar is on. A fullscreen
/// app on another screen leaves this bar alone: its peeks and its open row
/// still work.
fn covered_by_fullscreen(cfg: &Config, index: usize) -> bool {
    if !FULLSCREEN.with(|f| f.get()) {
        return false;
    }
    match FULLSCREEN_MON.with(|m| m.get()) {
        Some(mon) => monitor_of_bar(cfg, index) == mon,
        None => true,
    }
}

/// Hide the bars on one screen: a fullscreen app owns that screen. The bars on
/// the other screens stay where they are, and nothing moves them: the app finds
/// the desktop as it left it.
fn hide_bars_on(covered: RECT) {
    let cfg = current_config();
    let count = WINDOWS.with(|w| w.borrow().len()).min(cfg.bars.len());
    for index in 0..count {
        let hwnd = bar_hwnd(index);
        if hwnd.0.is_null() || monitor_of_bar(&cfg, index) != covered {
            continue;
        }
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// Give back the bars that another screen's fullscreen app did not hide.
fn show_bars_not_on(covered: RECT) {
    let cfg = current_config();
    let count = WINDOWS.with(|w| w.borrow().len()).min(cfg.bars.len());
    for index in 0..count {
        let hwnd = bar_hwnd(index);
        if hwnd.0.is_null() || monitor_of_bar(&cfg, index) == covered {
            continue;
        }
        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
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
    let found = taskbar::fullscreen_app_full();
    let full = found.is_some();
    let mon = found.as_ref().map(|(_, m)| *m);
    let was = FULLSCREEN.with(|f| f.get());
    let was_mon = FULLSCREEN_MON.with(|m| m.get());
    FULLSCREEN.with(|f| f.set(full));
    FULLSCREEN_MON.with(|m| m.set(mon));
    if let Some(covered) = mon {
        if !was || was_mon != mon {
            let what = found.as_ref().map(|(d, _)| d.as_str()).unwrap_or("?");
            crate::warn!("fullscreen app in front ({what}): bars on that screen hidden");
        }
        // A bar that is already away stays away, and a bar that a display
        // change brought back goes away again.
        hide_bars_on(covered);
        show_bars_not_on(covered);
    } else {
        if !was {
            return;
        }
        crate::warn!("fullscreen app gone: bars back");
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
    let count = WINDOWS.with(|w| w.borrow().len()).min(cfg.bars.len());
    // A menu or the settings window keeps the bar out: the pointer leaves the
    // bar to use it.
    let blocked = popup::any_open();
    if blocked {
        return;
    }
    for index in 0..count {
        let p = &cfg.bars[index].panel;
        if !p.autohide || p.mode == Mode::Island {
            continue;
        }
        let Some(full) = WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.full)) else {
            continue;
        };
        let shown = bar_shown(index);
        // Each bar comes out of, and goes back to, its own screen's edge.
        let mon = monitor_of_bar(&cfg, index);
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
            crate::warn!(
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

/// One screen, as Windows lists it.
#[derive(Clone)]
struct Monitor {
    rc: RECT,
    /// The main screen comes first in the list.
    primary: bool,
}

thread_local! {
    /// The screens, main one first. Read at startup and on a display change.
    static MONITORS: RefCell<Vec<Monitor>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn collect_monitor(
    hmon: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut info).as_bool() {
        let list = &mut *(data.0 as *mut Vec<Monitor>);
        list.push(Monitor {
            rc: info.rcMonitor,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    TRUE
}

/// Read the screens again: one was added, removed or moved.
fn refresh_monitors() {
    let mut found: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(&mut found as *mut Vec<Monitor> as isize),
        );
    }
    if found.is_empty() {
        let rc = primary_monitor_rect();
        found.push(Monitor {
            rc,
            primary: true,
        });
    }
    // The main screen first, then the others from left to right. The settings
    // window numbers the screens in this order, and so does the config file.
    found.sort_by_key(|m| (!m.primary, m.rc.left, m.rc.top));
    MONITORS.with(|m| *m.borrow_mut() = found);
}

fn monitors() -> Vec<Monitor> {
    let known = MONITORS.with(|m| m.borrow().clone());
    if !known.is_empty() {
        return known;
    }
    refresh_monitors();
    MONITORS.with(|m| m.borrow().clone())
}

/// How many screens the panel knows.
pub fn monitor_count() -> i32 {
    monitors().len().max(1) as i32
}

/// The screens as the settings window lists them, in the order the config
/// file numbers them.
pub fn monitor_names() -> Vec<String> {
    monitors()
        .iter()
        .enumerate()
        .map(|(i, m)| {
            if m.primary {
                format!("Screen {} (main)", i + 1)
            } else {
                format!("Screen {}", i + 1)
            }
        })
        .collect()
}

/// The screen rectangle of one screen, in the order the settings window and the
/// config file number them: 0 is the main screen. Used by the wallpaper module
/// to match Windows' wallpaper monitors to these numbers.
pub fn monitor_rect_at(index: usize) -> Option<RECT> {
    monitors().get(index).map(|m| m.rc)
}

/// The part of one screen that no bar keeps now, in physical pixels: its work
/// area. Windows already takes the Windows taskbar and every bar that keeps
/// room out of it, so the bars are not cut out a second time. Used by the
/// window drop areas.
pub fn screen_free_rect(screen: usize) -> RECT {
    let all = monitors();
    let mon = all
        .get(screen)
        .or_else(|| all.first())
        .map(|m| m.rc)
        .unwrap_or_else(primary_monitor_rect);
    work_area_of(mon)
}

/// Ask Windows for the current work area of the screen with rectangle `mon`.
/// The work area changes when the taskbar or a bar comes, goes or changes
/// size, so it is read fresh each time and not kept in the monitor list.
fn work_area_of(mon: RECT) -> RECT {
    unsafe {
        let hmon = MonitorFromRect(&mon, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let work = info.rcWork;
            if work.right > work.left && work.bottom > work.top {
                return work;
            }
        }
    }
    mon
}

/// The part of a screen that no bar keeps. A window placed here stays clear of
/// every bar on that screen, so no bar draws over it.
pub fn free_rect(mon: RECT) -> RECT {
    let cfg = current_config();
    let hwnd = bar_hwnd(active_bar());
    let dpi = if hwnd.0.is_null() {
        96
    } else {
        panel_dpi(hwnd)
    };
    let s = |v: i32| v * dpi / 96;
    let mut rc = mon;
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        let depth = cfg
            .bars
            .iter()
            .enumerate()
            .filter(|(i, b)| {
                b.panel.mode != Mode::Island
                    && b.panel.edge == edge
                    && !b.panel.autohide
                    && monitor_of_bar(&cfg, *i) == mon
            })
            .map(|(_, b)| {
                let margin = if b.panel.mode == Mode::Dock {
                    s(b.panel.dock_margin)
                } else {
                    0
                };
                s(b.panel.thickness) + margin
            })
            .max()
            .unwrap_or(0);
        match edge {
            Edge::Top => rc.top += depth,
            Edge::Bottom => rc.bottom -= depth,
            Edge::Left => rc.left += depth,
            Edge::Right => rc.right -= depth,
        }
    }
    rc
}

/// The screen a bar sits on. A number the config asks for that is not there
/// means the main screen.
pub fn monitor_of_bar(cfg: &Config, index: usize) -> RECT {
    let n = cfg
        .bars
        .get(index)
        .map(|b| b.panel.monitor.max(1) as usize)
        .unwrap_or(1);
    let all = monitors();
    all.get(n - 1)
        .or_else(|| all.first())
        .map(|m| m.rc)
        .unwrap_or_else(primary_monitor_rect)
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
    if p.autohide || p.mode == Mode::Island {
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
    let mut bars = String::new();
    for b in &cfg.bars {
        bars.push_str(&format!(
            " [{} {} auto-hide {}]",
            b.panel.name,
            b.panel.edge.word(),
            b.panel.autohide
        ));
    }
    crate::warn!("shell rebuilt:{bars}");
}

/// How much of the screen the bars on one edge keep, in device pixels at `dpi`.
/// 0 when no bar sits there.
fn edge_reserved(cfg: &Config, edge: Edge, dpi: i32, mon: RECT) -> i32 {
    let s = |v: i32| v * dpi / 96;
    cfg.bars
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            b.panel.mode != Mode::Island && b.panel.edge == edge && monitor_of_bar(cfg, *i) == mon
        })
        .map(|(_, b)| {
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

    // The bar lies on its own screen, and keeps the whole of that screen's
    // edge: a bar on another screen takes nothing from it.
    let mon = monitor_of_bar(cfg, index);
    let mut rc = mon;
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
        let top = edge_reserved(cfg, Edge::Top, dpi, mon);
        let bottom = edge_reserved(cfg, Edge::Bottom, dpi, mon);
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

/// The length of an island peek along the edge, logical pixels.
fn peek_length(kind: u8, horizontal: bool) -> i32 {
    match (kind, horizontal) {
        (1, true) => 230,
        (1, false) => 150,
        (2, true) => 130,
        (2, false) => 84,
        (3, true) => 160,
        (3, false) => 104,
        (4, true) => 320,
        (4, false) => 176,
        (5, true) => 210,
        (5, false) => 120,
        (6, true) => 150,
        (6, false) => 100,
        (7, true) => 140,
        (7, false) => 96,
        _ => {
            if horizontal {
                124
            } else {
                72
            }
        }
    }
}

/// Width of a side island peek. A side capsule is only 32 px wide, which
/// splits words on a narrow line, so a peek grows inward to fit its text.
fn peek_width(kind: u8) -> i32 {
    match kind {
        1 => 132,
        2 => 72,
        3 => 104,
        4 => 132,
        5 => 132,
        6 => 80,
        7 => 80,
        _ => config::ISLAND_CAPSULE,
    }
}

/// Place an island bar: a floating pill at the middle of its edge. It keeps
/// no room on the desktop, like an auto-hide bar. Closed, it is a small pill;
/// open, it is as long as its modules need, up to the edge.
fn position_island(hwnd: HWND, index: usize, cfg: &Config, p: &PanelCfg, dpi: i32, show: bool) {
    let s = |v: i32| v * dpi / 96;
    let mon = monitor_of_bar(cfg, index);
    let was = bar_registered(index);
    if was {
        unregister_appbar(hwnd);
        set_bar_registered(index, false);
    }
    let had_space = bar_reserved(index).is_some();
    clear_bar_reserved(index);
    let new_screen = matches!(bar_monitor(index), Some(prev) if prev != mon);
    set_bar_monitor(index, mon);
    if was || had_space || new_screen {
        shell_needs_rebuild();
    }
    // The closed capsule is always thin. The bar's thickness sets only the
    // height of the open row. A peek on a side edge is wider, so its text
    // wraps at words and not in the middle of one.
    let open = island_is_open(index);
    let peek = WINDOWS.with(|w| {
        w.borrow()
            .get(index)
            .and_then(|b| b.island_peek.map(|(_, kind)| kind))
    });
    let thickness = if open {
        s(p.thickness)
    } else {
        match (peek, p.edge.is_horizontal()) {
            (Some(kind), false) => s(peek_width(kind)),
            _ => s(config::ISLAND_CAPSULE),
        }
    };
    let margin = s(p.dock_margin);
    let edge_len = if p.edge.is_horizontal() {
        mon.right - mon.left
    } else {
        mon.bottom - mon.top
    };
    let len = if open {
        let content = cfg
            .bars
            .get(index)
            .map(|b| b.content_length(dpi))
            .unwrap_or(0);
        let asked = WINDOWS
            .with(|w| w.borrow().get(index).map(|b| b.dock_want))
            .unwrap_or(0)
            .max(0);
        let want = if asked > 0 { asked } else { content };
        let limit = edge_len - 2 * margin;
        let max_len = if p.dock_max_length > 0 {
            s(p.dock_max_length).min(limit)
        } else {
            limit
        };
        want.min(max_len.max(1))
    } else {
        // Small pill: the time and maybe the song cover, or a peek with its
        // own length. A pill along a side stacks its items, so it is shorter
        // than one along the top or bottom.
        let logical = match peek {
            Some(kind) => peek_length(kind, p.edge.is_horizontal()),
            None => {
                if p.edge.is_horizontal() {
                    124
                } else {
                    72
                }
            }
        };
        s(logical).min((edge_len - 2 * margin).max(1))
    };
    let mut win = RECT::default();
    if p.edge.is_horizontal() {
        win.left = mon.left + (edge_len - len) / 2;
        win.right = win.left + len;
        if p.edge == Edge::Top {
            win.top = mon.top + margin;
            win.bottom = win.top + thickness;
        } else {
            win.bottom = mon.bottom - margin;
            win.top = win.bottom - thickness;
        }
    } else {
        win.top = mon.top + (edge_len - len) / 2;
        win.bottom = win.top + len;
        if p.edge == Edge::Left {
            win.left = mon.left + margin;
            win.right = win.left + thickness;
        } else {
            win.right = mon.right - margin;
            win.left = win.right - thickness;
        }
    }
    win.left = win.left.max(mon.left);
    win.top = win.top.max(mon.top);
    win.right = win.right.min(mon.right).max(win.left);
    win.bottom = win.bottom.min(mon.bottom).max(win.top);
    set_bar_shown(index, true);
    set_bar_full(index, win);
    set_bar_rect(index, win);
    unsafe {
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

/// Close an open island after the pointer has been away for a short time.
fn island_tick() {
    let cfg = current_config();
    let count = WINDOWS.with(|w| w.borrow().len()).min(cfg.bars.len());
    let now = std::time::Instant::now();
    let mut any = false;
    for (index, bar) in cfg.bars.iter().enumerate().take(count) {
        if bar.panel.mode != Mode::Island || covered_by_fullscreen(&cfg, index) {
            continue;
        }
        if island_is_open(index) {
            any = true;
            continue;
        }
        let mut pt = POINT::default();
        let cursor_ok = unsafe { GetCursorPos(&mut pt) }.is_ok();
        let peek = WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.island_peek));
        let Some((until, kind)) = peek else {
            continue;
        };
        if kind == 6 {
            let running = crate::popup::stopwatch_running().is_some();
            let dismissed = host_of(index).is_some_and(|h| h.live_dismissed());
            if !running || dismissed {
                clear_island_peek(index);
            }
            continue;
        }
        if now >= until {
            clear_island_peek(index);
            continue;
        }
        // Keep a peek open while the pointer rests on the capsule.
        if !cursor_ok {
            continue;
        }
        let Some(rc) = WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.rect)) else {
            continue;
        };
        let inside = pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom;
        if inside {
            let hold = std::time::Duration::from_millis(1000);
            let until = now + hold;
            WINDOWS.with(|w| {
                if let Some(b) = w.borrow_mut().get_mut(index) {
                    if let Some(p) = b.island_peek.as_mut() {
                        p.0 = until;
                    }
                }
            });
            if let Some(h) = host_of(index) {
                h.hold_peek(1000);
            }
        }
    }
    if !any || popup::any_open() {
        return;
    }
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return;
    }
    for (index, bar) in cfg.bars.iter().enumerate().take(count) {
        if bar.panel.mode != Mode::Island
            || !island_is_open(index)
            || covered_by_fullscreen(&cfg, index)
        {
            continue;
        }
        let Some(rc) = WINDOWS.with(|w| w.borrow().get(index).and_then(|b| b.rect)) else {
            continue;
        };
        let inside = pt.x >= rc.left - AUTOHIDE_FRINGE
            && pt.x < rc.right + AUTOHIDE_FRINGE
            && pt.y >= rc.top - AUTOHIDE_FRINGE
            && pt.y < rc.bottom + AUTOHIDE_FRINGE;
        if inside {
            island_mark_left(index, None);
        } else if island_left_at(index).is_none() {
            island_mark_left(index, Some(std::time::Instant::now()));
        } else if island_left_at(index).is_some_and(|t| t.elapsed().as_millis() >= 2500) {
            set_island_open(index, false);
        }
    }
}

/// Reserve space with the shell (QUERYPOS/SETPOS), then place the window.
/// The resulting WM_SIZE tells the host to re-layout and redraw.
/// `show` is false for the first placement at startup: it gives the bar the
/// size it will have, so the first frame drawn is already the right layout.
fn position_appbar(hwnd: HWND, index: usize, show: bool) {
    let cfg = current_config();
    // The screen belongs to the fullscreen app: no shell call at all now. The
    // bars are placed again when the app is gone (see `fullscreen_tick`). An
    // island on another screen keeps working: it reserves no space, so it
    // only moves its own window.
    if FULLSCREEN.with(|f| f.get()) {
        let island = cfg
            .bars
            .get(index)
            .is_some_and(|b| b.panel.mode == Mode::Island);
        if covered_by_fullscreen(&cfg, index) || !island {
            return;
        }
    }
    let dpi = panel_dpi(hwnd);
    let Some((p, rc)) = bar_strip(&cfg, index, dpi) else {
        return;
    };
    let p = &p;
    if p.mode == Mode::Island {
        position_island(hwnd, index, &cfg, p, dpi, show);
        return;
    }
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
        // A dock along a side stacks its buttons one under another, so it
        // needs more of the edge than one along the top or the bottom.
        let share = if p.edge.is_horizontal() {
            edge_len / 3
        } else {
            edge_len * 2 / 3
        };
        let limit = if p.dock_max_length > 0 {
            s(p.dock_max_length).min(edge_len)
        } else {
            share.max(1)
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

    // A bar never leaves its screen, whatever the shell or a module asked
    // for.
    let mon = monitor_of_bar(&cfg, index);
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

    // An auto-hide bar is no appbar: the shell keeps no room for it, which is
    // how a maximized window gets the whole edge. Dropping the registration is
    // the way to give the space back, and turning auto-hide off registers the
    // bar again.
    //
    // A registration or a new rectangle is not enough on its own: the shell
    // answers SETPOS but keeps the old work area. Every bar is registered
    // again instead, which is the state a fresh start has (see
    // `rebuild_shell`). A bar that moved to another screen must give its old
    // screen's space back too; the first placement is no move, because the bar
    // has no old screen yet.
    let new_screen = matches!(bar_monitor(index), Some(prev) if prev != mon);
    set_bar_monitor(index, mon);
    // The shell keeps space for one exact rectangle. When it changes (another
    // edge, a new thickness, another screen), the shell must work the space out
    // again, or a window stays over the bar.
    let new_space = !p.autohide && bar_reserved(index) != Some(rc);
    set_bar_reserved(index, rc);
    let shell_changed = !p.autohide != bar_registered(index) || new_screen || new_space;
    if shell_changed {
        shell_needs_rebuild();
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

    set_bar_rect(index, win);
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

/// The taskbar setting of every bar, as one: a bar that wants the taskbar
/// hidden hides it for all of them.
pub fn strictest(a: TaskbarMode, b: TaskbarMode) -> TaskbarMode {
    match (a, b) {
        (TaskbarMode::Full, _) | (_, TaskbarMode::Full) => TaskbarMode::Full,
        (TaskbarMode::Autohide, _) | (_, TaskbarMode::Autohide) => TaskbarMode::Autohide,
        _ => TaskbarMode::Off,
    }
}

/// Put a paired layout on the half of the Windows light or dark mode that is
/// set now. The bar follows the Windows mode and the title bar the app mode.
/// Writes the config only when a color or the title bar skin must change.
pub fn follow_windows_mode() {
    let (system_light, apps_light) = theme::modes();
    // Remember the mode: a message about this change needs no second look.
    *THEME_MODES.lock().unwrap_or_else(|e| e.into_inner()) = Some((system_light, apps_light));
    let cfg = config::file_config();
    if !cfg.theme.follow_windows || !cfg.theme.follows_pair() {
        return;
    }
    match config::set_pair_side(&config::config_path(), system_light, apps_light) {
        Ok(true) => {
            config::refresh_baseline();
            let hwnd = bar_hwnd(0);
            if !hwnd.0.is_null() {
                unsafe {
                    let _ = PostMessageW(hwnd, WM_CONFIG_RELOAD, WPARAM(0), LPARAM(0));
                }
            }
            popup::refresh_windows_mode_ui();
        }
        Ok(false) => {}
        Err(e) => crate::warn!("windows mode: could not switch the paired layout: {e}"),
    }
}

/// Read the Windows modes and remember them. True when either mode is not
/// what the last look saw.
fn windows_modes_changed() -> bool {
    let now = theme::modes();
    let mut last = THEME_MODES.lock().unwrap_or_else(|e| e.into_inner());
    let changed = *last != Some(now);
    *last = Some(now);
    changed
}

/// Put the accent color on every bar, every open window and the title bar
/// skins.
fn refresh_accent() {
    let start = Instant::now();
    HOSTS.with(|h| {
        for host in h.borrow().iter().flatten() {
            host.apply_accent();
        }
    });
    log_slow("bar repaint", start, 20);
    let start = Instant::now();
    popup::refresh_accent_theme();
    log_slow("menu colors", start, 20);
    let start = Instant::now();
    popup::refresh_accent_ui();
    log_slow("settings accent controls", start, 20);
    let start = Instant::now();
    titlebar::refresh_accent();
    log_slow("title bar accent", start, 20);
}

/// Write a line to the log when a step took longer than `limit_ms`. Used to
/// find slow steps.
fn log_slow(what: &str, start: Instant, limit_ms: u128) {
    let ms = start.elapsed().as_millis();
    if ms >= limit_ms {
        crate::warn!("accent: {what} took {ms} ms");
    }
}

/// Look at the accent in use: pick a color from a new wallpaper picture and
/// show a changed accent on the bars and windows. True when the accent color
/// changed.
fn accent_check() -> bool {
    let start = Instant::now();
    theme::refresh_wallpaper_accent();
    log_slow("wallpaper accent request", start, 20);
    let word = theme::accent_word();
    let changed = {
        let mut guard = ACCENT_SHOWN.lock().unwrap_or_else(|e| e.into_inner());
        let previous = *guard;
        *guard = Some(word);
        previous.is_none_or(|w| w != word)
    };
    if changed {
        crate::warn!("accent: in use is now #{word:06X}");
        refresh_accent();
    }
    changed
}

/// Ask for a fresh look at the accent color, from the main thread.
pub fn request_accent_check() {
    let hwnd = bar_hwnd(0);
    if !hwnd.0.is_null() {
        unsafe {
            let _ = PostMessageW(hwnd, WM_ACCENT_CHECK, WPARAM(0), LPARAM(0));
        }
    }
}

/// Ask for a look at the Windows mode and accent on the main thread. Several
/// messages about one change need only one look.
unsafe fn request_theme_check(hwnd: HWND) {
    if !THEME_CHECK_PENDING.swap(true, Ordering::SeqCst)
        && PostMessageW(hwnd, WM_THEME_CHECK, WPARAM(0), LPARAM(0)).is_err()
    {
        THEME_CHECK_PENDING.store(false, Ordering::SeqCst);
    }
}

/// The wallpaper module put a picture or a solid color on the main screen:
/// sample the accent from it now.
pub fn wallpaper_applied(picture: Option<std::path::PathBuf>, color: Option<(u8, u8, u8)>) {
    theme::wallpaper_applied(picture, color);
    request_accent_check();
}

/// Ask for a fresh look at the accent color from a worker thread, which can
/// only hold the window as a number.
pub fn post_theme_check(hwnd: isize) {
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(
                HWND(hwnd as *mut std::ffi::c_void),
                WM_ACCENT_CHECK,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// A look at the Windows mode: bring a paired layout to the matching half and
/// show the new mode in the settings window, and follow the accent color. The
/// message that announces a change can come before the registry holds the new
/// value, so a message sets a few short retries.
fn theme_check(fresh: bool) {
    let changed = windows_modes_changed();
    if changed {
        follow_windows_mode();
    }
    let accent_changed = accent_check();
    popup::refresh_windows_mode_ui();
    if fresh {
        THEME_RETRIES.store(3, Ordering::Relaxed);
        schedule_theme_retry();
    } else if changed || accent_changed {
        // The other mode value or the accent color may still be on its way:
        // look again.
        THEME_RETRIES.store(2, Ordering::Relaxed);
        schedule_theme_retry();
    } else {
        let left = THEME_RETRIES.load(Ordering::Relaxed);
        if left > 0 {
            THEME_RETRIES.store(left - 1, Ordering::Relaxed);
            schedule_theme_retry();
        }
    }
}

/// Set the one-shot timer for the next look.
fn schedule_theme_retry() {
    let hwnd = bar_hwnd(0);
    if !hwnd.0.is_null() {
        unsafe {
            SetTimer(hwnd, TIMER_THEME_RETRY, 120, None);
        }
    }
}

/// True when a WM_SETTINGCHANGE message names the Windows theme change, or
/// gives no name (then every change is a reason to look).
fn setting_change_is_colors(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return true;
    }
    let ptr = lparam.0 as *const u16;
    let mut len = 0usize;
    while len < 64 {
        if unsafe { *ptr.add(len) } == 0 {
            break;
        }
        len += 1;
    }
    let name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) });
    name.eq_ignore_ascii_case("ImmersiveColorSet")
        || name.eq_ignore_ascii_case("Desktop")
        || name.eq_ignore_ascii_case("Wallpaper")
}

fn reload_config() {
    let started = Instant::now();
    let skip_bars = PROGRAM_SAVE.swap(false, Ordering::SeqCst);
    let path = config::config_path();
    // The watcher and our own saves can both ask for a reload. Skip it when
    // the file is the same as the one last applied.
    if let Some(stamp) = config::file_stamp_of(&path) {
        if LAST_CONFIG_STAMP
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            == Some(&stamp)
        {
            return;
        }
    }
    match Config::load(&path) {
        Ok(cfg) => {
            *LAST_CONFIG_STAMP.lock().unwrap_or_else(|e| e.into_inner()) =
                config::file_stamp_of(&path);
            let mode = cfg
                .bars
                .iter()
                .map(|b| b.panel.hide_native_taskbar)
                .fold(TaskbarMode::Off, strictest);
            let step = Instant::now();
            set_config(cfg.clone());
            log_slow("config reload: set config", step, 20);
            if !skip_bars {
                let step = Instant::now();
                taskbar::apply(mode);
                log_slow("config reload: taskbar", step, 20);
            }
            // The wallpaper belongs to the program, not to a bar, so it is
            // applied even when no bar holds the wallpaper module.
            let step = Instant::now();
            crate::modules::wallpaper::configure(cfg.wallpaper.clone());
            log_slow("config reload: wallpaper", step, 20);
            // The accent may come from the layout, the wallpaper or Windows.
            let step = Instant::now();
            accent_check();
            log_slow("config reload: accent check", step, 20);
            if !skip_bars {
                let step = Instant::now();
                unsafe {
                    // A bar that came or went needs a window made or dropped. The
                    // windows that stay are kept: the bars never all vanish, and
                    // the modules keep what they hold (the tray keeps its icons).
                    sync_windows(&cfg);
                    for i in 0..cfg.bars.len() {
                        apply_bar(i, &cfg);
                    }
                }
                log_slow("config reload: bars", step, 20);
                // Keep an open app list open across a config reload (reordering
                // its pins saves the config), unless no bar has a launcher now.
                if popup::is_open() && !cfg.bars.iter().any(|b| b.shows("launcher")) {
                    popup::hide();
                }
            }
        }
        // Keep the previous good config running.
        Err(e) => crate::warn!("config error (keeping previous config): {e}"),
    }
    log_slow("config reload", started, 40);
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
            crate::warn!("bar {index}: no module handle: {e}");
            return false;
        }
    };
    let hwnd = match CreateWindowExW(
        // Layered: the bar keeps its own alpha, for a clear bar and round
        // corners.
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED,
        w!("OfficiumseraPanelWindow"),
        w!("Desktailor Panel"),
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
            crate::warn!("bar {index}: could not create the window: {e}");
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
            monitor: None,
            reserved: None,
            island_open: false,
            island_left: None,
            island_peek: None,
        })
    });
    HOSTS.with(|h| h.borrow_mut().push(None));
    let host = match Host::new(hwnd, index) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("bar {index}: UI initialisation failed: {e}");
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
    if extra > 0 {
        // The space the bars that went kept must come back, and the bars that
        // stay may have moved to another edge or grown into that space.
        shell_needs_rebuild();
    }
}

/// Ask for one shell setup instead of one per bar. Every bar that is placed
/// asks before it is made; the setup then runs 30 ms later, after the last
/// one. Doing it for each bar makes the work area go away and come back the
/// same number of times, and every window on the screen moves with it.
fn shell_needs_rebuild() {
    SHELL_DIRTY.with(|d| d.set(true));
    let hwnd = bar_hwnd(0);
    if !hwnd.0.is_null() {
        unsafe {
            SetTimer(hwnd, TIMER_SHELL, 30, None);
        }
    }
}

fn shell_rebuild_tick() {
    if !SHELL_DIRTY.with(|d| d.replace(false)) {
        return;
    }
    let cfg = current_config();
    rebuild_shell(&cfg);
    // The bars keep their room now, so the work area changed: put the drop
    // areas in their new place.
    zones::apply(&cfg, crate::theme::accent_rgb());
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
        WM_DISPLAYCHANGE => {
            // A screen was added, removed or moved: read them again, then place
            // the bar on the screen it belongs to now.
            refresh_monitors();
            if index == 0 {
                // The drop areas sit on the screens: work out their places again.
                zones::apply(&current_config(), crate::theme::accent_rgb());
            }
            position_appbar(hwnd, index, true);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            position_appbar(hwnd, index, true);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            // Windows changed its colors, or another program did: a paired
            // layout may need its other half, and the accent color may have
            // changed. The look happens after this message returns, so a
            // broadcast does not wait for it.
            if setting_change_is_colors(lparam) {
                request_theme_check(hwnd);
            }
            LRESULT(0)
        }
        WM_DWMCOLORIZATIONCOLORCHANGED => {
            // Windows changed the accent color. It sends this message a few
            // times for one change, so one waiting look is enough.
            request_theme_check(hwnd);
            LRESULT(0)
        }
        WM_THEME_CHECK => {
            THEME_CHECK_PENDING.store(false, Ordering::SeqCst);
            theme_check(true);
            LRESULT(0)
        }
        WM_ACCENT_CHECK => {
            accent_check();
            LRESULT(0)
        }
        WM_CONFIG_CHANGED => {
            // Debounce: editors fire several events per save.
            SetTimer(hwnd, TIMER_RELOAD, 200, None);
            LRESULT(0)
        }
        WM_CONFIG_RELOAD => {
            // A save from our own window: apply it now. A watcher event that
            // follows finds the same file stamp and does no work.
            let _ = KillTimer(hwnd, TIMER_RELOAD);
            reload_config();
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
                TIMER_SHELL => {
                    let _ = KillTimer(hwnd, TIMER_SHELL);
                    shell_rebuild_tick();
                }
                TIMER_FULLSCREEN => fullscreen_tick(),
                TIMER_THEME => theme_check(false),
                TIMER_THEME_RETRY => {
                    let _ = KillTimer(hwnd, TIMER_THEME_RETRY);
                    theme_check(false);
                }
                TIMER_SCHEDULE => schedule::tick(),
                TIMER_AUTOHIDE => {
                    autohide_tick();
                    island_tick();
                }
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
        keys::WM_WIN_TAP => {
            toggle_launcher();
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                keys::HOTKEY_LAUNCHER => toggle_launcher(),
                keys::HOTKEY_SETTINGS => crate::popup::show_settings(),
                keys::HOTKEY_MEDIA_PLAY => {
                    crate::modules::media::hotkey_play();
                    crate::host::request_pump();
                }
                keys::HOTKEY_MEDIA_NEXT => {
                    crate::modules::media::hotkey_next();
                    crate::host::request_pump();
                }
                keys::HOTKEY_MEDIA_PREV => {
                    crate::modules::media::hotkey_prev();
                    crate::host::request_pump();
                }
                keys::HOTKEY_MEDIA_STOP => {
                    crate::modules::media::hotkey_stop();
                    crate::host::request_pump();
                }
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
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT && host::keep_cursor() {
                LRESULT(1)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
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
        WM_QUERYENDSESSION => {
            // Allow Windows to shut down or sign out. The clean-up runs in
            // WM_ENDSESSION, when Windows will not cancel the shutdown.
            LRESULT(1)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                // Put the system title bar sizes and taskbar back before
                // Windows kills this process. Other bar windows get the same
                // message; do the work once.
                if !SESSION_ENDING.swap(true, Ordering::SeqCst) {
                    cleanup();
                }
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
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
    let args: Vec<String> = std::env::args().collect();
    // The taskbar guard helpers: the second step that starts the guard on its
    // own, and the guard that waits for this program and restores the taskbar.
    if args.get(1).map(String::as_str) == Some("--taskbar-guard-spawn") {
        if let Some(pid) = args.get(2).and_then(|p| p.parse::<u32>().ok()) {
            taskbar::guard_spawn(pid);
        }
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--taskbar-guard") {
        if let Some(pid) = args.get(2).and_then(|p| p.parse::<u32>().ok()) {
            taskbar::guard_wait(pid);
        }
        return Ok(());
    }
    // `officiumsera --restore-taskbar`: emergency repair, then exit.
    if args.iter().any(|a| a == "--restore-taskbar") {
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

    // `officiumsera --restore-titlebars`: put the system caption and border
    // sizes back after a bad exit, then exit.
    if args.iter().any(|a| a == "--restore-titlebars") {
        if titlebar::restore_metrics() {
            println!("Restored the window title bar sizes.");
        } else {
            println!("There was nothing to restore.");
        }
        return Ok(());
    }

    // Single instance: a second copy would mistake our state file for a crash.
    let _single =
        unsafe { CreateMutexW(None, false, w!("Local\\OfficiumseraPanelSingleInstance"))? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        crate::warn!("Desktailor Panel is already running.");
        return Ok(());
    }

    // Per-monitor DPI awareness first: every screen measurement below, the
    // monitor list and the drop areas, must be in real screen pixels.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // Panic hook: put the user's taskbar back before dying.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        cleanup();
        default_hook(info);
    }));

    // An older build wrote its start with Windows value under another name.
    autostart::migrate_old_name();

    // COM first: the shell is asked for shortcut targets and app icons below,
    // and the first start reads what Windows has pinned.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };

    // A game or another fullscreen app owns the screen: the panel keeps off the
    // desktop until it ends. Every repair of the taskbar waits for that, because
    // it changes the work area under the app, and Windows can move the app in
    // answer (it came back on another monitor for one user).
    let behind_game = taskbar::fullscreen_app_full();
    FULLSCREEN.with(|f| f.set(behind_game.is_some()));
    FULLSCREEN_MON.with(|m| m.set(behind_game.as_ref().map(|(_, r)| *r)));
    if let Some((what, _)) = &behind_game {
        crate::warn!("a fullscreen app is in front ({what}): the bars and the taskbar wait");
    } else {
        // A previous run may have died with the taskbar hidden.
        if taskbar::recover_stale_state() {
            crate::warn!("Recovered taskbar from a previous crash.");
        }
        // A run that was killed had no chance to undo its auto-hide change.
        taskbar::undo_stale_autohide();
    }
    // A previous run that died in the system-sizes layout left thin captions
    // on every window: put the saved sizes back before the bars start.
    if titlebar::restore_metrics() {
        crate::warn!("title bar skins: put the system window sizes back after a previous exit");
    }

    // Config: create defaults if missing; fall back to built-in if broken.
    let path = config::config_path();
    if config::ensure_default_config(&path) {
        // A new config starts with what Windows already has pinned and hidden.
        import::from_windows(&path);
    }
    let mut cfg = Config::load(&path).unwrap_or_else(|e| {
        crate::warn!("config error, using built-in defaults: {e}");
        Config::builtin()
    });
    // A paired layout starts on the half of the Windows mode that is set now.
    if cfg.theme.follow_windows && cfg.theme.follows_pair() {
        let (system_light, apps_light) = theme::modes();
        if cfg.apply_pair_side(system_light, apps_light) {
            if let Err(e) = config::set_pair_side(&path, system_light, apps_light) {
                crate::warn!("windows mode: could not save the matching half: {e}");
            }
            cfg = Config::load(&path).unwrap_or(cfg);
            config::refresh_baseline();
        }
    }
    *LAST_CONFIG_STAMP.lock().unwrap_or_else(|e| e.into_inner()) = config::file_stamp_of(&path);
    set_config(cfg.clone());

    unsafe {
        // Jump lists need each app's id, which the Start Menu shortcuts hold.
        jumplist::warm();
        let _ = SetConsoleCtrlHandler(Some(ctrl_handler), true);
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::SeqCst,
        );

        register_panel_class()?;
        // The screens, before any bar asks which one it sits on.
        refresh_monitors();

        // One window and one host per bar, all still hidden.
        for i in 0..cfg.bars.len() {
            open_bar(i);
        }
        // The keys belong to the first bar's window: it lives as long as the
        // bars do.
        keys::bind(bar_hwnd(0));
        // Follow the Windows media session, for browsers and other players.
        session::start();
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
            SetTimer(first, TIMER_THEME, 2000, None);
            SetTimer(first, TIMER_SCHEDULE, 1000, None);
        }
        // Now the modules know the real size of their bar, and the task list
        // knows how long its dock must be. Each bar shows once, at that length.
        for i in 0..cfg.bars.len() {
            apply_bar(i, &cfg);
        }
        // The bars are placed and the taskbar is set: the drop areas can sit
        // in the work area that is left now.
        zones::apply(&cfg, crate::theme::accent_rgb());

        // The wheel over a bar changes the volume, while a bar shows it.
        match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0) {
            Ok(hook) => MOUSE_HOOK.with(|slot| slot.set(Some(hook))),
            Err(e) => crate::warn!("volume wheel: could not watch the mouse: {e}"),
        }

        let _watcher = start_watcher(path.clone());
        crate::warn!("Config: {}", path.display());
        // Start the accent from the config: a wallpaper sample may need a
        // moment.
        accent_check();
        update::check_at_startup(cfg.update.automatic);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    cleanup();
    Ok(())
}
