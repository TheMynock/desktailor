//! Code that runs INSIDE the target process.
//!
//! The host installs a per-thread WH_CALLWNDPROC hook pointing at `hook_proc`.
//! When the host sends the "attach" message to a window, we subclass it and
//! take over its non-client area (frame, caption, buttons).
//!
//! Safety rules this file follows:
//!  * every entry point is wrapped in catch_unwind; a panic only disables skinning
//!    for that window, it never unwinds into the app;
//!  * the DLL pins itself in the process once it has subclassed anything, so
//!    our window procedure's code can never be unmapped underneath a window;
//!  * per-window state is leaked (a few bytes), never freed, so re-entrant
//!    messages can't touch freed memory;
//!  * if the host dies, a 1 s timer notices and each window un-skins itself.

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::{size_of, transmute};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMNCRENDERINGPOLICY, DWMNCRP_DISABLED,
    DWMNCRP_USEWINDOWSTYLE, DWMWA_NCRENDERING_ENABLED, DWMWA_NCRENDERING_POLICY,
    DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CombineRgn, CreateFontIndirectW, CreatePolygonRgn, CreateRectRgn,
    CreateRoundRectRgn, DeleteObject, DrawTextW, ExcludeClipRect, FillRect, GdiFlush,
    GetMonitorInfoW, GetSysColor,
    GetSysColorBrush, GetWindowDC, MonitorFromRect, RedrawWindow, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, SetViewportOrgEx, SetWindowRgn, COLOR_MENU, COLOR_MENUTEXT, DT_CENTER,
    DT_HIDEPREFIX, DT_SINGLELINE, DT_VCENTER, HGDIOBJ, HRGN, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE, RGN_DIFF, RGN_OR, SRCCOPY, TRANSPARENT, WINDING,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GetModuleHandleW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_PIN,
};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, TTF_ABSOLUTE, TTF_TRACK,
    TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTM_UPDATETIPTEXTW,
    TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_HOVER, TME_LEAVE, TME_NONCLIENT,
    TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{px, Canvas, Dib};
use crate::logfile::log;
use crate::proto;
use crate::shared;
use crate::skin::{hit_test, is_button_hit, FrameInfo, Hit, Skin};
use crate::skins;

const TIMER_ID: usize = 0x5B11;
/// Posted to a rolled window when its program sized itself, so the rolled
/// height is set again after the program has finished its own size change.
const WM_APPLY_ROLL: u32 = 0x8000 + 0x51;

// WM_NCHITTEST results (as isize for LRESULT)
const H_CAPTION: isize = 2;
const H_MENU: isize = 5;
const H_MINBUTTON: isize = 8;
const H_MAXBUTTON: isize = 9;
const H_BORDER: isize = 18;
const H_CLOSE: isize = 20;

// Undocumented messages DefWindowProc uses to paint themed captions/frames.
const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
const WM_NCUAHDRAWFRAME: u32 = 0x00AF;

// Some Win32 calls return BOOL, others Result<()> depending on bindings version.
trait Good {
    fn good(self) -> bool;
}
impl Good for BOOL {
    fn good(self) -> bool {
        self.as_bool()
    }
}
impl Good for windows::core::Result<()> {
    fn good(self) -> bool {
        self.is_ok()
    }
}

const WM_NCMOUSEHOVER_: u32 = 0x02A0;
const WM_NCMOUSELEAVE_: u32 = 0x02A2;
/// System hover time for TrackMouseEvent.
const HOVER_DEFAULT: u32 = 0xFFFF_FFFF;

fn prop() -> PCWSTR {
    w!("SkinBlinds.State")
}

struct WinState {
    orig: isize,
    dead: Cell<bool>,
    active: Cell<bool>,
    menu_h: Cell<i32>,
    pressed: Cell<Option<Hit>>,
    over: Cell<bool>,
    /// The caption button under the pointer, if any.
    hot: Cell<Option<Hit>>,
    /// Fingerprint of the window shape last given to Windows, so a repaint or
    /// a timer tick does not set the same region again.
    shape: Cell<Option<u64>>,
    /// The program's own DWM system backdrop, saved while we turn it off for
    /// a shaped window (see `sync_backdrop`).
    backdrop: Cell<Option<u32>>,
    /// The window rectangle before Roll up, while the window is rolled up.
    rolled: Cell<Option<Rolled>>,
    /// True while our own SetWindowPos is resizing a rolled window.
    rolling: Cell<bool>,
    /// True while the Pin button keeps this window above other windows.
    pinned: Cell<bool>,
    /// True while the Always below button keeps this window at the bottom.
    below: Cell<bool>,
    /// The window's caption button tooltip, as a raw HWND, or 0.
    tip: Cell<isize>,
}

#[derive(Clone, Copy)]
struct Rolled {
    restore: RECT,
    height: i32,
    /// The skin index while rolled, so a skin change can unroll the window
    /// even if the frame metrics resized it first.
    skin: usize,
    /// How many times we set the rolled height again after the program grew
    /// itself.
    retries: u8,
    /// True when the program keeps a larger minimum height. Stop fighting it
    /// and try to put the window back.
    stubborn: bool,
}

unsafe fn state(hwnd: HWND) -> Option<&'static WinState> {
    let h = GetPropW(hwnd, prop());
    if h.is_invalid() {
        None
    } else {
        Some(&*(h.0 as *const WinState))
    }
}

fn current_skin() -> (&'static dyn Skin, bool) {
    let (idx, native) = shared::read();
    let all = skins::list();
    (&*all[idx % all.len()], native)
}

unsafe fn call_orig(st: &WinState, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let p: WNDPROC = transmute::<isize, WNDPROC>(st.orig);
    CallWindowProcW(p, hwnd, msg, wp, lp)
}

// GetWindowLongPtrW / SetWindowLongPtrW exist only on 64-bit Windows; on
// 32-bit Windows the plain long versions hold the same value.
#[cfg(target_pointer_width = "64")]
unsafe fn get_long(hwnd: HWND, idx: WINDOW_LONG_PTR_INDEX) -> isize {
    GetWindowLongPtrW(hwnd, idx)
}
#[cfg(target_pointer_width = "32")]
unsafe fn get_long(hwnd: HWND, idx: WINDOW_LONG_PTR_INDEX) -> isize {
    windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(hwnd, idx) as isize
}
#[cfg(target_pointer_width = "64")]
unsafe fn set_long(hwnd: HWND, idx: WINDOW_LONG_PTR_INDEX, v: isize) {
    SetWindowLongPtrW(hwnd, idx, v);
}
#[cfg(target_pointer_width = "32")]
unsafe fn set_long(hwnd: HWND, idx: WINDOW_LONG_PTR_INDEX, v: isize) {
    windows::Win32::UI::WindowsAndMessaging::SetWindowLongW(hwnd, idx, v as i32);
}

// ---------------------------------------------------------------- hook entry

#[no_mangle]
pub unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    static FIRST: AtomicBool = AtomicBool::new(false);
    if !FIRST.swap(true, Ordering::SeqCst) {
        log("hook DLL is running inside this process");
    }
    if code == 0 {
        // HC_ACTION
        let cwp = &*(lparam.0 as *const CWPSTRUCT);
        let (hwnd, msg) = (cwp.hwnd, cwp.message);
        let _ = catch_unwind(AssertUnwindSafe(|| on_message(hwnd, msg)));
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe fn on_message(hwnd: HWND, msg: u32) {
    let m = proto::msgs();
    if msg == m.attach {
        attach(hwnd);
    } else if msg == m.detach {
        if let Some(st) = state(hwnd) {
            detach_inner(hwnd, st);
        }
    } else if msg == m.refresh {
        if let Some(st) = state(hwnd) {
            if !st.dead.get() {
                reframe(hwnd);
            }
        }
    }
}

unsafe fn eligible(hwnd: HWND) -> bool {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    style & WS_CAPTION.0 == WS_CAPTION.0
        && style & WS_CHILD.0 == 0
        && ex & WS_EX_TOOLWINDOW.0 == 0
        && IsWindowUnicode(hwnd).as_bool()
        && GetAncestor(hwnd, GA_ROOT) == hwnd
}

unsafe fn pin_module() {
    static PINNED: AtomicBool = AtomicBool::new(false);
    if !PINNED.swap(true, Ordering::SeqCst) {
        let mut hm = HMODULE::default();
        let _ = GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            PCWSTR(hook_proc as *const () as *const u16),
            &mut hm,
        );
    }
}

unsafe fn set_nc_policy(hwnd: HWND, disabled: bool) {
    let v: DWMNCRENDERINGPOLICY = if disabled {
        DWMNCRP_DISABLED
    } else {
        DWMNCRP_USEWINDOWSTYLE
    };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_NCRENDERING_POLICY,
        &v as *const _ as *const c_void,
        size_of::<DWMNCRENDERINGPOLICY>() as u32,
    );
}

