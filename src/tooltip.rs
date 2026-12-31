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
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, SelectObject, SetBkMode, SetTextColor,
    ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, TTF_ABSOLUTE, TTF_TRACK,
    TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTM_UPDATETIPTEXTW,
    TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::Edge;

/// The pointer left a window (the windows crate keeps the constant only in
/// the Controls feature, with the value 0x02A3).
const WM_MOUSELEAVE: u32 = 0x02A3;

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
/// Timer that checks whether the pointer left a group preview. It runs in the
/// preview window, so its number only has to be unique there.
const TIMER_GROUP_POLL: usize = 1;
/// How often the group preview checks the pointer, milliseconds.
const GROUP_POLL_MS: u32 = 100;
/// How many checks in a row with the pointer away close a group preview.
const GROUP_GRACE: u8 = 3;
/// One cell of a group preview: the picture and its title below, logical px.
const CELL_W: i32 = 208;
const CELL_H: i32 = 148;
const CELL_GAP: i32 = 8;
const GROUP_PAD: i32 = 8;
const CELL_TITLE_H: i32 = 24;
/// Most cells in one row of a group preview.
const MAX_COLS: usize = 3;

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
    Preview {
        hwnd: isize,
        title: String,
    },
    /// A hover on a grouped task button: one thumbnail per window, in order.
    Group(Vec<(isize, String)>),
}

/// A live preview window with the DWM thumbnail of one window.
struct Preview {
    window: HWND,
    thumb: isize,
    /// The window the preview shows.
    hwnd: isize,
}

/// One cell of a group preview: a window, its title and the cell on screen.
struct GroupCell {
    hwnd: isize,
    title: String,
    /// The whole cell, physical pixels in the preview window.
    rect: RECT,
}

/// A popup with a thumbnail of every window of a grouped task button. A click
/// on a thumbnail brings that window to the front.
struct GroupPreview {
    window: HWND,
    cells: Vec<GroupCell>,
    /// DWM thumbnails registered in the preview window.
    thumbs: Vec<isize>,
    /// The task button on the bar the pointer came from, in screen pixels.
    anchor: Item,
    /// Checks in a row with the pointer away from the preview and its button.
    outside: Cell<u8>,
    /// The cell under the pointer, for the highlight.
    hover: Cell<Option<usize>>,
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
    /// The group preview that is up, if any.
    static GROUP: RefCell<Option<GroupPreview>> = const { RefCell::new(None) };
    /// The preview window class is registered already.
    static CLASS_READY: Cell<bool> = const { Cell::new(false) };
    /// The group preview window class is registered already.
    static GROUP_CLASS_READY: Cell<bool> = const { Cell::new(false) };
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
    // A tip or preview must never sit over a right-click menu.
    if crate::popup::menu_open() {
        return;
    }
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
        // Only the same control updates its tip in place, so a countdown does
        // not blink. Moving to another control closes this tip as before.
        let same_item = tip.anchor.x == item.x
            && tip.anchor.y == item.y
            && tip.anchor.width == item.width
            && tip.anchor.height == item.height;
        if tip.near == near && same_item {
            if !tip.text.is_empty() {
                // A tip is already up for this item: change its words in place,
                // so a countdown updates without a blink.
                if tip.text != text {
                    place(tip, text, item);
                    tip.text = text.to_string();
                }
                return;
            }
            if let Some(Ask::Text(p)) = &mut tip.pending {
                // Already waiting out its delay: keep waiting with the newest
                // words, then show them.
                *p = text.to_string();
                return;
            }
        }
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
    if crate::popup::menu_open() {
        return;
    }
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

/// The pointer rests on a grouped task button: show one thumbnail per window
/// of the group after the usual delay. A click on a thumbnail activates its
/// window.
pub fn show_group(list: &[(isize, String)], item: Item) {
    if crate::popup::menu_open() || list.is_empty() {
        return;
    }
    CLAIMED.with(|c| c.set(true));
    let same = |a: &[(isize, String)]| {
        a.len() == list.len() && a.iter().zip(list.iter()).all(|(x, y)| x.0 == y.0)
    };
    let up = GROUP.with(|g| g.borrow().as_ref().is_some_and(|p| same(&p.cells_list())));
    if up {
        return;
    }
    TIP.with(|cell| {
        let mut slot = cell.borrow_mut();
        let slot = ensure(&mut slot);
        let Some(tip) = slot.as_mut() else {
            return;
        };
        if matches!(&tip.pending, Some(Ask::Group(p)) if same(p)) {
            return; // already waiting its turn
        }
        hide_now(tip);
        tip.pending = Some(Ask::Group(list.to_vec()));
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
    hide_group();
}

/// The pointer left the bar. A group preview stays up so the pointer can move
/// into it; its own timer closes it when the pointer moves away.
pub fn pointer_left_bar() {
    let up = GROUP.with(|g| g.borrow().is_some());
    if !up {
        hide();
    }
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
            Ask::Group(list) => {
                if let Some(preview) = show_group_window(&list, item) {
                    GROUP.with(|g| *g.borrow_mut() = Some(preview));
                } else if let Some((_, title)) = list.first() {
                    if !title.is_empty() {
                        place(tip, title, item);
                        tip.text = title.clone();
                    }
                }
            }
        }
    });
}

