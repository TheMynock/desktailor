//! Window title: the name of the focused window.
//!
//! The bar has no menu bar module: a real menu belongs to the program that owns
//! the window, and Windows gives no way to copy it. The focused window's title
//! is the part a bar can show.
//!
//! A WinEvent hook tells us when the focus or a title changes, so polling is
//! rare: `poll` only reads the title when the hook said it changed.

use std::sync::atomic::{AtomicBool, Ordering};

use slint::ComponentHandle;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::Module;
use crate::ui::{PanelWindow, TitleState};

static TITLE_DIRTY: AtomicBool = AtomicBool::new(true);

pub struct TitleModule {
    hooks: Vec<HWINEVENTHOOK>,
}

impl TitleModule {
    pub fn new() -> Self {
        TitleModule { hooks: Vec::new() }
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

/// The focused window's title, or nothing while our own bar has the focus.
fn focused_title() -> String {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return String::new();
        }
        let root = GetAncestor(fg, GA_ROOTOWNER);
        let hwnd = if root.0.is_null() { fg } else { root };
        let class = class_name(hwnd);
        if class == "OfficiumseraPanelWindow" || class == "OfficiumseraSettingsWindow" {
            return String::new();
        }
        window_title(hwnd)
    }
}

fn update(ui: &PanelWindow) {
    let title = focused_title();
    let g = ui.global::<TitleState>();
    if g.get_title() != title {
        g.set_title(title.into());
    }
}
