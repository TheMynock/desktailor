//! One native Windows tooltip, shared by every module of the bar. It also
//! shows a live preview of a window: a small topmost window with a DWM
//! thumbnail of the task's window inside it.
//!
//! A module that knows what is under the pointer calls `show` with the text for
//! it and the item's rectangle on the screen. The tip waits a moment, then comes
//! up above the item, centred on it, like the tip of the real tray. `hide` takes
//! it away at once.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, TTF_ABSOLUTE, TTF_TRACK,
    TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTM_UPDATETIPTEXTW,
    TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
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
/// Largest size of a live preview, logical pixels. A window with another shape
/// keeps its own shape inside this box.
const PREVIEW_W: i32 = 300;
const PREVIEW_H: i32 = 220;
/// Space around the window picture, logical pixels.
const PREVIEW_PAD: i32 = 6;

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

/// What waits out the delay under the pointer.
enum Ask {
    Text(String),
    Preview { hwnd: isize, title: String },
}

/// A live preview window with the DWM thumbnail of one window.
struct Preview {
    window: HWND,
    thumb: isize,
    /// The window the preview shows.
    hwnd: isize,
}

struct Tip {
    window: HWND,
    owner: HWND,
    /// The text that is up, or empty when no tip is up.
    text: String,
    /// An item under the pointer, waiting out its delay.
    pending: Option<Ask>,
    anchor: Item,
    /// True: put the tip above the item itself, not outside the bar.
    near: bool,
}

thread_local! {
    static TIP: RefCell<Option<Tip>> = const { RefCell::new(None) };
    /// The live preview that is up, if any.
    static PREVIEW: RefCell<Option<Preview>> = const { RefCell::new(None) };
    /// The preview window class is registered already.
    static CLASS_READY: Cell<bool> = const { Cell::new(false) };
    /// Did a module ask for a tip (or ask for none) during this pointer move?
    static CLAIMED: Cell<bool> = const { Cell::new(false) };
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
    show_with(text, item, false);
}

/// Like `show`, but the tip sits just above the item itself. For windows that
/// are not the bar.
pub fn show_near(text: &str, item: Item) {
    show_with(text, item, true);
}

fn show_with(text: &str, item: Item, near: bool) {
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
        if tip.text == text && tip.near == near {
            return; // already up
        }
        if matches!(&tip.pending, Some(Ask::Text(p)) if p == text) && tip.near == near {
            return; // already waiting its turn
        }
        hide_now(tip);
        tip.pending = Some(Ask::Text(text.to_string()));
        tip.anchor = item;
        tip.near = near;
        unsafe {
            SetTimer(crate::host::panel_hwnd(), TIMER_TIP, DELAY_MS, None);
        }
    });
}

/// The pointer rests on a running window: show a live preview of `hwnd` after
/// the usual delay. `title` is the tooltip text to fall back to when the
/// preview cannot be made.
pub fn show_preview(hwnd: isize, title: &str, item: Item) {
    CLAIMED.with(|c| c.set(true));
    TIP.with(|cell| {
        let mut slot = cell.borrow_mut();
        let slot = ensure(&mut slot);
        let Some(tip) = slot.as_mut() else {
            return;
        };
        let up = PREVIEW.with(|p| p.borrow().as_ref().is_some_and(|pv| pv.hwnd == hwnd));
        if up {
            return; // already up
        }
        if matches!(&tip.pending, Some(Ask::Preview { hwnd: h, .. }) if *h == hwnd) {
            return; // already waiting its turn
        }
        hide_now(tip);
        tip.pending = Some(Ask::Preview {
            hwnd,
            title: title.to_string(),
        });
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
        } else {
            hide_preview();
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
        let Some(ask) = tip.pending.take() else {
            return;
        };
        let item = tip.anchor;
        match ask {
            Ask::Text(text) => {
                place(tip, &text, item);
                tip.text = text;
            }
            Ask::Preview { hwnd, title } => {
                if let Some(preview) = show_live(hwnd, item) {
                    PREVIEW.with(|p| *p.borrow_mut() = Some(preview));
                } else if !title.is_empty() {
                    // The window is gone or its picture is not possible: show
                    // the tooltip instead, so the hover is never empty.
                    place(tip, &title, item);
                    tip.text = title;
                }
            }
        }
    });
}

fn hide_now(tip: &mut Tip) {
    unsafe {
        let _ = KillTimer(crate::host::panel_hwnd(), TIMER_TIP);
    }
    tip.pending = None;
    hide_preview();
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

/// Take the live preview away, if one is up.
fn hide_preview() {
    PREVIEW.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(preview) = slot.take() {
            unsafe {
                let _ = DwmUnregisterThumbnail(preview.thumb);
                let _ = DestroyWindow(preview.window);
            }
        }
    });
}