// Windows 11 rounds the corners of every window by default, which clips the
// painted title bar. DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_DONOTROUND = 1.
unsafe fn set_round_corners(hwnd: HWND, disable: bool) {
    let pref: u32 = if disable { 1 } else { 0 };
    let r = DwmSetWindowAttribute(
        hwnd,
        DWMWINDOWATTRIBUTE(33),
        &pref as *const _ as *const c_void,
        size_of::<u32>() as u32,
    );
    if let Err(e) = r {
        static ONCE: AtomicBool = AtomicBool::new(false);
        if !ONCE.swap(true, Ordering::Relaxed) {
            log(&format!("corner preference failed for {:?}: {e}", hwnd.0));
        }
    }
}

// A window with a region is never rounded by Windows 11, on every build. This
// backs up the corner preference above, which some windows ignore after they
// change their own frame.
unsafe fn square_region(hwnd: HWND, enable: bool) {
    if enable {
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_err() {
            return;
        }
        let w = (wr.right - wr.left).max(1);
        let h = (wr.bottom - wr.top).max(1);
        let rgn = CreateRectRgn(0, 0, w, h);
        if rgn.0.is_null() {
            return;
        }
        if SetWindowRgn(hwnd, rgn, BOOL(1)) == 0 {
            let _ = DeleteObject(HGDIOBJ(rgn.0));
        }
    } else {
        let _ = SetWindowRgn(hwnd, HRGN::default(), BOOL(1));
    }
}

// DWMWA_SYSTEMBACKDROP_TYPE (Windows 11 22H2+) and DWMSBT_NONE.
const DWMWA_BACKDROP: i32 = 38;
const DWMSBT_NONE: u32 = 1;

/// A DWM system backdrop (Mica or Acrylic, as Waterfox uses) is drawn over
/// the whole window rectangle and ignores the window region, so a cut corner
/// would show the backdrop colour. Turn it off while the window is shaped,
/// and put the program's own value back when it is not.
unsafe fn sync_backdrop(hwnd: HWND, st: &WinState, shaped: bool) {
    if shaped {
        if st.backdrop.get().is_none() {
            let mut current = 0u32;
            let r = DwmGetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(DWMWA_BACKDROP),
                &mut current as *mut u32 as *mut c_void,
                size_of::<u32>() as u32,
            );
            st.backdrop.set(Some(if r.is_ok() { current } else { 0 }));
        }
        let mut current = 0u32;
        let known = DwmGetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_BACKDROP),
            &mut current as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        )
        .is_ok();
        if !known || current != DWMSBT_NONE {
            let none = DWMSBT_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(DWMWA_BACKDROP),
                &none as *const u32 as *const c_void,
                size_of::<u32>() as u32,
            );
        }
    } else if let Some(original) = st.backdrop.take() {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_BACKDROP),
            &original as *const u32 as *const c_void,
            size_of::<u32>() as u32,
        );
    }
}

/// One rectangle with four corner radii in pixels: top left, top right,
/// bottom left and bottom right. GDI has only a single-radius rounded
/// rectangle, so other curves use a polygon that follows each corner's arc.
unsafe fn rounded_region(r: &RECT, radii: [i32; 4]) -> HRGN {
    let w = (r.right - r.left).max(1);
    let h = (r.bottom - r.top).max(1);
    let cap = (w / 2).min(h / 2);
    let rad = radii.map(|v| v.clamp(0, cap));
    if rad[0] == rad[1] && rad[1] == rad[2] && rad[2] == rad[3] {
        let r0 = rad[0];
        if r0 > 0 {
            let corner = (2 * r0 + 1).min(w).min(h);
            return CreateRoundRectRgn(
                r.left,
                r.top,
                r.right + 1,
                r.bottom + 1,
                corner,
                corner,
            );
        }
        return CreateRectRgn(r.left, r.top, r.right, r.bottom);
    }
    let mut pts: Vec<POINT> = Vec::new();
    let mut arc = |cx: f32, cy: f32, radius: i32, a0: f32, a1: f32| {
        if radius <= 0 {
            pts.push(POINT {
                x: cx.round() as i32,
                y: cy.round() as i32,
            });
            return;
        }
        let steps = ((radius as f32) / 2.0).sqrt().ceil() as i32;
        let steps = steps.clamp(4, 16);
        for i in 0..=steps {
            let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
            pts.push(POINT {
                x: (cx + radius as f32 * a.cos()).round() as i32,
                y: (cy + radius as f32 * a.sin()).round() as i32,
            });
        }
    };
    use std::f32::consts::PI;
    let (l, t, rr, b) = (r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
    arc(l + rad[0] as f32, t + rad[0] as f32, rad[0], PI, 1.5 * PI);
    arc(rr - rad[1] as f32, t + rad[1] as f32, rad[1], 1.5 * PI, 2.0 * PI);
    arc(rr - rad[3] as f32, b - rad[3] as f32, rad[3], 0.0, 0.5 * PI);
    arc(l + rad[2] as f32, b - rad[2] as f32, rad[2], 0.5 * PI, PI);
    CreatePolygonRgn(&pts, WINDING)
}

/// Give the window the shape its skin asks for, or the full rectangle when
/// the skin has none. A shaped window (the BeOS tab) clips away the rest of
/// the top strip: the desktop shows there and clicks pass through it.
unsafe fn sync_shape(hwnd: HWND, st: &WinState) {
    if IsIconic(hwnd).as_bool() {
        return;
    }
    let (skin, native) = current_skin();
    // The skin's shape, or the whole window when the skin has none. The
    // whole window must be worked out again on every size change: a region
    // keeps its old shape when the window grows (a maximized window would
    // show only its old top-left part).
    let info = frame_info(hwnd, st, skin, native);
    let radii = info
        .as_ref()
        .map(|(f, _, _)| skin.corner_radii(f))
        .unwrap_or([0; 4]);
    let shape = info.and_then(|(f, _, _)| skin.shape(&f).map(|rects| (f.w, f.h, rects)));
    let (w, h, rects, cut) = match shape {
        Some((w, h, rects)) if w > 0 && h > 0 && !rects.is_empty() => (w, h, rects, true),
        _ => {
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_err() {
                return;
            }
            let w = (wr.right - wr.left).max(1);
            let h = (wr.bottom - wr.top).max(1);
            (
                w,
                h,
                vec![RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                }],
                false,
            )
        }
    };
    sync_backdrop(hwnd, st, cut);
    // A small FNV-1a fingerprint of the size and the rectangles.
    let mut sig: u64 = 0xcbf29ce484222325;
    let mut mix = |v: i32| {
        sig ^= v as u32 as u64;
        sig = sig.wrapping_mul(0x100000001b3);
    };
    mix(w);
    mix(h);
    let valid: Vec<RECT> = rects
        .into_iter()
        .filter(|r| r.right > r.left && r.bottom > r.top)
        .collect();
    if valid.is_empty() {
        return;
    }
    mix(valid.len() as i32);
    for r in radii {
        mix(r);
    }
    for r in &valid {
        mix(r.left);
        mix(r.top);
        mix(r.right);
        mix(r.bottom);
    }
    if st.shape.get() == Some(sig) {
        return;
    }
    let piece_of = |r: &RECT| -> HRGN { rounded_region(r, radii) };
    let rgn = piece_of(&valid[0]);
    if rgn.0.is_null() {
        return;
    }
    for r in &valid[1..] {
        let piece = piece_of(r);
        if piece.0.is_null() {
            continue;
        }
        let _ = CombineRgn(rgn, rgn, piece, RGN_OR);
        let _ = DeleteObject(HGDIOBJ(piece.0));
    }
    st.shape.set(Some(sig));
    if SetWindowRgn(hwnd, rgn, BOOL(1)) == 0 {
        let _ = DeleteObject(HGDIOBJ(rgn.0));
        st.shape.set(None);
    }
}

unsafe fn nc_rendering_disabled(hwnd: HWND) -> bool {
    let mut enabled = BOOL(0);
    let r = DwmGetWindowAttribute(
        hwnd,
        DWMWA_NCRENDERING_ENABLED,
        &mut enabled as *mut _ as *mut c_void,
        size_of::<BOOL>() as u32,
    );
    r.is_ok() && !enabled.as_bool()
}

// Put our window procedure back if the program replaced it after start-up.
// Returns true when it had to be put back.
unsafe fn ensure_subclass(hwnd: HWND, _st: &WinState) -> bool {
    let ours = skin_proc as *const () as usize as isize;
    if get_long(hwnd, GWLP_WNDPROC) == ours {
        return false;
    }
    set_long(hwnd, GWLP_WNDPROC, ours);
    true
}

