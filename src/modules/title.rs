//! Window title: the name of the focused window.
//!
//! The bar has no menu bar module: a real menu belongs to the program that owns
//! the window, and Windows gives no way to copy it. The focused window's title
//! is the part a bar can show.
//!
//! A WinEvent hook tells us when the focus or a title changes, so polling is
//! rare: `poll` only reads the title when the hook said it changed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use slint::ComponentHandle;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::Module;
use crate::config::BarCfg;
use crate::ui::{PanelWindow, TitleState};

static TITLE_DIRTY: AtomicBool = AtomicBool::new(true);

/// The last window that was not ours: its handle and its title. While one of
/// our own windows has the focus (the settings window, for example), the bar
/// keeps showing this window, so a setting can be tried without clicking
/// away first.
static LAST_WINDOW: Mutex<Option<(isize, String)>> = Mutex::new(None);

pub struct TitleModule {
    hooks: Vec<HWINEVENTHOOK>,
    show_icon: bool,
}

impl TitleModule {
    pub fn new() -> Self {
        TitleModule {
            hooks: Vec::new(),
            show_icon: true,
        }
    }

    fn listen(&mut self) {
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
        ];
        for (min, max) in ranges {
            let h = unsafe {
                SetWinEventHook(
                    min,
                    max,
                    HMODULE::default(),
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if !h.0.is_null() {
                self.hooks.push(h);
            }
        }
    }
}

impl Default for TitleModule {
    fn default() -> Self {
        Self::new()
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Only events about a window itself (OBJID_WINDOW == 0).
    if id_object == 0 && id_child == 0 && !hwnd.0.is_null() {
        TITLE_DIRTY.store(true, Ordering::SeqCst);
        crate::host::request_pump();
    }
}

impl Module for TitleModule {
    fn kind(&self) -> &'static str {
        "title"
    }

    fn configure(&mut self, cfg: &BarCfg) {
        // The settings window can turn the app icon on or off while a window
        // keeps the focus. Read it again, and draw the title with the new
        // choice.
        if self.show_icon != cfg.title.show_icon {
            self.show_icon = cfg.title.show_icon;
            TITLE_DIRTY.store(true, Ordering::SeqCst);
            crate::host::request_pump();
        }
    }

    fn start(&mut self, ui: &PanelWindow) {
        self.listen();
        ui.global::<TitleState>()
            .on_context(|| crate::menu::show_module("title"));
        TITLE_DIRTY.store(true, Ordering::SeqCst);
        update(ui);
    }

    fn poll(&mut self, ui: &PanelWindow) {
        if TITLE_DIRTY.swap(false, Ordering::SeqCst) {
            update(ui);
        }
    }
}

impl Drop for TitleModule {
    fn drop(&mut self) {
        for h in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

enum Focus {
    /// A window that is not ours, with its title.
    Other(HWND, String),
    /// One of our own windows has the focus.
    Own,
    /// There is no foreground window.
    None,
}

/// The focused window and its title.
fn focused_window() -> Focus {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return Focus::None;
        }
        let root = GetAncestor(fg, GA_ROOTOWNER);
        let hwnd = if root.0.is_null() { fg } else { root };
        if class_name(hwnd).starts_with("Officiumsera") {
            return Focus::Own;
        }
        Focus::Other(hwnd, window_title(hwnd))
    }
}

/// The last window that was not ours, if it still exists. Its title is read
/// again because it can change while our window has the focus.
fn last_window() -> Option<(HWND, String)> {
    let mut last = LAST_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let (hwnd, _) = last.as_mut()?;
    let hwnd = HWND(*hwnd as *mut std::ffi::c_void);
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            *last = None;
            return None;
        }
    }
    let title = window_title(hwnd);
    *last = Some((hwnd.0 as isize, title.clone()));
    Some((hwnd, title))
}

fn update(ui: &PanelWindow) {
    let bar = crate::current_bar();
    let show_icon = bar.title.show_icon;
    let focused = match focused_window() {
        Focus::Other(hwnd, title) => {
            *LAST_WINDOW.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((hwnd.0 as isize, title.clone()));
            Some((hwnd, title))
        }
        Focus::Own => last_window(),
        Focus::None => None,
    };
    let title = focused
        .as_ref()
        .map(|(_, title)| title.clone())
        .unwrap_or_default();
    let g = ui.global::<TitleState>();
    if g.get_title() != title {
        g.set_title(title.into());
    }
    if g.get_show_icon() != show_icon {
        g.set_show_icon(show_icon);
    }
    let icon = if show_icon {
        focused
            .filter(|(_, title)| !title.is_empty())
            .and_then(|(hwnd, _)| {
                let look = crate::current_config()
                    .icons
                    .look(&bar.panel.text_color, &bar.panel.background);
                crate::modules::icons::window_icon_now(hwnd, 32, look)
            })
    } else {
        None
    };
    match icon {
        Some(image) => {
            g.set_has_icon(true);
            g.set_icon(image);
        }
        None => {
            g.set_has_icon(false);
        }
    }
}
