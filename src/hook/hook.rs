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
    BitBlt, ClientToScreen, CombineRgn, CreateFontIndirectW, CreateRectRgn, DeleteObject,
    DrawTextW, ExcludeClipRect, FillRect, GdiFlush, GetSysColor, GetSysColorBrush, GetWindowDC,
    RedrawWindow, ReleaseDC, SelectObject, SetBkMode, SetTextColor, SetViewportOrgEx, SetWindowRgn,
    COLOR_MENU, COLOR_MENUTEXT, DT_CENTER, DT_HIDEPREFIX, DT_SINGLELINE, DT_VCENTER, HGDIOBJ, HRGN,
    RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE, RGN_DIFF, RGN_OR, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{px, Canvas, Dib};
use crate::logfile::log;
use crate::proto;
use crate::shared;
use crate::skin::{hit_test, FrameInfo, Hit, Skin};
use crate::skins;

const TIMER_ID: usize = 0x5B11;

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
    /// Fingerprint of the window shape last given to Windows, so a repaint or
    /// a timer tick does not set the same region again.
    shape: Cell<Option<u64>>,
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
    let shape = frame_info(hwnd, st, skin, native)
        .and_then(|(f, _, _)| skin.shape(&f).map(|rects| (f.w, f.h, rects)));
    let (w, h, rects) = match shape {
        Some((w, h, rects)) if w > 0 && h > 0 && !rects.is_empty() => (w, h, rects),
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
            )
        }
    };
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
    for r in &valid {
        mix(r.left);
        mix(r.top);
        mix(r.right);
        mix(r.bottom);
    }
    if st.shape.get() == Some(sig) {
        return;
    }
    let rgn = CreateRectRgn(valid[0].left, valid[0].top, valid[0].right, valid[0].bottom);
    if rgn.0.is_null() {
        return;
    }
    for r in &valid[1..] {
        let piece = CreateRectRgn(r.left, r.top, r.right, r.bottom);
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

unsafe fn reframe(hwnd: HWND) {
    // A skin change can add or remove a window shape (the BeOS tab).
    if let Some(st) = state(hwnd) {
        if !st.dead.get() {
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
        shape: Cell::new(None),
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
        WM_NCMOUSEMOVE | WM_NCMOUSEHOVER_ | WM_NCLBUTTONDBLCLK | WM_NCLBUTTONUP
        | WM_NCRBUTTONDOWN | WM_NCRBUTTONUP
            if is_button_code(wp.0 as isize) =>
        {
            Some(LRESULT(0))
        }
        WM_NCMOUSELEAVE_ => Some(LRESULT(0)),

        WM_NCLBUTTONDOWN => {
            let hit = match wp.0 as isize {
                H_CLOSE => Hit::Close,
                H_MINBUTTON => Hit::Min,
                H_MAXBUTTON => Hit::Max,
                _ => return None,
            };
            st.pressed.set(Some(hit));
            st.over.set(true);
            SetCapture(hwnd);
            paint_frame(hwnd, st);
            Some(LRESULT(0))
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
                    perform(hwnd, p);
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

        WM_GETMINMAXINFO => Some(on_getminmaxinfo(hwnd, wp, lp, st)),

        WM_SIZE => {
            sync_shape(hwnd, st);
            None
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
                if changed {
                    reframe(hwnd);
                }
                sync_shape(hwnd, st);
            }
            Some(LRESULT(0))
        }

        WM_NCDESTROY => {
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
        title: String::from_utf16_lossy(&buf[..n]),
        hover: None,
        pressed: if st.over.get() {
            st.pressed.get()
        } else {
            None
        },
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
        return d; // client area: whatever the app / DefWindowProc says
    }
    if let Some(m) = menu {
        if lx >= m.left && lx < m.right && ly >= m.top && ly < m.bottom {
            return LRESULT(H_MENU);
        }
    }
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    match hit_test(skin, &f, lx, ly) {
        Hit::Close => LRESULT(H_CLOSE),
        Hit::Min => LRESULT(H_MINBUTTON),
        Hit::Max => LRESULT(H_MAXBUTTON),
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

unsafe fn perform(hwnd: HWND, hit: Hit) {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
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