/// True when the current title bar has this layout part. Only the custom look
/// (the Custom skin and the built-in looks built from it) can show Pin and
/// Roll up.
fn skin_has_part(part: u32) -> bool {
    current_skin().0.has_part(part)
}

/// Take away a topmost state that the Pin button added. A window the program
/// pinned itself is left alone.
unsafe fn unpin(hwnd: HWND, st: &WinState) {
    if !st.pinned.replace(false) {
        return;
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if ex & WS_EX_TOPMOST.0 != 0 {
        let _ = SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

unsafe fn reframe(hwnd: HWND) {
    // A skin change can add or remove a window shape (the BeOS tab). Also put
    // back a rolled or pinned window when the new title bar has no button to
    // undo it.
    if let Some(st) = state(hwnd) {
        if !st.dead.get() {
            if let Some(r) = st.rolled.get() {
                if r.stubborn || !skin_has_part(shared::PART_ROLLUP) {
                    unroll(hwnd, st);
                } else {
                    fit_roll(hwnd, st);
                }
            }
            if st.pinned.get() && !skin_has_part(shared::PART_PIN) {
                unpin(hwnd, st);
            }
            sync_shape(hwnd, st);
        }
    }
    let _ = SetWindowPos(
        hwnd,
        None,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
    );
    let _ = RedrawWindow(
        hwnd,
        None,
        None,
        RDW_FRAME | RDW_INVALIDATE | RDW_ALLCHILDREN,
    );
}

/// Fill the menu bar with its own background colour. Windows does not always
/// clear the whole bar, so old caption buttons or old menu text from a
/// previous frame size could stay in the part of the bar it leaves alone.
unsafe fn clear_menu(hwnd: HWND) {
    let mut mbi = MENUBARINFO::default();
    mbi.cbSize = size_of::<MENUBARINFO>() as u32;
    if !GetMenuBarInfo(hwnd, OBJID_MENU, 0, &mut mbi).good() {
        return;
    }
    let mut wr = RECT::default();
    if GetWindowRect(hwnd, &mut wr).is_err() {
        return;
    }
    let r = RECT {
        left: mbi.rcBar.left - wr.left,
        top: mbi.rcBar.top - wr.top,
        right: mbi.rcBar.right - wr.left,
        bottom: mbi.rcBar.bottom - wr.top,
    };
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let brush = menu_brush(hwnd);
    let hdc = GetWindowDC(hwnd);
    if hdc.is_invalid() {
        return;
    }
    let _ = FillRect(hdc, &r, brush);
    ReleaseDC(hwnd, hdc);
}

/// Let Windows draw the window's menu bar, which lives in the non-client
/// area. Give DefWindowProc an update region that holds only the menu bar,
/// in screen coordinates, and the whole bar each time. The native caption
/// and its buttons stay out of the paint, and a menu bar that moved on a skin
/// change keeps no old caption pixels or old text.
///
/// Windows keeps a minimum caption height, so on a skin with a shorter
/// caption the native caption buttons reach down into the menu band. Cut the
/// native caption band out of the region too: `clear_menu` has already filled
/// that strip with the menu colour, and the menu items sit below it.
unsafe fn menu_brush(hwnd: HWND) -> windows::Win32::Graphics::Gdi::HBRUSH {
    let menu = GetMenu(hwnd);
    let mut mi = MENUINFO::default();
    mi.cbSize = size_of::<MENUINFO>() as u32;
    mi.fMask = MIM_BACKGROUND;
    if !menu.is_invalid() && GetMenuInfo(menu, &mut mi).is_ok() && !mi.hbrBack.0.is_null() {
        mi.hbrBack
    } else {
        GetSysColorBrush(COLOR_MENU)
    }
}

unsafe fn call_orig_menu(st: &WinState, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let mut mbi = MENUBARINFO::default();
    mbi.cbSize = size_of::<MENUBARINFO>() as u32;
    if !GetMenuBarInfo(hwnd, OBJID_MENU, 0, &mut mbi).good() {
        return call_orig(st, hwnd, msg, wp, lp);
    }
    let r = mbi.rcBar;
    if r.right <= r.left || r.bottom <= r.top {
        return LRESULT(0);
    }
    let rgn = CreateRectRgn(r.left, r.top, r.right, r.bottom);
    if rgn.0.is_null() {
        return call_orig(st, hwnd, msg, wp, lp);
    }
    let mut wr = RECT::default();
    if GetWindowRect(hwnd, &mut wr).is_ok() {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let (dpi, scale) = scale_of(hwnd);
        let sm = |i| GetSystemMetricsForDpi(i, dpi);
        // The caption buttons Windows draws in the legacy menu pass reach a
        // few pixels below the caption (one more frame edge). Keep them out of
        // the menu paint; the strip is already filled by `clear_menu`.
        let cut =
            (wr.top + native_base_top(style, dpi) + sm(SM_CXSIZEFRAME) + sm(SM_CXPADDEDBORDER) + 1)
                .min(r.bottom);
        if cut > r.top {
            let ghost_w = 3 * sm(SM_CYCAPTION) + px(8, scale);
            let left = (r.right - ghost_w).max(r.left);
            let band = CreateRectRgn(left, r.top, r.right, cut);
            if !band.0.is_null() {
                let _ = CombineRgn(rgn, rgn, band, RGN_DIFF);
                let _ = DeleteObject(HGDIOBJ(band.0));
            }
        }
    }
    let p: WNDPROC = transmute::<isize, WNDPROC>(st.orig);
    let res = CallWindowProcW(p, hwnd, msg, WPARAM(rgn.0 as usize), lp);
    let _ = DeleteObject(HGDIOBJ(rgn.0));
    redraw_menu_text(hwnd);
    res
}

/// Classic non-client painting draws the top-level menu text in the disabled
/// gray when the window is not active. Redraw enabled items in the normal menu
/// text color. Owner-drawn, bitmapped, highlighted and disabled items are left
/// alone.
unsafe fn redraw_menu_text(hwnd: HWND) {
    let hmenu = GetMenu(hwnd);
    if hmenu.is_invalid() {
        return;
    }
    let count = GetMenuItemCount(hmenu);
    if count <= 0 {
        return;
    }
    let mut wr = RECT::default();
    if GetWindowRect(hwnd, &mut wr).is_err() {
        return;
    }
    let mut mbi = MENUBARINFO::default();
    mbi.cbSize = size_of::<MENUBARINFO>() as u32;
    if !GetMenuBarInfo(hwnd, OBJID_MENU, 0, &mut mbi).good() {
        return;
    }
    let bar = RECT {
        left: mbi.rcBar.left - wr.left,
        top: mbi.rcBar.top - wr.top,
        right: mbi.rcBar.right - wr.left,
        bottom: mbi.rcBar.bottom - wr.top,
    };
    if bar.right <= bar.left || bar.bottom <= bar.top {
        return;
    }
    struct Item {
        rc: RECT,
        text: Vec<u16>,
    }
    let mut items: Vec<Item> = Vec::new();
    for i in 0..count {
        let mut buf = [0u16; 200];
        let mut mii = MENUITEMINFOW::default();
        mii.cbSize = size_of::<MENUITEMINFOW>() as u32;
        mii.fMask = MIIM_FTYPE | MIIM_STATE | MIIM_STRING | MIIM_BITMAP;
        mii.dwTypeData = PWSTR(buf.as_mut_ptr());
        mii.cch = buf.len() as u32;
        if GetMenuItemInfoW(hmenu, i as u32, BOOL(1), &mut mii).is_err() {
            continue;
        }
        if mii.fType.0 & (MFT_OWNERDRAW.0 | MFT_SEPARATOR.0 | MFT_BITMAP.0) != 0
            || !mii.hbmpItem.0.is_null()
        {
            continue;
        }
        if mii.fState.0 & (MFS_GRAYED.0 | MFS_HILITE.0) != 0 {
            continue;
        }
        let n = (mii.cch as usize).min(buf.len());
        if n == 0 {
            continue;
        }
        let mut rc = RECT::default();
        if GetMenuItemRect(hwnd, hmenu, i as u32, &mut rc).is_err() {
            continue;
        }
        let r = RECT {
            left: (rc.left - wr.left).max(bar.left),
            top: (rc.top - wr.top).max(bar.top),
            right: (rc.right - wr.left).min(bar.right),
            bottom: (rc.bottom - wr.top).min(bar.bottom),
        };
        if r.right <= r.left || r.bottom <= r.top {
            continue;
        }
        items.push(Item {
            rc: r,
            text: buf[..n].to_vec(),
        });
    }
    if items.is_empty() {
        return;
    }
    let hdc = GetWindowDC(hwnd);
    if hdc.is_invalid() {
        return;
    }
    let (dpi, _) = scale_of(hwnd);
    let mut ncm = NONCLIENTMETRICSW::default();
    ncm.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
    if SystemParametersInfoForDpi(
        SPI_GETNONCLIENTMETRICS.0,
        ncm.cbSize,
        Some(&mut ncm as *mut _ as *mut c_void),
        0,
        dpi,
    )
    .is_err()
    {
        ReleaseDC(hwnd, hdc);
        return;
    }
    let font = CreateFontIndirectW(&ncm.lfMenuFont);
    let old = if font.0.is_null() {
        HGDIOBJ::default()
    } else {
        SelectObject(hdc, HGDIOBJ(font.0))
    };
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(GetSysColor(COLOR_MENUTEXT)));
    let brush = menu_brush(hwnd);
    for it in &mut items {
        FillRect(hdc, &it.rc, brush);
        let _ = DrawTextW(
            hdc,
            &mut it.text,
            &mut it.rc,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_HIDEPREFIX,
        );
    }
    if !old.0.is_null() {
        SelectObject(hdc, old);
    }
    if !font.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
    ReleaseDC(hwnd, hdc);
}

unsafe fn attach(hwnd: HWND) {
    if let Some(st) = state(hwnd) {
        if st.dead.get() {
            // Skinning was turned off while the program had its own window
            // procedure above ours, so our pass-through stayed in the chain.
            // Turn it back on instead of adding a second state.
            st.dead.set(false);
            st.pressed.set(None);
            st.over.set(false);
            st.hot.set(None);
            st.menu_h.set(0);
            st.active.set(GetForegroundWindow() == hwnd);
            set_nc_policy(hwnd, true);
            set_round_corners(hwnd, true);
            sync_shape(hwnd, st);
            SetTimer(hwnd, TIMER_ID, 1000, None);
            reframe(hwnd);
            log(&format!("re-enabled {:?}", hwnd.0));
        } else if ensure_subclass(hwnd, st) {
            log(&format!("re-attached {:?}", hwnd.0));
            set_nc_policy(hwnd, true);
            set_round_corners(hwnd, true);
            sync_shape(hwnd, st);
            reframe(hwnd);
        }
        return;
    }
    log(&format!("attach requested for {:?}", hwnd.0));
    if !eligible(hwnd) {
        log(&format!(
            "attach {:?}: window not eligible (needs caption, top-level, unicode, no toolwindow)",
            hwnd.0
        ));
        return;
    }
    if !shared::host_alive() {
        log(&format!(
            "attach {:?}: host not alive / shared memory unreadable",
            hwnd.0
        ));
        return;
    }
    pin_module();

    let orig = get_long(hwnd, GWLP_WNDPROC);
    if orig == 0 {
        return;
    }
    let st = Box::new(WinState {
        orig,
        dead: Cell::new(false),
        active: Cell::new(GetForegroundWindow() == hwnd),
        menu_h: Cell::new(0),
        pressed: Cell::new(None),
        over: Cell::new(false),
        hot: Cell::new(None),
        shape: Cell::new(None),
        backdrop: Cell::new(None),
        rolled: Cell::new(None),
        rolling: Cell::new(false),
        pinned: Cell::new(false),
        below: Cell::new(false),
        tip: Cell::new(0),
    });
    let ptr = Box::into_raw(st); // intentionally never freed
    if SetPropW(hwnd, prop(), HANDLE(ptr as *mut c_void)).is_err() {
        return;
    }
    set_long(hwnd, GWLP_WNDPROC, skin_proc as *const () as usize as isize);
    set_nc_policy(hwnd, true);
    set_round_corners(hwnd, true);
    if let Some(st) = state(hwnd) {
        sync_shape(hwnd, st);
    }
    SetTimer(hwnd, TIMER_ID, 1000, None);
    reframe(hwnd);
    log(&format!("attached {:?}", hwnd.0));
}

unsafe fn detach_inner(hwnd: HWND, st: &WinState) {
    destroy_tip(st);
    st.hot.set(None);
    unroll(hwnd, st);
    unpin(hwnd, st);
    st.dead.set(true);
    let _ = KillTimer(hwnd, TIMER_ID);
    let ours = skin_proc as *const () as usize as isize;
    if get_long(hwnd, GWLP_WNDPROC) == ours {
        set_long(hwnd, GWLP_WNDPROC, st.orig);
        let _ = RemovePropW(hwnd, prop());
    }
    // If someone subclassed on top of us we can't unlink; we stay in the chain
    // as a pure pass-through (dead == true) and the DLL stays pinned.
    set_nc_policy(hwnd, false);
    set_round_corners(hwnd, false);
    st.shape.set(None);
    sync_backdrop(hwnd, st, false);
    square_region(hwnd, false);
    reframe(hwnd);
}

// ------------------------------------------------------------ window proc

unsafe extern "system" fn skin_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(st) = state(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    if st.dead.get() {
        return call_orig(st, hwnd, msg, wp, lp);
    }
    match catch_unwind(AssertUnwindSafe(|| handle(hwnd, msg, wp, lp, st))) {
        Ok(Some(r)) => r,
        Ok(None) => call_orig(st, hwnd, msg, wp, lp),
        Err(_) => {
            detach_inner(hwnd, st);
            call_orig(st, hwnd, msg, wp, lp)
        }
    }
}

unsafe fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, st: &WinState) -> Option<LRESULT> {
    if msg == proto::msgs().probe {
        return Some(LRESULT(proto::PROBE_MAGIC));
    }
    match msg {
        WM_NCCALCSIZE => Some(on_nccalcsize(hwnd, wp, lp, st)),

        WM_NCPAINT => {
            if has_menu(hwnd) {
                // Paint our frame, clear the menu bar, then let Windows draw
                // only the menu items over it.
                paint_frame(hwnd, st);
                clear_menu(hwnd);
                let r = call_orig_menu(st, hwnd, msg, wp, lp);
                Some(r)
            } else {
                paint_frame(hwnd, st);
                Some(LRESULT(0))
            }
        }

        WM_NCACTIVATE => {
            st.active.set(wp.0 != 0);
            if wp.0 == 0 {
                hide_tip(hwnd, st);
            }
            // lParam = -1 tells DefWindowProc not to repaint the frame itself.
            let r = call_orig(st, hwnd, msg, wp, LPARAM(-1));
            paint_frame(hwnd, st);
            Some(r)
        }

        WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => {
            paint_frame(hwnd, st);
            Some(LRESULT(0))
        }

        WM_SETTEXT => {
            let r = call_orig(st, hwnd, msg, wp, lp);
            // A longer title makes the tab wider (or narrower): update the
            // shape before the new frame is drawn.
            sync_shape(hwnd, st);
            paint_frame(hwnd, st);
            Some(r)
        }

        WM_NCHITTEST => Some(on_nchittest(hwnd, wp, lp, st)),

        // Windows would paint its own "hot"/pressed caption buttons at the native
        // position. Swallow every NC mouse message that targets a caption button.
        WM_NCMOUSEMOVE if is_button_code(wp.0 as isize) => {
            let hot = button_hit_at_cursor(hwnd, st);
            set_hot(hwnd, st, hot);
            Some(LRESULT(0))
        }
        WM_NCMOUSEHOVER_ => {
            if let Some(hit) = st.hot.get() {
                show_tip(hwnd, st, hit);
            }
            Some(LRESULT(0))
        }
        WM_NCLBUTTONDBLCLK | WM_NCLBUTTONUP | WM_NCRBUTTONDOWN | WM_NCRBUTTONUP
            if is_button_code(wp.0 as isize) =>
        {
            Some(LRESULT(0))
        }
        WM_NCMOUSELEAVE_ => {
            hide_tip(hwnd, st);
            if st.hot.replace(None).is_some() {
                paint_frame(hwnd, st);
            }
            Some(LRESULT(0))
        }

        WM_NCLBUTTONDOWN => {
            let hit = match wp.0 as isize {
                H_CLOSE => Some(Hit::Close),
                H_MINBUTTON => Some(Hit::Min),
                H_MAXBUTTON => Some(Hit::Max),
                H_CAPTION => button_hit_at_cursor(hwnd, st).filter(|h| is_button_hit(*h)),
                _ => None,
            };
            hit.map(|hit| start_press(hwnd, st, hit))
        }

        WM_NCLBUTTONDBLCLK if wp.0 as isize == H_CAPTION => {
            if let Some(hit) = button_hit_at_cursor(hwnd, st).filter(|h| is_button_hit(*h)) {
                Some(start_press(hwnd, st, hit))
            } else {
                match shared::read_double_click() {
                    1 => {
                        toggle_rollup(hwnd, st);
                        Some(LRESULT(0))
                    }
                    2 => {
                        let _ = PostMessageW(
                            hwnd,
                            WM_SYSCOMMAND,
                            WPARAM(SC_MINIMIZE as usize),
                            LPARAM(0),
                        );
                        Some(LRESULT(0))
                    }
                    3 => Some(LRESULT(0)),
                    _ => None,
                }
            }
        }

        WM_MOUSEMOVE if st.pressed.get().is_some() => {
            let over = pressed_is_under_cursor(hwnd, st);
            if over != st.over.get() {
                st.over.set(over);
                paint_frame(hwnd, st);
            }
            Some(LRESULT(0))
        }

        WM_LBUTTONUP if st.pressed.get().is_some() => {
            let over = pressed_is_under_cursor(hwnd, st);
            let p = st.pressed.take();
            st.over.set(false);
            let _ = ReleaseCapture();
            if over {
                if let Some(p) = p {
                    perform(hwnd, p, st);
                }
            }
            paint_frame(hwnd, st);
            Some(LRESULT(0))
        }

        WM_CAPTURECHANGED if st.pressed.get().is_some() => {
            st.pressed.set(None);
            st.over.set(false);
            paint_frame(hwnd, st);
            None
        }

        WM_SYSCOMMAND => {
            if st.rolled.get().is_some() {
                let cmd = (wp.0 & 0xFFF0) as u32;
                if cmd == SC_MAXIMIZE || (cmd == SC_RESTORE && !IsIconic(hwnd).as_bool()) {
                    unroll(hwnd, st);
                }
            }
            None
        }

        WM_GETMINMAXINFO => Some(on_getminmaxinfo(hwnd, wp, lp, st)),

        WM_SIZE => {
            sync_shape(hwnd, st);
            if let Some(saved) = st.rolled.get() {
                if !st.rolling.get() && !IsIconic(hwnd).as_bool() {
                    if IsZoomed(hwnd).as_bool() {
                        // The program maximized the window itself, so the
                        // saved rectangle is no longer useful.
                        st.rolled.set(None);
                    } else if shared::read().0 == saved.skin && !saved.stubborn {
                        let mut wr = RECT::default();
                        if GetWindowRect(hwnd, &mut wr).is_ok() && !fits_height(&wr, saved.height) {
                            // The program resized itself while rolled (some
                            // programs enforce their own minimum height). Ask
                            // for the rolled height again after this change.
                            let _ = PostMessageW(hwnd, WM_APPLY_ROLL, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            }
            None
        }

        WM_APPLY_ROLL => {
            apply_roll(hwnd, st);
            Some(LRESULT(0))
        }

        WM_DWMCOMPOSITIONCHANGED => {
            set_nc_policy(hwnd, true);
            set_round_corners(hwnd, true);
            sync_shape(hwnd, st);
            paint_frame(hwnd, st);
            Some(LRESULT(0))
        }

        WM_TIMER if wp.0 == TIMER_ID => {
            if !shared::host_alive() {
                detach_inner(hwnd, st);
            } else {
                let mut changed = ensure_subclass(hwnd, st);
                // A program can turn DWM's own frame back on after we attach.
                if !nc_rendering_disabled(hwnd) {
                    set_nc_policy(hwnd, true);
                    changed = true;
                }
                set_round_corners(hwnd, true);
                // A refresh message can be missed while a program is busy.
                // Put back a rolled or pinned window that has no button now,
                // and retry a restore that did not take yet.
                if let Some(r) = st.rolled.get() {
                    if r.stubborn || !skin_has_part(shared::PART_ROLLUP) {
                        unroll(hwnd, st);
                        changed = true;
                    } else {
                        fit_roll(hwnd, st);
                    }
                }
                if st.pinned.get() && !skin_has_part(shared::PART_PIN) {
                    unpin(hwnd, st);
                    changed = true;
                }
                if st.below.get() && !skin_has_part(shared::PART_BELOW) {
                    unbelow(hwnd, st);
                    changed = true;
                }
                if changed {
                    reframe(hwnd);
                }
                sync_shape(hwnd, st);
            }
            Some(LRESULT(0))
        }

        WM_NCDESTROY => {
            destroy_tip(st);
            let _ = KillTimer(hwnd, TIMER_ID);
            st.dead.set(true);
            let _ = RemovePropW(hwnd, prop());
            None
        }

        _ => None,
    }
}

// ---------------------------------------------------------------- geometry

unsafe fn scale_of(hwnd: HWND) -> (u32, f32) {
    let dpi = GetDpiForWindow(hwnd);
    let dpi = if dpi == 0 { 96 } else { dpi };
    (dpi, dpi as f32 / 96.0)
}

/// Height of Windows' own top frame + caption (without any menu bar).
unsafe fn native_base_top(style: u32, dpi: u32) -> i32 {
    let sm = |i| GetSystemMetricsForDpi(i, dpi);
    let border = if style & WS_THICKFRAME.0 != 0 {
        sm(SM_CYSIZEFRAME) + sm(SM_CXPADDEDBORDER)
    } else {
        sm(SM_CYFIXEDFRAME)
    };
    border + sm(SM_CYCAPTION)
}

fn is_button_code(c: isize) -> bool {
    c == H_CLOSE || c == H_MINBUTTON || c == H_MAXBUTTON
}

unsafe fn has_menu(hwnd: HWND) -> bool {
    !GetMenu(hwnd).is_invalid()
}

/// Where Windows actually put the menu bar, in window-local coordinates.
unsafe fn menu_rect_local(hwnd: HWND, wr: &RECT) -> Option<RECT> {
    if !has_menu(hwnd) {
        return None;
    }
    let mut mbi = MENUBARINFO::default();
    mbi.cbSize = size_of::<MENUBARINFO>() as u32;
    if !GetMenuBarInfo(hwnd, OBJID_MENU, 0, &mut mbi).good() {
        return None;
    }
    let r = mbi.rcBar;
    if r.right <= r.left || r.bottom <= r.top {
        return None;
    }
    Some(RECT {
        left: r.left - wr.left,
        top: r.top - wr.top,
        right: r.right - wr.left,
        bottom: r.bottom - wr.top,
    })
}

/// Turns Windows' proposed client rect (`nat`) into ours.
unsafe fn adjust(hwnd: HWND, st: &WinState, win: &RECT, nat: &RECT, native: bool) -> RECT {
    if IsIconic(hwnd).as_bool() {
        return *nat;
    }
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    let (dpi, scale) = scale_of(hwnd);
    let base = native_base_top(style, dpi);
    let extra = (nat.top - win.top) - base;

    // Menu bar height: one line is SM_CYMENU; trust the measured extra only
    // if it's a plausible multi-line value.
    let menu = if has_menu(hwnd) {
        let one = GetSystemMetricsForDpi(SM_CYMENU, dpi);
        if extra >= one && extra <= 4 * one {
            extra
        } else {
            one
        }
    } else {
        0
    };
    st.menu_h.set(menu);

    static N: AtomicU32 = AtomicU32::new(0);
    if N.fetch_add(1, Ordering::Relaxed) < 40 {
        log(&format!(
            "nccalcsize {:?}: win=({},{},{},{}) nat=({},{},{},{}) dpi={} base={} extra={} menu={} native={}",
            hwnd.0, win.left, win.top, win.right, win.bottom, nat.left, nat.top, nat.right,
            nat.bottom, dpi, base, extra, menu, native
        ));
    }

    if native {
        return *nat;
    }
    let (skin, _) = current_skin();
    let b = if IsZoomed(hwnd).as_bool() {
        0
    } else {
        skin.border(scale)
    };
    RECT {
        left: win.left + b,
        top: win.top + b + skin.caption(scale) + menu,
        right: win.right - b,
        bottom: win.bottom - b,
    }
}

unsafe fn on_nccalcsize(hwnd: HWND, wp: WPARAM, lp: LPARAM, st: &WinState) -> LRESULT {
    let (_, native) = shared::read();
    if wp.0 != 0 {
        let p = lp.0 as *mut NCCALCSIZE_PARAMS;
        let win = (*p).rgrc[0];
        let r = call_orig(st, hwnd, WM_NCCALCSIZE, wp, lp);
        let nat = (*p).rgrc[0];
        (*p).rgrc[0] = adjust(hwnd, st, &win, &nat, native);
        r
    } else {
        let p = lp.0 as *mut RECT;
        let win = *p;
        let r = call_orig(st, hwnd, WM_NCCALCSIZE, wp, lp);
        let nat = *p;
        *p = adjust(hwnd, st, &win, &nat, native);
        r
    }
}

unsafe fn on_getminmaxinfo(hwnd: HWND, wp: WPARAM, lp: LPARAM, st: &WinState) -> LRESULT {
    let r = call_orig(st, hwnd, WM_GETMINMAXINFO, wp, lp);
    let (_, native) = shared::read();
    if !native {
        // Windows lets a maximized window hang off-screen by its frame size.
        // Our maximized frame has no border, so make the window exactly fit the work area.
        let mmi = &mut *(lp.0 as *mut MINMAXINFO);
        let (px, py) = (mmi.ptMaxPosition.x, mmi.ptMaxPosition.y);
        if px < 0 && px == py && px >= -64 {
            mmi.ptMaxPosition = POINT { x: 0, y: 0 };
            mmi.ptMaxSize.x += 2 * px;
            mmi.ptMaxSize.y += 2 * py;
        }
    }
    // A rolled window must be allowed to be as short as its title bar.
    if st.rolled.get().is_some() || st.rolling.get() {
        let mmi = &mut *(lp.0 as *mut MINMAXINFO);
        mmi.ptMinTrackSize.y = 1;
    }
    r
}

unsafe fn frame_info(
    hwnd: HWND,
    st: &WinState,
    skin: &dyn Skin,
    native: bool,
) -> Option<(FrameInfo, RECT, Option<RECT>)> {
    if IsIconic(hwnd).as_bool() {
        return None;
    }
    let mut wr = RECT::default();
    GetWindowRect(hwnd, &mut wr).ok()?;
    let mut cr = RECT::default();
    GetClientRect(hwnd, &mut cr).ok()?;
    let mut tl = POINT::default();
    if !ClientToScreen(hwnd, &mut tl).as_bool() {
        return None;
    }
    let (w, h) = (wr.right - wr.left, wr.bottom - wr.top);
    let (ox, oy) = (tl.x - wr.left, tl.y - wr.top);
    let client = RECT {
        left: ox,
        top: oy,
        right: ox + cr.right,
        bottom: oy + cr.bottom,
    };
    let (_, scale) = scale_of(hwnd);
    let maximized = IsZoomed(hwnd).as_bool();
    let border = if native {
        client.left.max(1)
    } else if maximized {
        0
    } else {
        skin.border(scale)
    };

    let mut menu = menu_rect_local(hwnd, &wr)
        .filter(|m| m.top >= 0 && m.bottom <= client.top + 2 && m.left >= 0);
    if menu.is_none() && has_menu(hwnd) && st.menu_h.get() > 0 {
        // GetMenuBarInfo failed: assume the menu sits directly above the client area.
        let mh = st.menu_h.get();
        menu = Some(RECT {
            left: client.left,
            top: (client.top - mh).max(0),
            right: client.right,
            bottom: client.top,
        });
    }
    let bar_bottom = match &menu {
        Some(m) => m.top.min(client.top),
        None => client.top,
    };

    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;

    let f = FrameInfo {
        w,
        h,
        border,
        client,
        bar_bottom,
        scale,
        active: st.active.get(),
        maximized,
        can_min: style & WS_MINIMIZEBOX.0 != 0,
        can_max: style & WS_MAXIMIZEBOX.0 != 0,
        pinned: {
            let topmost = ex & WS_EX_TOPMOST.0 != 0;
            if !topmost {
                // The program took the topmost state away itself.
                st.pinned.set(false);
            }
            topmost
        },
        rolled: st.rolled.get().is_some(),
        title: String::from_utf16_lossy(&buf[..n]),
        hover: st.hot.get(),
        pressed: if st.over.get() {
            st.pressed.get()
        } else {
            None
        },
        icon: window_icon(hwnd),
        below: st.below.get(),
    };
    Some((f, wr, menu))
}

// ---------------------------------------------------------------- painting

unsafe fn paint_frame(hwnd: HWND, st: &WinState) {
    let (skin, native) = current_skin();
    let Some((f, _, menu)) = frame_info(hwnd, st, skin, native) else {
        return;
    };

    static N: AtomicU32 = AtomicU32::new(0);
    if N.fetch_add(1, Ordering::Relaxed) < 30 {
        let c = f.client;
        log(&format!(
            "paint {:?}: size={}x{} client=({},{},{},{}) bar_bottom={} menu={:?} border={} scale={} native={}",
            hwnd.0, f.w, f.h, c.left, c.top, c.right, c.bottom, f.bar_bottom,
            menu.map(|m| (m.left, m.top, m.right, m.bottom)), f.border, f.scale, native
        ));
    }

    let hdc = GetWindowDC(hwnd);
    if hdc.is_invalid() {
        return;
    }
    if let Some(m) = menu {
        ExcludeClipRect(hdc, m.left, m.top, m.right, m.bottom); // leave the real menu bar alone
    }

    // Paint only the four strips around the client area, each into a small
    // bitmap (a full-window bitmap is tens of MB on a big monitor and makes
    // resizing flicker). The skin draws in window coordinates; the viewport
    // origin shifts them into each strip's bitmap.
    let c = f.client;
    let strips = [
        (0, 0, f.w, c.top),
        (0, c.bottom, f.w, f.h),
        (0, c.top, c.left, c.bottom),
        (c.right, c.top, f.w, c.bottom),
    ];
    for (x0, y0, x1, y1) in strips {
        let (rw, rh) = (x1 - x0, y1 - y0);
        if rw <= 0 || rh <= 0 {
            continue;
        }
        let Some(dib) = Dib::new(rw, rh) else {
            continue;
        };
        let _ = SetViewportOrgEx(dib.dc, -x0, -y0, None);
        let canvas = Canvas {
            dc: dib.dc,
            scale: f.scale,
        };
        skin.paint(&canvas, &f);
        let _ = GdiFlush();
        // The bitmap's viewport origin is (-x0, -y0), so the source point in
        // the bitmap is (x0, y0) in the bitmap's logical coordinates. Asking
        // for (0, 0) started outside the bitmap and left most of the left,
        // right and bottom strips unpainted.
        let _ = BitBlt(hdc, x0, y0, rw, rh, dib.dc, x0, y0, SRCCOPY);
    }
    ReleaseDC(hwnd, hdc);
}

// ------------------------------------------------------------ hit testing

unsafe fn local_cursor(hwnd: HWND, wr: &RECT) -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    GetCursorPos(&mut pt).ok()?;
    let _ = hwnd;
    Some((pt.x - wr.left, pt.y - wr.top))
}

unsafe fn pressed_is_under_cursor(hwnd: HWND, st: &WinState) -> bool {
    let (skin, native) = current_skin();
    let Some((f, wr, _)) = frame_info(hwnd, st, skin, native) else {
        return false;
    };
    let Some((x, y)) = local_cursor(hwnd, &wr) else {
        return false;
    };
    Some(hit_test(skin, &f, x, y)) == st.pressed.get()
}

/// Remember which caption button the pointer is over, so the skin can draw
/// hover and on-hover glyphs, and ask Windows to tell us when the pointer
/// leaves the window and when it has rested long enough for a tooltip.
unsafe fn set_hot(hwnd: HWND, st: &WinState, hot: Option<Hit>) {
    if st.hot.get() == hot {
        return;
    }
    st.hot.set(hot);
    hide_tip(hwnd, st);
    if hot.is_some() {
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE | TME_NONCLIENT | TME_HOVER,
            hwndTrack: hwnd,
            dwHoverTime: HOVER_DEFAULT,
        };
        let _ = TrackMouseEvent(&mut track);
    }
    paint_frame(hwnd, st);
}

// ---------------------------------------------------------------- tooltips

/// The tooltip control here is the older comctl32 (the hooked program has no
/// manifest for the newer one), and it only accepts the size of the tool
/// struct without its last field.
const TOOL_INFO_SIZE: u32 = (size_of::<TTTOOLINFOW>() - size_of::<*mut c_void>()) as u32;

/// The tooltip text of a caption button. The window menu, the app icon, the
/// help button and the title have no tooltip.
unsafe fn hit_tip(hwnd: HWND, hit: Hit) -> Option<&'static str> {
    match hit {
        Hit::Close => Some("Close"),
        Hit::Min => Some("Minimize"),
        Hit::Max if IsZoomed(hwnd).as_bool() => Some("Restore"),
        Hit::Max => Some("Maximize"),
        Hit::Pin => Some("Always on top"),
        Hit::Rollup => Some("Roll up"),
        Hit::Below => Some("Always below"),
        _ => None,
    }
}

fn tool_info(owner: HWND, text: PWSTR) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: TOOL_INFO_SIZE,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd: owner,
        lpszText: text,
        ..Default::default()
    }
}