impl GroupPreview {
    /// The windows of the preview, in cell order, with their titles.
    fn cells_list(&self) -> Vec<(isize, String)> {
        self.cells
            .iter()
            .map(|c| (c.hwnd, c.title.clone()))
            .collect()
    }
}

fn hide_now(tip: &mut Tip) {
    unsafe {
        let _ = KillTimer(crate::host::panel_hwnd(), TIMER_TIP);
    }
    tip.pending = None;
    hide_preview();
    hide_group();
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

/// Take the group preview away, if one is up.
fn hide_group() {
    GROUP.with(|cell| {
        if let Some(preview) = cell.borrow_mut().take() {
            unsafe {
                let _ = KillTimer(preview.window, TIMER_GROUP_POLL);
                for thumb in preview.thumbs {
                    let _ = DwmUnregisterThumbnail(thumb);
                }
                let _ = DestroyWindow(preview.window);
            }
        }
    });
}

/// Make a popup with a thumbnail of each window in `list`, above the bar at
/// `item`. Gives None when the window cannot be made.
fn show_group_window(list: &[(isize, String)], item: Item) -> Option<GroupPreview> {
    unsafe {
        let panel = crate::host::panel_hwnd();
        let dpi = GetDpiForWindow(panel).max(96);
        let scale = dpi as f32 / 96.0;
        let s = |v: i32| ((v as f32 * scale).round() as i32).max(1);
        let (pad, cw, ch, gap, title_h) = (
            s(GROUP_PAD),
            s(CELL_W),
            s(CELL_H),
            s(CELL_GAP),
            s(CELL_TITLE_H),
        );
        let n = list.len().max(1);
        let cols = n.min(MAX_COLS);
        let rows = n.div_ceil(cols);
        let w = pad * 2 + cols as i32 * cw + cols.saturating_sub(1) as i32 * gap;
        let h = pad * 2 + rows as i32 * ch + rows.saturating_sub(1) as i32 * gap;
        let hinstance = GetModuleHandleW(None).ok()?;
        register_group_class(hinstance.into());
        let (x, y) = position(crate::bar_edge(), crate::bar_rect(), item, w, h);
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("OfficiumseraGroupPreview"),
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
        let mut cells = Vec::new();
        let mut thumbs = Vec::new();
        for (i, (hwnd, title)) in list.iter().enumerate() {
            let col = (i % cols) as i32;
            let row = (i / cols) as i32;
            let left = pad + col * (cw + gap);
            let top = pad + row * (ch + gap);
            let rect = RECT {
                left,
                top,
                right: left + cw,
                bottom: top + ch,
            };
            cells.push(GroupCell {
                hwnd: *hwnd,
                title: title.clone(),
                rect,
            });
            let src = HWND(*hwnd as *mut c_void);
            let mut src_rc = RECT::default();
            if !IsWindow(src).as_bool() || GetClientRect(src, &mut src_rc).is_err() {
                continue;
            }
            let sw = src_rc.right - src_rc.left;
            let sh = src_rc.bottom - src_rc.top;
            if sw <= 0 || sh <= 0 {
                continue;
            }
            // The picture sits above the title line, centred in its box and
            // keeping the shape of the window.
            let area = RECT {
                left: rect.left + s(4),
                top: rect.top + s(4),
                right: rect.right - s(4),
                bottom: rect.bottom - title_h,
            };
            let aw = (area.right - area.left).max(1);
            let ah = (area.bottom - area.top).max(1);
            let fit = (aw as f32 / sw as f32).min(ah as f32 / sh as f32);
            let tw = ((sw as f32 * fit).round() as i32).clamp(1, aw);
            let th = ((sh as f32 * fit).round() as i32).clamp(1, ah);
            let tx = area.left + (aw - tw) / 2;
            let ty = area.top + (ah - th) / 2;
            let Ok(thumb) = DwmRegisterThumbnail(window, src) else {
                continue;
            };
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_OPACITY
                    | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: RECT {
                    left: tx,
                    top: ty,
                    right: tx + tw,
                    bottom: ty + th,
                },
                rcSource: RECT::default(),
                opacity: 255,
                fVisible: BOOL(1),
                fSourceClientAreaOnly: BOOL(0),
            };
            if DwmUpdateThumbnailProperties(thumb, &props).is_ok() {
                thumbs.push(thumb);
            } else {
                let _ = DwmUnregisterThumbnail(thumb);
            }
        }
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = SetTimer(window, TIMER_GROUP_POLL, GROUP_POLL_MS, None);
        Some(GroupPreview {
            window,
            cells,
            thumbs,
            anchor: item,
            outside: Cell::new(0),
            hover: Cell::new(None),
        })
    }
}