/// Make a topmost window above the bar and put a DWM thumbnail of `source` in
/// it. Gives None when the window is gone or Windows refuses the thumbnail.
fn show_live(source: isize, item: Item) -> Option<Preview> {
    unsafe {
        let src = HWND(source as *mut c_void);
        if !IsWindow(src).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        if GetClientRect(src, &mut rc).is_err() {
            return None;
        }
        let sw = rc.right - rc.left;
        let sh = rc.bottom - rc.top;
        if sw <= 0 || sh <= 0 {
            return None;
        }

        // Keep the window's shape inside the largest preview box.
        let panel = crate::host::panel_hwnd();
        let scale = GetDpiForWindow(panel).max(96) as f32 / 96.0;
        let max_w = (PREVIEW_W as f32 * scale).round() as i32;
        let max_h = (PREVIEW_H as f32 * scale).round() as i32;
        let fit = (max_w as f32 / sw as f32).min(max_h as f32 / sh as f32);
        let cw = ((sw as f32 * fit).round() as i32).clamp(1, max_w);
        let ch = ((sh as f32 * fit).round() as i32).clamp(1, max_h);
        let pad = (PREVIEW_PAD as f32 * scale).round().max(1.0) as i32;
        let w = cw + pad * 2;
        let h = ch + pad * 2;

        let hinstance = GetModuleHandleW(None).ok()?;
        register_preview_class(hinstance.into());
        let (x, y) = position(crate::bar_edge(), crate::bar_rect(), item, w, h);
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("OfficiumseraPreview"),
            w!(""),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            hinstance,
            None,
        )
        .ok()?;
        let thumb = match DwmRegisterThumbnail(window, src) {
            Ok(t) => t,
            Err(_) => {
                let _ = DestroyWindow(window);
                return None;
            }
        };
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT {
                left: pad,
                top: pad,
                right: pad + cw,
                bottom: pad + ch,
            },
            rcSource: RECT::default(),
            opacity: 255,
            fVisible: BOOL(1),
            fSourceClientAreaOnly: BOOL(0),
        };
        if DwmUpdateThumbnailProperties(thumb, &props).is_err() {
            let _ = DwmUnregisterThumbnail(thumb);
            let _ = DestroyWindow(window);
            return None;
        }
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        Some(Preview {
            window,
            thumb,
            hwnd: source,
        })
    }
}

/// Register the preview window class once. It is a plain popup with a dark
/// background; the DWM thumbnail draws the window itself.
fn register_preview_class(hinstance: windows::Win32::Foundation::HINSTANCE) {
    CLASS_READY.with(|ready| {
        if ready.get() {
            return;
        }
        let wc = unsafe {
            WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(preview_proc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: CreateSolidBrush(COLORREF(0x0020_2020)),
                lpszClassName: w!("OfficiumseraPreview"),
                ..Default::default()
            }
        };
        let atom = unsafe { RegisterClassExW(&wc) };
        if atom != 0 {
            ready.set(true);
        }
    });
}

unsafe extern "system" fn preview_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Set the text, show the tip, and put it above the item, centred on it, inside
/// the screen of the bar.
fn place(tip: &mut Tip, text: &str, item: Item) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let mut info = tool_info(tip.owner, PWSTR(wide.as_mut_ptr()));
    let near = tip.near;
    unsafe {
        SendMessageW(
            tip.window,
            TTM_UPDATETIPTEXTW,
            WPARAM(0),
            LPARAM(&mut info as *mut TTTOOLINFOW as isize),
        );
        // The tip sizes itself when it first shows, so show it near its place,
        // then move it to the exact place with its real size.
        let (rx, ry) = if near {
            position_near(item, MAX_WIDTH, 30)
        } else {
            position(crate::bar_edge(), crate::bar_rect(), item, MAX_WIDTH, 30)
        };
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
        let w = (rect.right - rect.left).max(0);
        let h = (rect.bottom - rect.top).max(0);
        let (tx, ty) = if near {
            position_near(item, w, h)
        } else {
            position(crate::bar_edge(), crate::bar_rect(), item, w, h)
        };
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

/// Top left corner of a tip just above the item (or below it when there is no
/// room above), centred on the item and kept inside the monitor.
fn position_near(item: Item, w: i32, h: i32) -> (i32, i32) {
    // The item can be on another screen than the bar, for example a settings
    // window. Keep the tip on the screen that holds the item.
    let point = POINT {
        x: item.x + item.width / 2,
        y: item.y + item.height / 2,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mon = unsafe {
        let screen = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(screen, &mut info).as_bool() {
            info.rcMonitor
        } else {
            crate::monitor_rect()
        }
    };
    let cx = item.x + item.width / 2;
    let mut y = item.y - h - GAP;
    if y < mon.top + EDGE {
        y = item.y + item.height + GAP;
    }
    let x = (cx - w / 2).clamp(mon.left + EDGE, (mon.right - w - EDGE).max(mon.left + EDGE));
    let y = y.clamp(mon.top + EDGE, (mon.bottom - h - EDGE).max(mon.top + EDGE));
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
fn ensure(tip: &mut Option<Tip>) -> &mut Option<Tip> {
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
        crate::warn!("tooltip: the system refused the tool");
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
        near: false,
    });
    tip
}