fn pack_tip(x: i32, y: i32) -> isize {
    ((x as u16 as isize) & 0xFFFF) | (((y as u16 as isize) & 0xFFFF) << 16)
}

/// Make the tooltip window for this window, once. It is owned by the window,
/// so Windows closes it with the window.
unsafe fn ensure_tip(hwnd: HWND, st: &WinState) -> Option<HWND> {
    let cur = st.tip.get();
    if cur != 0 {
        let window = HWND(cur as *mut c_void);
        if IsWindow(window).as_bool() {
            return Some(window);
        }
        st.tip.set(0);
    }
    let controls = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES,
    };
    let _ = InitCommonControlsEx(&controls);
    let hinstance = GetModuleHandleW(None).ok()?;
    let window = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        w!("tooltips_class32"),
        w!(""),
        WS_POPUP | WINDOW_STYLE(TTS_NOPREFIX | TTS_ALWAYSTIP),
        0,
        0,
        0,
        0,
        hwnd,
        None,
        hinstance,
        None,
    )
    .ok()?;
    let mut tool = tool_info(hwnd, PWSTR::null());
    let added = SendMessageW(
        window,
        TTM_ADDTOOLW,
        WPARAM(0),
        LPARAM(&mut tool as *mut TTTOOLINFOW as isize),
    );
    if added.0 == 0 {
        let _ = DestroyWindow(window);
        return None;
    }
    let _ = SendMessageW(window, TTM_SETMAXTIPWIDTH, WPARAM(0), LPARAM(300));
    st.tip.set(window.0 as isize);
    Some(window)
}

