//! One native Windows tooltip, shared by every module of the bar.
//!
//! A module that knows what is under the pointer calls `show` with the text for
//! it and the item's rectangle on the screen. The tip waits a moment, then comes
//! up above the item, centred on it, like the tip of the real tray. `hide` takes
//! it away at once.

use std::cell::RefCell;

use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, TTF_ABSOLUTE, TTF_TRACK,
    TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTM_UPDATETIPTEXTW,
    TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::Edge;

/// Win32 timer that brings up a pending tip. Main's window handles it.
pub const TIMER_TIP: usize = 4;
/// How long the pointer must rest on an item before its tip comes up. The real
/// tray uses about the same.
const DELAY_MS: u32 = 450;
/// Space between the bar and the tip.
const GAP: i32 = 6;
/// Space kept from the edge of the screen.
const EDGE: i32 = 4;
/// Wide enough for a long tray sentence, narrow enough not to span a screen.
const MAX_WIDTH: i32 = 420;

/// The system tooltip control here is the older comctl32 (the bar has no
/// manifest for the newer one), and it only accepts the size of the tool struct
/// without its last field. With the full size it refuses every tool, and no tip
/// ever shows.
const TOOL_INFO_SIZE: u32 =
    (std::mem::size_of::<TTTOOLINFOW>() - std::mem::size_of::<*mut std::ffi::c_void>()) as u32;

/// Where an item sits on the screen, in pixels.
#[derive(Clone, Copy, Default)]
pub struct Item {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

struct Tip {
    window: HWND,
    owner: HWND,
    /// The text that is up, or empty when no tip is up.
    text: String,
    /// An item under the pointer, waiting out its delay.
    pending: Option<String>,
    anchor: Item,
}

thread_local! {
    static TIP: RefCell<Option<Tip>> = const { RefCell::new(None) };
    /// Did a module ask for a tip (or ask for none) during this pointer move?
    static CLAIMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Start handling one pointer move. A module that knows the area under the
/// pointer calls `show`.
pub fn begin_move() {
    CLAIMED.with(|c| c.set(false));
}

/// End of a pointer move: if no module claimed the pointer, no tip belongs here.
pub fn end_move() {
    if !CLAIMED.with(|c| c.get()) {
        hide();
    }
}

/// The pointer rests on an item: show `text` for it after the usual delay.
/// `item` is the item's rectangle on the screen.
pub fn show(text: &str, item: Item) {
    CLAIMED.with(|c| c.set(true));
    if text.is_empty() {
        hide();
        return;
    }
    TIP.with(|cell| {
        let mut slot = cell.borrow_mut();
        let slot = ensure(&mut slot);
        let Some(tip) = slot.as_mut() else {
            return;
        };
        if tip.text == text {
            return; // already up
        }
        if tip.pending.as_deref() == Some(text) {
            return; // already waiting its turn
        }
        hide_now(tip);
        tip.pending = Some(text.to_string());
        tip.anchor = item;
        unsafe {
            SetTimer(crate::host::panel_hwnd(), TIMER_TIP, DELAY_MS, None);
        }
    });
}

/// Take the tip away now, and forget any item that waits for its delay.
pub fn hide() {
    CLAIMED.with(|c| c.set(true));
    TIP.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(tip) = slot.as_mut() {
            hide_now(tip);
        }
    });
}

/// The delay is over: show the tip for the item the pointer rests on.
pub fn tick() {
    unsafe {
        let _ = KillTimer(crate::host::panel_hwnd(), TIMER_TIP);
    }
    reveal();
}

fn reveal() {
    TIP.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(tip) = slot.as_mut() else {
            return;
        };
        let Some(text) = tip.pending.take() else {
            return;
        };
        place(tip, &text, tip.anchor);
        tip.text = text;
    });
}

fn hide_now(tip: &mut Tip) {
    unsafe {
        let _ = KillTimer(crate::host::panel_hwnd(), TIMER_TIP);
    }
    tip.pending = None;
    if tip.text.is_empty() {
        return;
    }
    tip.text.clear();
    unsafe {
        let mut info = tool_info(tip.owner, PWSTR::null());
        SendMessageW(
            tip.window,
            TTM_TRACKACTIVATE,
            WPARAM(0),
            LPARAM(&mut info as *mut TTTOOLINFOW as isize),
        );
    }
}