/// Register the group preview window class once.
fn register_group_class(hinstance: windows::Win32::Foundation::HINSTANCE) {
    GROUP_CLASS_READY.with(|ready| {
        if ready.get() {
            return;
        }
        let wc = unsafe {
            WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(group_proc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: CreateSolidBrush(COLORREF(0x0026_2320)),
                lpszClassName: w!("OfficiumseraGroupPreview"),
                ..Default::default()
            }
        };
        let atom = unsafe { RegisterClassExW(&wc) };
        if atom != 0 {
            ready.set(true);
        }
    });
}

unsafe extern "system" fn group_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_group(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER if wparam.0 == TIMER_GROUP_POLL => {
            if !group_keep() {
                hide_group();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_xy(lparam);
            group_hover(x, y);
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut track);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            group_hover(-1, -1);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_xy(lparam);
            let target = GROUP.with(|g| {
                g.borrow().as_ref().and_then(|p| {
                    p.cells
                        .iter()
                        .find(|c| {
                            x >= c.rect.left
                                && x < c.rect.right
                                && y >= c.rect.top
                                && y < c.rect.bottom
                        })
                        .map(|c| c.hwnd)
                })
            });
            if let Some(h) = target {
                hide_group();
                activate_thumb(h);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            let _ = SetCursor(LoadCursorW(None, IDC_HAND).unwrap_or_default());
            LRESULT(1)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn mouse_xy(lparam: LPARAM) -> (i32, i32) {
    (
        (lparam.0 & 0xFFFF) as i16 as i32,
        ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    )
}

/// True while the pointer is on the preview or on its task button.
fn group_keep() -> bool {
    GROUP.with(|g| {
        let g = g.borrow();
        let Some(p) = g.as_ref() else {
            return false;
        };
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = GetWindowRect(p.window, &mut rc);
        }
        let in_window = cursor.x >= rc.left
            && cursor.x < rc.right
            && cursor.y >= rc.top
            && cursor.y < rc.bottom;
        let a = p.anchor;
        let on_anchor = cursor.x >= a.x
            && cursor.x < a.x + a.width
            && cursor.y >= a.y
            && cursor.y < a.y + a.height;
        if in_window || on_anchor {
            p.outside.set(0);
            true
        } else {
            let n = p.outside.get().saturating_add(1);
            p.outside.set(n);
            n < GROUP_GRACE
        }
    })
}

/// Remember the cell under the pointer and redraw when it changed.
fn group_hover(x: i32, y: i32) {
    let (changed, hwnd) = GROUP.with(|g| {
        let g = g.borrow();
        let Some(p) = g.as_ref() else {
            return (false, None);
        };
        let hit = p.cells.iter().position(|c| {
            x >= c.rect.left && x < c.rect.right && y >= c.rect.top && y < c.rect.bottom
        });
        if p.hover.get() == hit {
            (false, None)
        } else {
            p.hover.set(hit);
            (true, Some(p.window))
        }
    });
    if changed {
        if let Some(hwnd) = hwnd {
            unsafe {
                let _ = InvalidateRect(hwnd, None, BOOL(0));
            }
        }
    }
}

/// Bring the window of a clicked thumbnail to the front.
fn activate_thumb(source: isize) {
    unsafe {
        let hwnd = HWND(source as *mut c_void);
        if !IsWindow(hwnd).as_bool() {
            return;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Draw the group preview: the background, the hovered cell, a frame and the
/// title below each picture. The DWM thumbnails draw themselves.
unsafe fn paint_group(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let (cells, hover, dpi) = GROUP.with(|g| {
        let g = g.borrow();
        match g.as_ref() {
            Some(p) => (
                p.cells
                    .iter()
                    .map(|c| (c.rect, c.title.clone()))
                    .collect::<Vec<_>>(),
                p.hover.get(),
                GetDpiForWindow(p.window).max(96) as i32,
            ),
            None => (Vec::new(), None, 96),
        }
    });
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let bg = CreateSolidBrush(COLORREF(0x0026_2320));
    FillRect(hdc, &rc, bg);
    let _ = DeleteObject(HGDIOBJ(bg.0));
    if let Some(i) = hover {
        if let Some((cell, _)) = cells.get(i) {
            let hot = CreateSolidBrush(COLORREF(0x0042_3d38));
            FillRect(hdc, cell, hot);
            let _ = DeleteObject(HGDIOBJ(hot.0));
        }
    }
    let font = CreateFontW(
        -(12 * dpi / 96),
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        DEFAULT_CHARSET.0.into(),
        OUT_DEFAULT_PRECIS.0.into(),
        CLIP_DEFAULT_PRECIS.0.into(),
        ANTIALIASED_QUALITY.0.into(),
        DEFAULT_PITCH.0.into(),
        w!("Segoe UI"),
    );
    let old_font = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00e6_e4e0));
    let pad = (8 * dpi / 96).max(1);
    let title_h = (CELL_TITLE_H as f32 * dpi as f32 / 96.0).round() as i32;
    for (cell, title) in &cells {
        let mut text: Vec<u16> = title.encode_utf16().collect();
        let mut tr = RECT {
            left: cell.left + pad,
            top: cell.bottom - title_h,
            right: cell.right - pad,
            bottom: cell.bottom,
        };
        DrawTextW(
            hdc,
            &mut text,
            &mut tr,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
    SelectObject(hdc, old_font);
    let _ = DeleteObject(HGDIOBJ(font.0));
    let _ = EndPaint(hwnd, &ps);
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