/// Put the tip just below the button, or above it when there is no room
/// below, centred on the button and kept inside the monitor's work area.
unsafe fn tip_pos(btn: &RECT, w: i32, h: i32) -> (i32, i32) {
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mon = MonitorFromRect(btn, MONITOR_DEFAULTTONEAREST);
    let work = if GetMonitorInfoW(mon, &mut mi).as_bool() {
        mi.rcWork
    } else {
        RECT {
            left: -32000,
            top: -32000,
            right: 32000,
            bottom: 32000,
        }
    };
    let cx = btn.left + (btn.right - btn.left) / 2;
    let x = (cx - w / 2).clamp(work.left + 4, (work.right - w - 4).max(work.left + 4));
    let mut y = btn.bottom + 4;
    if y + h > work.bottom - 4 {
        y = btn.top - h - 4;
    }
    let y = y.clamp(work.top + 4, (work.bottom - h - 4).max(work.top + 4));
    (x, y)
}

/// Show the tooltip of a caption button.
unsafe fn show_tip(hwnd: HWND, st: &WinState, hit: Hit) {
    let Some(text) = hit_tip(hwnd, hit) else {
        return;
    };
    let (skin, native) = current_skin();
    let Some((f, wr, _)) = frame_info(hwnd, st, skin, native) else {
        return;
    };
    let Some((_, r)) = skin.buttons(&f).into_iter().find(|(h, _)| *h == hit) else {
        return;
    };
    let Some(window) = ensure_tip(hwnd, st) else {
        return;
    };
    let btn = RECT {
        left: wr.left + r.left,
        top: wr.top + r.top,
        right: wr.left + r.right,
        bottom: wr.top + r.bottom,
    };
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let mut info = tool_info(hwnd, PWSTR(wide.as_mut_ptr()));
    let (rx, ry) = tip_pos(&btn, 220, 30);
    let _ = SendMessageW(
        window,
        TTM_UPDATETIPTEXTW,
        WPARAM(0),
        LPARAM(&mut info as *mut TTTOOLINFOW as isize),
    );
    let _ = SendMessageW(
        window,
        TTM_TRACKPOSITION,
        WPARAM(0),
        LPARAM(pack_tip(rx, ry)),
    );
    let _ = SendMessageW(
        window,
        TTM_TRACKACTIVATE,
        WPARAM(1),
        LPARAM(&mut info as *mut TTTOOLINFOW as isize),
    );
    // The tip sizes itself when it first shows, so move it again with its
    // real size.
    let mut rect = RECT::default();
    if GetWindowRect(window, &mut rect).is_ok() {
        let (tx, ty) = tip_pos(&btn, rect.right - rect.left, rect.bottom - rect.top);
        let _ = SendMessageW(
            window,
            TTM_TRACKPOSITION,
            WPARAM(0),
            LPARAM(pack_tip(tx, ty)),
        );
    }
}