/// Set the text, show the tip, and put it above the item, centred on it, inside
/// the screen of the bar.
fn place(tip: &mut Tip, text: &str, item: Item) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let mut info = tool_info(tip.owner, PWSTR(wide.as_mut_ptr()));
    let edge = crate::bar_edge();
    let bar = crate::bar_rect();
    unsafe {
        SendMessageW(
            tip.window,
            TTM_UPDATETIPTEXTW,
            WPARAM(0),
            LPARAM(&mut info as *mut TTTOOLINFOW as isize),
        );
        // The tip sizes itself when it first shows, so show it near its place,
        // then move it to the exact place with its real size.
        let (rx, ry) = position(edge, bar, item, MAX_WIDTH, 30);
        SendMessageW(
            tip.window,
            TTM_TRACKPOSITION,
            WPARAM(0),
            LPARAM(pack(rx, ry)),
        );
        SendMessageW(
            tip.window,
            TTM_TRACKACTIVATE,
            WPARAM(1),
            LPARAM(&mut info as *mut TTTOOLINFOW as isize),
        );
        let mut rect = RECT::default();
        let _ = GetWindowRect(tip.window, &mut rect);
        let (tx, ty) = position(
            edge,
            bar,
            item,
            (rect.right - rect.left).max(0),
            (rect.bottom - rect.top).max(0),
        );
        SendMessageW(
            tip.window,
            TTM_TRACKPOSITION,
            WPARAM(0),
            LPARAM(pack(tx, ty)),
        );
    }
}

/// Top left corner of a tip of `w` by `h` for `item`: centred on the item and
/// just outside the bar, but always inside the bar's monitor.
fn position(edge: Edge, bar: Option<RECT>, item: Item, w: i32, h: i32) -> (i32, i32) {
    let mon = crate::monitor_rect();
    let cx = item.x + item.width / 2;
    let (mut x, mut y) = match edge {
        Edge::Bottom => (cx - w / 2, bar.map_or(item.y, |b| b.top) - h - GAP),
        Edge::Top => (
            cx - w / 2,
            bar.map_or(item.y + item.height, |b| b.bottom) + GAP,
        ),
        Edge::Left => (
            bar.map_or(item.x + item.width, |b| b.right) + GAP,
            item.y + item.height / 2 - h / 2,
        ),
        Edge::Right => (
            bar.map_or(item.x, |b| b.left) - w - GAP,
            item.y + item.height / 2 - h / 2,
        ),
    };
    x = x.clamp(mon.left + EDGE, (mon.right - w - EDGE).max(mon.left + EDGE));
    y = y.clamp(mon.top + EDGE, (mon.bottom - h - EDGE).max(mon.top + EDGE));
    (x, y)
}

fn pack(x: i32, y: i32) -> isize {
    ((x as u16 as isize) & 0xFFFF) | (((y as u16 as isize) & 0xFFFF) << 16)
}

fn tool_info(owner: HWND, text: PWSTR) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: TOOL_INFO_SIZE,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd: owner,
        uId: 0,
        lpszText: text,
        ..Default::default()
    }
}

/// Make the tip window (or take the one already made). The window is never
/// shown until a tip activates it.
fn ensure<'a>(tip: &'a mut Option<Tip>) -> &'a mut Option<Tip> {
    if tip.is_some() {
        return tip;
    }
    let controls = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES,
    };
    let _ = unsafe { InitCommonControlsEx(&controls) };
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        return tip;
    };
    let panel = crate::host::panel_hwnd();
    let owner = unsafe { GetAncestor(panel, GA_ROOT) };
    let Ok(window) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("tooltips_class32"),
            w!(""),
            WS_POPUP | WINDOW_STYLE(TTS_NOPREFIX | TTS_ALWAYSTIP),
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        )
    }) else {
        return tip;
    };
    let mut tool = tool_info(owner, PWSTR::null());
    let added = unsafe {
        SendMessageW(
            window,
            TTM_ADDTOOLW,
            WPARAM(0),
            LPARAM(&mut tool as *mut TTTOOLINFOW as isize),
        )
    };
    if added.0 == 0 {
        eprintln!("tooltip: the system refused the tool");
        unsafe {
            let _ = DestroyWindow(window);
        }
        return tip;
    }
    unsafe {
        SendMessageW(
            window,
            TTM_SETMAXTIPWIDTH,
            WPARAM(0),
            LPARAM(MAX_WIDTH as isize),
        );
    }
    *tip = Some(Tip {
        window,
        owner,
        text: String::new(),
        pending: None,
        anchor: Item::default(),
    });
    tip
}