/// Take the tip away, if it is up.
unsafe fn hide_tip(hwnd: HWND, st: &WinState) {
    let cur = st.tip.get();
    if cur == 0 {
        return;
    }
    let window = HWND(cur as *mut c_void);
    if !IsWindow(window).as_bool() {
        st.tip.set(0);
        return;
    }
    let mut info = tool_info(hwnd, PWSTR::null());
    let _ = SendMessageW(
        window,
        TTM_TRACKACTIVATE,
        WPARAM(0),
        LPARAM(&mut info as *mut TTTOOLINFOW as isize),
    );
}

/// Destroy the tooltip window of a window that stops being skinned.
unsafe fn destroy_tip(st: &WinState) {
    let cur = st.tip.replace(0);
    if cur != 0 {
        let window = HWND(cur as *mut c_void);
        if IsWindow(window).as_bool() {
            let _ = DestroyWindow(window);
        }
    }
}

/// The caption button under the cursor, if any.
unsafe fn button_hit_at_cursor(hwnd: HWND, st: &WinState) -> Option<Hit> {
    let (skin, native) = current_skin();
    let (f, wr, _) = frame_info(hwnd, st, skin, native)?;
    let (x, y) = local_cursor(hwnd, &wr)?;
    match hit_test(skin, &f, x, y) {
        hit if is_button_hit(hit) => Some(hit),
        _ => None,
    }
}

unsafe fn on_nchittest(hwnd: HWND, wp: WPARAM, lp: LPARAM, st: &WinState) -> LRESULT {
    let d = call_orig(st, hwnd, WM_NCHITTEST, wp, lp);
    let (skin, native) = current_skin();
    let Some((f, wr, menu)) = frame_info(hwnd, st, skin, native) else {
        return d;
    };

    let x = (lp.0 & 0xFFFF) as i16 as i32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
    let (lx, ly) = (x - wr.left, y - wr.top);
    let c = f.client;

    if lx >= c.left && lx < c.right && ly >= c.top && ly < c.bottom {
        set_hot(hwnd, st, None);
        return d; // client area: whatever the app / DefWindowProc says
    }
    if let Some(m) = menu {
        if lx >= m.left && lx < m.right && ly >= m.top && ly < m.bottom {
            set_hot(hwnd, st, None);
            return LRESULT(H_MENU);
        }
    }
    let mut hit = hit_test(skin, &f, lx, ly);
    if st.rolled.get().is_some() && matches!(hit, Hit::Edge(_)) {
        hit = Hit::Caption;
    }
    let hot = if is_button_hit(hit) { Some(hit) } else { None };
    set_hot(hwnd, st, hot);
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    match hit {
        Hit::Close => LRESULT(H_CLOSE),
        Hit::Min => LRESULT(H_MINBUTTON),
        Hit::Max => LRESULT(H_MAXBUTTON),
        Hit::Pin | Hit::Rollup | Hit::Icon | Hit::Menu | Hit::Help | Hit::Below => {
            LRESULT(H_CAPTION)
        }
        Hit::Caption => LRESULT(H_CAPTION),
        Hit::Edge(code) => {
            if style & WS_THICKFRAME.0 != 0 {
                LRESULT(code as isize)
            } else {
                LRESULT(H_BORDER)
            }
        }
        Hit::Client => LRESULT(H_BORDER),
    }
}

unsafe fn start_press(hwnd: HWND, st: &WinState, hit: Hit) -> LRESULT {
    hide_tip(hwnd, st);
    st.pressed.set(Some(hit));
    st.over.set(true);
    st.hot.set(Some(hit));
    SetCapture(hwnd);
    paint_frame(hwnd, st);
    LRESULT(0)
}

/// True when the window height is within 2 pixels of `want`.
fn fits_height(r: &RECT, want: i32) -> bool {
    (r.bottom - r.top - want).abs() <= 2
}

/// Move and size a window with our resize guard on. Returns the rectangle
/// Windows ended up with. `force` skips WM_WINDOWPOSCHANGING for programs
/// that clamp the size there.
unsafe fn place(hwnd: HWND, st: &WinState, r: RECT, force: bool) -> RECT {
    let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if force {
        flags |= SWP_NOSENDCHANGING;
    }
    st.rolling.set(true);
    let _ = SetWindowPos(
        hwnd,
        None,
        r.left,
        r.top,
        (r.right - r.left).max(1),
        (r.bottom - r.top).max(1),
        flags,
    );
    st.rolling.set(false);
    let mut got = RECT::default();
    if GetWindowRect(hwnd, &mut got).is_err() {
        got = r;
    }
    got
}

/// Put a rolled window back to the rectangle it had before. The saved size is
/// kept until the window is really back at its old height, so a restore that a
/// program refuses is tried again on the next press and on the timer.
unsafe fn unroll(hwnd: HWND, st: &WinState) {
    let Some(saved) = st.rolled.get() else {
        return;
    };
    let r = saved.restore;
    let want_h = (r.bottom - r.top).max(1);
    let mut got = place(hwnd, st, r, false);
    if got.bottom - got.top < want_h - 2 {
        got = place(hwnd, st, r, true);
    }
    if got.bottom - got.top >= want_h - 2 {
        st.rolled.set(None);
    }
    sync_shape(hwnd, st);
    paint_frame(hwnd, st);
}

/// Keep a rolled window at the height of the current title bar after a title
/// bar change.
unsafe fn fit_roll(hwnd: HWND, st: &WinState) {
    let Some(mut saved) = st.rolled.get() else {
        return;
    };
    if st.rolling.get() || IsIconic(hwnd).as_bool() {
        return;
    }
    let (skin, native) = current_skin();
    let Some((f, _, _)) = frame_info(hwnd, st, skin, native) else {
        return;
    };
    let target = (f.bar_bottom + f.border).max(1);
    let skin_now = shared::read().0;
    if saved.skin != skin_now || saved.height != target {
        saved.skin = skin_now;
        saved.height = target;
        saved.retries = 0;
        saved.stubborn = false;
        st.rolled.set(Some(saved));
    }
    if saved.stubborn {
        return;
    }
    let mut wr = RECT::default();
    if GetWindowRect(hwnd, &mut wr).is_err() || fits_height(&wr, target) {
        return;
    }
    let want = RECT {
        left: wr.left,
        top: wr.top,
        right: wr.right,
        bottom: wr.top + target,
    };
    let got = place(hwnd, st, want, false);
    if !fits_height(&got, target) {
        let _ = place(hwnd, st, want, true);
    }
}

/// Keep a rolled window at its rolled height when its program resized it.
/// Some programs enforce their own minimum height (Firefox, CudaText), so the
/// height is set again a few times. After that, put the window back instead
/// of leaving it half rolled up.
unsafe fn apply_roll(hwnd: HWND, st: &WinState) {
    let Some(mut saved) = st.rolled.get() else {
        return;
    };
    if st.rolling.get() || saved.stubborn || IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
        return;
    }
    if shared::read().0 != saved.skin {
        return; // a title bar change is handled by `reframe`
    }
    let mut wr = RECT::default();
    if GetWindowRect(hwnd, &mut wr).is_err() || fits_height(&wr, saved.height) {
        return;
    }
    if saved.retries >= 3 {
        saved.stubborn = true;
        st.rolled.set(Some(saved));
        unroll(hwnd, st);
        return;
    }
    saved.retries += 1;
    st.rolled.set(Some(saved));
    let want = RECT {
        left: wr.left,
        top: wr.top,
        right: wr.right,
        bottom: wr.top + saved.height,
    };
    let mut got = place(hwnd, st, want, false);
    if !fits_height(&got, saved.height) {
        got = place(hwnd, st, want, true);
    }
    if !fits_height(&got, saved.height) {
        let _ = PostMessageW(hwnd, WM_APPLY_ROLL, WPARAM(0), LPARAM(0));
    }
    sync_shape(hwnd, st);
    paint_frame(hwnd, st);
}

/// Roll a window up to its title bar, or put it back.
unsafe fn toggle_rollup(hwnd: HWND, st: &WinState) {
    if st.rolled.get().is_some() {
        unroll(hwnd, st);
        return;
    }
    if IsIconic(hwnd).as_bool() {
        return;
    }
    if IsZoomed(hwnd).as_bool() {
        let _ = ShowWindow(hwnd, SW_RESTORE);
    }
    let (skin, native) = current_skin();
    let Some((f, wr, _)) = frame_info(hwnd, st, skin, native) else {
        return;
    };
    let w = wr.right - wr.left;
    let h_now = wr.bottom - wr.top;
    let target = (f.bar_bottom + f.border).max(1);
    if w <= 0 || target >= h_now {
        return;
    }
    let want = RECT {
        left: wr.left,
        top: wr.top,
        right: wr.left + w,
        bottom: wr.top + target,
    };
    let mut got = place(hwnd, st, want, false);
    if !fits_height(&got, target) {
        got = place(hwnd, st, want, true);
    }
    if fits_height(&got, target) {
        st.rolled.set(Some(Rolled {
            restore: wr,
            height: got.bottom - got.top,
            skin: shared::read().0,
            retries: 0,
            stubborn: false,
        }));
    } else {
        // The program would not shrink to its title bar: put it back.
        let _ = place(hwnd, st, wr, false);
    }
    sync_shape(hwnd, st);
    paint_frame(hwnd, st);
}

/// Take away the Always below state, when the part is no longer on the bar.
unsafe fn unbelow(hwnd: HWND, st: &WinState) {
    if !st.below.replace(false) {
        return;
    }
    let _ = SetWindowPos(
        hwnd,
        HWND_NOTOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
    );
}

/// Open the window's system menu under the button that was pressed.
unsafe fn show_system_menu(hwnd: HWND, st: &WinState, hit: Hit) {
    let hmenu = GetSystemMenu(hwnd, false);
    if hmenu.is_invalid() {
        return;
    }
    let (skin, native) = current_skin();
    let mut x = 0i32;
    let mut y = 0i32;
    if let Some((f, wr, _)) = frame_info(hwnd, st, skin, native) {
        if let Some((_, r)) = skin.buttons(&f).into_iter().find(|(h, _)| *h == hit) {
            x = wr.left + r.left;
            y = wr.top + r.bottom;
        }
    }
    if x == 0 && y == 0 {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        x = pt.x;
        y = pt.y;
    }
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(hmenu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, None);
    if cmd.0 != 0 {
        let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(cmd.0 as usize), LPARAM(0));
    }
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
}

/// The window's small icon, or 0 when it has none.
unsafe fn window_icon(hwnd: HWND) -> isize {
    for kind in [0usize, ICON_SMALL2 as usize, 1] {
        let mut result: usize = 0;
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(kind),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            50,
            Some(&mut result as *mut usize),
        );
        if result != 0 {
            return result as isize;
        }
    }
    let small = GetClassLongW(hwnd, GCLP_HICONSM);
    if small != 0 {
        return small as isize;
    }
    GetClassLongW(hwnd, GCLP_HICON) as isize
}

unsafe fn perform(hwnd: HWND, hit: Hit, st: &WinState) {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    match hit {
        Hit::Pin => {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let pinning = ex & WS_EX_TOPMOST.0 == 0;
            let after = if pinning {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let _ = SetWindowPos(
                hwnd,
                after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            st.pinned.set(pinning);
            if pinning {
                st.below.set(false);
            }
            paint_frame(hwnd, st);
            return;
        }
        Hit::Rollup => {
            toggle_rollup(hwnd, st);
            return;
        }
        Hit::Below => {
            let was = st.below.get();
            let on = !was;
            if on {
                st.pinned.set(false);
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                if ex & WS_EX_TOPMOST.0 != 0 {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_NOTOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                let _ = SetWindowPos(
                    hwnd,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            } else if was {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            st.below.set(on);
            paint_frame(hwnd, st);
            return;
        }
        Hit::Menu => {
            show_system_menu(hwnd, st, Hit::Menu);
            return;
        }
        Hit::Icon => {
            let menu_on = current_skin().0.icon_menu();
            if menu_on {
                show_system_menu(hwnd, st, Hit::Icon);
            }
            return;
        }
        Hit::Help => {
            let _ = PostMessageW(
                hwnd,
                WM_SYSCOMMAND,
                WPARAM(SC_CONTEXTHELP as usize),
                LPARAM(0),
            );
            return;
        }
        _ => {}
    }
    let cmd = match hit {
        Hit::Close => SC_CLOSE,
        Hit::Min if style & WS_MINIMIZEBOX.0 != 0 => SC_MINIMIZE,
        Hit::Max if style & WS_MAXIMIZEBOX.0 != 0 => {
            if IsZoomed(hwnd).as_bool() {
                SC_RESTORE
            } else {
                SC_MAXIMIZE
            }
        }
        _ => return,
    };
    let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0));
}
