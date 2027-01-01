//! Window drop areas: hold Ctrl while you drag a window by its title bar, and
//! drop it into a rectangle the user set up. The areas belong to the whole
//! program and start off.
//!
//! A thread of its own runs a low-level mouse hook, so a slow answer never
//! holds up the bars. The hook only watches the mouse: it finds the window
//! under the pointer, waits until the window really moves with the pointer
//! (so a click in the body of a window does nothing), shows the overlays, and
//! on the release asks the same thread to move the window into the area.
//!
//! The overlays are layered windows that let every click pass through: one
//! dark layer on each screen that holds areas, and one card for each area.
//! A card is a solid accent window with a white border drawn inside it, so it
//! holds no bitmap of the area's size. Only its name, a small picture, is
//! drawn pixel by pixel, in the middle.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Mutex, Once};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetTextExtentPoint32W, InvalidateRect,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, ANTIALIASED_QUALITY,
    BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, HBITMAP, HDC, HGDIOBJ, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
    AC_SRC_ALPHA, AC_SRC_OVER,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{Config, DROP_ZONES_MAX};

/// Messages for the hook thread's own loop.
const MSG_ENABLE: u32 = WM_APP + 1;
const MSG_DISABLE: u32 = WM_APP + 2;
/// Draw the overlay windows again when their areas changed while a drag ran.
const MSG_REBUILD: u32 = WM_APP + 3;

/// How dark the rest of the screen gets while the areas show, 0 to 255.
const DIM_ALPHA: u8 = 78;

/// One area, with its place on the screen in physical pixels and the screen
/// it belongs to.
#[derive(Clone, Debug)]
struct ResolvedZone {
    name: String,
    rect: RECT,
    monitor: RECT,
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static ZONES: Mutex<Vec<ResolvedZone>> = Mutex::new(Vec::new());
static ACCENT: AtomicU32 = AtomicU32::new(0x3D_AE_E9);
static THREAD_ID: AtomicU32 = AtomicU32::new(0);
static THREAD_START: Once = Once::new();

/// What the pointer has done since the left button went down.
#[derive(Default)]
struct Drag {
    /// A window under the pointer when the left button went down with Ctrl
    /// held: its handle, where the pointer was and where the window was.
    pending: Option<(isize, POINT, RECT)>,
    /// True when that window was maximized: Windows restores it as the drag
    /// starts, so its size changes.
    zoomed: bool,
    /// True once the window really moves with the pointer.
    dragging: bool,
    /// The area the pointer is over, if any.
    hover: Option<usize>,
    /// The areas shown for this drag. The drop uses this list, so a config
    /// change mid-drag cannot move the window into another area.
    zones: Vec<ResolvedZone>,
}

/// A DIB section and the memory DC that holds it, for one layered window
/// picture.
struct Layer {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    len: usize,
}

impl Layer {
    fn new(w: i32, h: i32) -> Option<Layer> {
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.0.is_null() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // negative = top-down rows
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0, // BI_RGB
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0)
            {
                Ok(b) => b,
                Err(_) => {
                    let _ = DeleteDC(dc);
                    return None;
                }
            };
            if bits.is_null() {
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            Some(Layer {
                dc,
                bitmap,
                old,
                bits: bits as *mut u32,
                len: (w as usize) * (h as usize),
            })
        }
    }

    /// The picture's pixels, for drawing a new look into the same memory.
    fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.len) }
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

/// How strong a card shows, 0 to 255, in the normal look and in the lit look.
const CARD_ALPHA: u8 = 122;
const CARD_ALPHA_LIT: u8 = 204;

/// One area's overlay card: its accent body with a white border, and a small
/// transparent picture of its name on top. No window holds a bitmap of the
/// area's size.
struct Card {
    body: HWND,
    text: HWND,
    lit: bool,
}

impl Card {
    /// Switch between the normal and the lit look. Only the alpha changes, so
    /// no pixel is drawn again.
    unsafe fn set_lit(&mut self, active: bool) {
        if self.lit == active {
            return;
        }
        self.lit = active;
        let alpha = if active { CARD_ALPHA_LIT } else { CARD_ALPHA };
        let _ = SetLayeredWindowAttributes(self.body, COLORREF(0), alpha, LWA_ALPHA);
    }

    /// Show the card at the top, in its normal look. The body is marked for
    /// paint, which the hook thread's message loop runs right after this.
    unsafe fn show(&mut self) {
        self.set_lit(false);
        show_part(self.body, true);
        show_part(self.text, false);
    }

    /// Move the card above the other cards.
    unsafe fn raise(&self) {
        for hwnd in [self.body, self.text] {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    unsafe fn hide(&self) {
        for hwnd in [self.body, self.text] {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    unsafe fn destroy(self) {
        for hwnd in [self.body, self.text] {
            let _ = DestroyWindow(hwnd);
        }
    }
}

/// The overlay windows of the hook thread.
#[derive(Default)]
struct Panels {
    built: bool,
    /// The areas and the accent color the pictures were drawn for. When they
    /// change, the pictures are drawn again.
    key: String,
    dims: Vec<(RECT, HWND)>,
    cards: Vec<Card>,
}

thread_local! {
    /// The mouse hook, once the thread installed it.
    static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    static DRAG: RefCell<Drag> = RefCell::new(Drag::default());
    static PANELS: RefCell<Panels> = RefCell::new(Panels::default());
}

/// Take the config: work out where each area sits on the screens, then turn
/// the hook on or off. Runs on the bar's thread.
pub fn apply(cfg: &Config, accent: (u8, u8, u8)) {
    let mut resolved: Vec<ResolvedZone> = Vec::new();
    let count = crate::monitor_count().max(1) as usize;
    for z in cfg.drop_zones.zones.iter().take(DROP_ZONES_MAX) {
        // The config counts screens from 1, like the bar's monitor option.
        let screen = z.screen.saturating_sub(1).min(count - 1);
        let free = crate::screen_free_rect(screen);
        let fw = (free.right - free.left).max(1);
        let fh = (free.bottom - free.top).max(1);
        let left = free.left + (z.x * fw as f64).round() as i32;
        let top = free.top + (z.y * fh as f64).round() as i32;
        let right = free.left + ((z.x + z.w) * fw as f64).round() as i32;
        let bottom = free.top + ((z.y + z.h) * fh as f64).round() as i32;
        let left = left.clamp(free.left, (free.right - 1).max(free.left));
        let top = top.clamp(free.top, (free.bottom - 1).max(free.top));
        let right = right.clamp(left + 1, free.right.max(left + 1));
        let bottom = bottom.clamp(top + 1, free.bottom.max(top + 1));
        resolved.push(ResolvedZone {
            name: z.name.clone(),
            rect: RECT {
                left,
                top,
                right,
                bottom,
            },
            monitor: crate::monitor_rect_at(screen).unwrap_or(free),
        });
    }
    let on = cfg.drop_zones.enabled && !resolved.is_empty();
    *ZONES.lock().unwrap_or_else(|e| e.into_inner()) = resolved;
    let (r, g, b) = accent;
    ACCENT.store(
        (r as u32) | ((g as u32) << 8) | ((b as u32) << 16),
        Ordering::SeqCst,
    );
    ENABLED.store(on, Ordering::SeqCst);
    // Off and never used: leave the mouse alone and start no thread.
    if !on && THREAD_ID.load(Ordering::SeqCst) == 0 {
        return;
    }
    start_thread();
    post(if on { MSG_ENABLE } else { MSG_DISABLE });
}

/// Turn the hook off and remove the overlays, for a clean exit.
pub fn shutdown() {
    ENABLED.store(false, Ordering::SeqCst);
    post(MSG_DISABLE);
}

/// Start the hook thread once. It makes its message queue before it says its
/// thread id, so the first message cannot get lost.
fn start_thread() {
    THREAD_START.call_once(|| {
        let (tx, rx) = mpsc::channel::<u32>();
        let spawned = std::thread::Builder::new()
            .name("drop-zones".into())
            .spawn(move || run(tx));
        if let Err(e) = spawned {
            crate::warn!("drop areas: could not start the mouse thread: {e}");
            return;
        }
        if let Ok(id) = rx.recv() {
            THREAD_ID.store(id, Ordering::SeqCst);
        }
    });
}

/// Send a message to the hook thread.
fn post(msg: u32) {
    let id = THREAD_ID.load(Ordering::SeqCst);
    if id == 0 {
        return;
    }
    unsafe {
        let _ = PostThreadMessageW(id, msg, WPARAM(0), LPARAM(0));
    }
}

fn run(ready: mpsc::Sender<u32>) {
    unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let _ = ready.send(GetCurrentThreadId());
        loop {
            let got = GetMessageW(&mut msg, None, 0, 0);
            // 0 means quit; -1 means an error. Either way, stop.
            if got.0 == 0 || got.0 == -1 {
                break;
            }
            match msg.message {
                MSG_ENABLE => {
                    enable_hook();
                    // Draw the area cards now, not inside the mouse hook: a big
                    // picture must never make the hook slow. A drag keeps the
                    // windows it started with, and rebuilds after it ends.
                    if !DRAG.with(|d| d.borrow().dragging) {
                        let _ = ensure_panels();
                    }
                }
                MSG_DISABLE => {
                    disable_hook();
                    reset_and_destroy();
                }
                MSG_REBUILD => {
                    if ENABLED.load(Ordering::SeqCst) && !DRAG.with(|d| d.borrow().dragging) {
                        let _ = ensure_panels();
                    }
                }
                // Window messages, such as the paints that draw the dark
                // layers and the card bodies.
                _ => {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

fn enable_hook() {
    if !ENABLED.load(Ordering::SeqCst) {
        return;
    }
    HOOK.with(|slot| {
        if slot.get().is_some() {
            return;
        }
        match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0) } {
            Ok(hook) => slot.set(Some(hook)),
            Err(e) => crate::warn!("drop areas: could not watch the mouse: {e}"),
        }
    });
}

fn disable_hook() {
    HOOK.with(|slot| {
        if let Some(hook) = slot.take() {
            unsafe {
                let _ = UnhookWindowsHookEx(hook);
            }
        }
    });
}

fn reset_and_destroy() {
    DRAG.with(|d| *d.borrow_mut() = Drag::default());
    PANELS.with(|p| {
        let mut p = p.borrow_mut();
        for (_, hwnd) in p.dims.drain(..) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        for card in p.cards.drain(..) {
            unsafe {
                card.destroy();
            }
        }
        p.built = false;
    });
}

/// Move the window into its area on a worker thread, so the mouse hook
/// thread never waits. A short wait lets the window finish its own drag
/// first, so the move to the area is the last word on where the window sits.
fn start_drop(raw: isize, rect: RECT) {
    let spawned = std::thread::Builder::new()
        .name("drop-move".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            move_window(raw, rect);
        });
    if let Err(e) = spawned {
        crate::warn!("drop areas: could not start the drop: {e}");
    }
}

/// Move the window into its area. A maximized window comes back to its
/// normal size first.
fn move_window(raw: isize, rect: RECT) {
    let hwnd = HWND(raw as *mut c_void);
    unsafe {
        if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

// ------------------------------------------------------------- the hook ----

fn ctrl_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

fn left_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

/// The top-level window under a screen point that a user could drag by its
/// title bar. Our own windows, the desktop and the taskbar are left out.
unsafe fn window_under(pt: POINT) -> Option<HWND> {
    let hit = WindowFromPoint(pt);
    if hit.0.is_null() {
        return None;
    }
    let hwnd = GetAncestor(hit, GA_ROOT);
    if hwnd.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == GetCurrentProcessId() {
        return None;
    }
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return None;
    }
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    let caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
    let frame = (style & WS_THICKFRAME.0) == WS_THICKFRAME.0;
    if !caption && !frame {
        return None;
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if (ex & WS_EX_TOOLWINDOW.0) != 0 {
        return None;
    }
    let mut name = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut name);
    let class = String::from_utf16_lossy(&name[..len.max(0) as usize]);
    if ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"]
        .iter()
        .any(|c| class.eq_ignore_ascii_case(c))
    {
        return None;
    }
    Some(hwnd)
}

/// The area under a screen point. When areas overlap, the smallest one wins.
/// Of two areas the same size, the one added last wins: its card sits on top.
fn pick_zone(zones: &[ResolvedZone], pt: POINT) -> Option<usize> {
    zones
        .iter()
        .enumerate()
        .filter(|(_, z)| {
            pt.x >= z.rect.left && pt.x < z.rect.right && pt.y >= z.rect.top && pt.y < z.rect.bottom
        })
        .min_by_key(|(i, z)| {
            (
                (z.rect.right - z.rect.left) as i64 * (z.rect.bottom - z.rect.top) as i64,
                std::cmp::Reverse(*i),
            )
        })
        .map(|(i, _)| i)
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && ENABLED.load(Ordering::SeqCst) {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let pt = info.pt;
        match wparam.0 as u32 {
            WM_LBUTTONDOWN => begin(pt),
            WM_MOUSEMOVE => {
                if left_down() {
                    track(pt);
                }
            }
            WM_LBUTTONUP => {
                if let Some((raw, rect)) = finish(pt) {
                    start_drop(raw, rect);
                }
            }
            WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_CANCELMODE => cancel(),
            _ => {}
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// The left button went down. With Ctrl held, remember the window under the
/// pointer; it counts only if the window then moves with the pointer.
unsafe fn begin(pt: POINT) {
    if !ctrl_down() {
        return;
    }
    let _ = DRAG.with(|d| d.borrow_mut().pending.take());
    set_pending(pt);
}

unsafe fn set_pending(pt: POINT) {
    let Some(hwnd) = window_under(pt) else {
        return;
    };
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() {
        return;
    }
    let zoomed = IsZoomed(hwnd).as_bool();
    DRAG.with(|d| {
        *d.borrow_mut() = Drag {
            pending: Some((hwnd.0 as isize, pt, rect)),
            zoomed,
            dragging: false,
            hover: None,
            zones: Vec::new(),
        };
    });
}

/// The pointer moved with the left button down. Once the window follows the
/// pointer, show the areas; then light the area under the pointer.
unsafe fn track(pt: POINT) {
    if !ctrl_down() {
        cancel();
        return;
    }
    let (pending, zoomed, dragging, was_hover) = DRAG.with(|d| {
        let d = d.borrow();
        (d.pending, d.zoomed, d.dragging, d.hover)
    });
    let Some((raw, start_pt, start_rect)) = pending else {
        return;
    };
    if dragging {
        let hover = DRAG.with(|d| pick_zone(&d.borrow().zones, pt));
        if hover != was_hover {
            set_hover(was_hover, hover);
            DRAG.with(|d| d.borrow_mut().hover = hover);
        }
        return;
    }
    let dx = pt.x - start_pt.x;
    let dy = pt.y - start_pt.y;
    if dx.abs() < 6 && dy.abs() < 6 {
        return;
    }
    let hwnd = HWND(raw as *mut c_void);
    if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
        cancel();
        return;
    }
    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_err() {
        return;
    }
    // A normal window moves with the pointer and keeps its size. A maximized
    // window is restored by the drag first, so its size changes and only the
    // restore tells that the drag began.
    let moving = if zoomed {
        !IsZoomed(hwnd).as_bool() && rc != start_rect
    } else {
        let same_size = (rc.right - rc.left) == (start_rect.right - start_rect.left)
            && (rc.bottom - rc.top) == (start_rect.bottom - start_rect.top);
        let follows = (rc.left - start_rect.left - dx).abs() <= 3
            && (rc.top - start_rect.top - dy).abs() <= 3;
        same_size && follows
    };
    if !moving {
        return;
    }
    if !show_panels() {
        cancel();
        return;
    }
    let shown = ZONES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let hover = pick_zone(&shown, pt);
    if hover.is_some() {
        set_hover(None, hover);
    }
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        d.dragging = true;
        d.hover = hover;
        d.zones = shown;
    });
}

/// The left button came up. If the pointer is over an area, return the window
/// and the rectangle to fit it into.
unsafe fn finish(pt: POINT) -> Option<(isize, RECT)> {
    let (pending, dragging, zones) = DRAG.with(|d| {
        let mut d = d.borrow_mut();
        let state = (d.pending.take(), d.dragging, std::mem::take(&mut d.zones));
        d.dragging = false;
        d.hover = None;
        state
    });
    let (raw, _, _) = pending?;
    if !dragging {
        return None;
    }
    hide_panels();
    // Build again if the areas changed while the drag ran.
    post(MSG_REBUILD);
    let index = pick_zone(&zones, pt)?;
    let zone = zones.get(index)?;
    Some((raw, zone.rect))
}

/// Ctrl was let go, or another button went down: stop watching and take the
/// areas away.
fn cancel() {
    let (dragging, hover) = DRAG.with(|d| {
        let mut d = d.borrow_mut();
        let state = (d.dragging, d.hover);
        *d = Drag::default();
        state
    });
    if dragging || hover.is_some() {
        hide_panels();
        post(MSG_REBUILD);
    }
}

// --------------------------------------------------------- the overlays ----

unsafe fn register_classes() {
    let Ok(hinstance) = GetModuleHandleW(None) else {
        return;
    };
    let dim = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(dim_proc),
        hInstance: hinstance.into(),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        hbrBackground: CreateSolidBrush(COLORREF(0)),
        lpszClassName: w!("DesktailorDropDim"),
        ..Default::default()
    };
    let _ = RegisterClassExW(&dim);
    let card = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(card_proc),
        hInstance: hinstance.into(),
        lpszClassName: w!("DesktailorDropCard"),
        ..Default::default()
    };
    let _ = RegisterClassExW(&card);
    let text = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(text_proc),
        hInstance: hinstance.into(),
        lpszClassName: w!("DesktailorDropText"),
        ..Default::default()
    };
    let _ = RegisterClassExW(&text);
}

/// A card's body: the accent color kept in GWLP_USERDATA, with a white
/// border inside the edge of the card.
unsafe extern "system" fn card_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let color = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32;
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            paint_card(hdc, &rc, dpi, color);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Paint a card: an accent fill with a white border inside it.
unsafe fn paint_card(hdc: HDC, rc: &RECT, dpi: i32, color: u32) {
    let w = rc.right.max(1);
    let h = rc.bottom.max(1);
    let border = scale(dpi, 2).min(w / 2).min(h / 2);
    let fill = CreateSolidBrush(COLORREF(color));
    FillRect(hdc, rc, fill);
    let _ = DeleteObject(HGDIOBJ(fill.0));
    let white = CreateSolidBrush(COLORREF(0x00FF_FFFF));
    let strips = [
        RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: border,
        },
        RECT {
            left: 0,
            top: h - border,
            right: w,
            bottom: h,
        },
        RECT {
            left: 0,
            top: 0,
            right: border,
            bottom: h,
        },
        RECT {
            left: w - border,
            top: 0,
            right: w,
            bottom: h,
        },
    ];
    for strip in &strips {
        FillRect(hdc, strip, white);
    }
    let _ = DeleteObject(HGDIOBJ(white.0));
}

/// Text windows get their pixels from UpdateLayeredWindow, not from paints.
unsafe extern "system" fn text_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn make_dim(rect: RECT) -> Option<HWND> {
    let hinstance = GetModuleHandleW(None).ok()?;
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
        w!("DesktailorDropDim"),
        w!(""),
        WS_POPUP,
        rect.left,
        rect.top,
        (rect.right - rect.left).max(1),
        (rect.bottom - rect.top).max(1),
        None,
        None,
        hinstance,
        None,
    )
    .ok()?;
    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), DIM_ALPHA, LWA_ALPHA);
    Some(hwnd)
}

/// One hidden layered window of a card, with a solid fill color.
unsafe fn make_part(class: PCWSTR, rect: RECT, color: u32) -> Option<HWND> {
    let hinstance = GetModuleHandleW(None).ok()?;
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
        class,
        w!(""),
        WS_POPUP,
        rect.left,
        rect.top,
        (rect.right - rect.left).max(1),
        (rect.bottom - rect.top).max(1),
        None,
        None,
        hinstance,
        None,
    )
    .ok()?;
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, color as isize);
    Some(hwnd)
}

/// Ask Windows 11 to round the card's corners and drop the window border.
/// Older Windows has no such call, so the card stays square there.
unsafe fn round_corners(hwnd: HWND) {
    let round = windows::Win32::Graphics::Dwm::DWMWCP_ROUND;
    let pref = &round as *const _ as *const std::ffi::c_void;
    let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
        hwnd,
        windows::Win32::Graphics::Dwm::DWMWA_WINDOW_CORNER_PREFERENCE,
        pref,
        std::mem::size_of::<windows::Win32::Graphics::Dwm::DWM_WINDOW_CORNER_PREFERENCE>() as u32,
    );
    let none: u32 = 0xFFFF_FFFE;
    let none_pref = &none as *const u32 as *const std::ffi::c_void;
    let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
        hwnd,
        windows::Win32::Graphics::Dwm::DWMWA_BORDER_COLOR,
        none_pref,
        std::mem::size_of::<u32>() as u32,
    );
}

/// Show one part of a card at the top. The body is invalidated, so the
/// message loop paints it; the text keeps the picture it was given.
unsafe fn show_part(hwnd: HWND, paint: bool) {
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    let _ = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
    );
    if paint {
        let _ = InvalidateRect(hwnd, None, BOOL(0));
    }
}

/// Make one area's card: its body and its name. Returns None when any window
/// cannot be made.
unsafe fn make_card(zone: &ResolvedZone, accent: u32) -> Option<Card> {
    let rect = zone.rect;
    let body = make_part(w!("DesktailorDropCard"), rect, accent)?;
    let dpi = GetDpiForWindow(body).max(96) as i32;
    let text = match make_text(rect, dpi, &zone.name) {
        Some(hwnd) => hwnd,
        None => {
            let _ = DestroyWindow(body);
            return None;
        }
    };
    let _ = SetLayeredWindowAttributes(body, COLORREF(0), CARD_ALPHA, LWA_ALPHA);
    round_corners(body);
    Some(Card {
        body,
        text,
        lit: false,
    })
}

/// Make the small transparent window that holds a card's name, centered in
/// the card. The picture is handed to the window and then freed.
unsafe fn make_text(rect: RECT, dpi: i32, name: &str) -> Option<HWND> {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let pad = scale(dpi, 12);
    let max_w = (w - pad * 2).max(1);
    let px = scale(dpi, 17).min((h - pad * 2).max(1));
    let (mw, mh, mask) = text_mask(name, px, max_w)?;
    let mut layer = Layer::new(mw, mh)?;
    {
        let pixels = layer.pixels();
        for (i, &cov) in mask.iter().enumerate() {
            // White, premultiplied, at the same strength as before.
            let a = (cov as f32 / 255.0 * 0.94 * 255.0).round().min(255.0) as u32;
            pixels[i] = (a << 24) | (a << 16) | (a << 8) | a;
        }
    }
    let text_rect = RECT {
        left: rect.left + (w - mw) / 2,
        top: rect.top + (h - mh) / 2,
        right: rect.left + (w - mw) / 2 + mw,
        bottom: rect.top + (h - mh) / 2 + mh,
    };
    let hwnd = make_part(w!("DesktailorDropText"), text_rect, 0)?;
    present(&layer, text_rect, hwnd);
    Some(hwnd)
}

/// The pixel size of a value at a screen's DPI: 96 dpi is 1 to 1.
fn scale(dpi: i32, v: i32) -> i32 {
    (v * dpi / 96).max(1)
}

unsafe extern "system" fn dim_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let brush = CreateSolidBrush(COLORREF(0));
            FillRect(hdc, &rc, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Draw the area cards when the areas or the accent color changed since the
/// last draw. Returns false when no overlay could be made.
unsafe fn ensure_panels() -> bool {
    let zones = ZONES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if zones.is_empty() {
        return false;
    }
    let accent = ACCENT.load(Ordering::SeqCst);
    let key = format!("{accent:x}|{zones:?}");
    let accent = (
        (accent & 0xff) as u8,
        ((accent >> 8) & 0xff) as u8,
        ((accent >> 16) & 0xff) as u8,
    );
    let ready = PANELS.with(|p| {
        let mut p = p.borrow_mut();
        if p.built && p.key == key {
            return !p.cards.is_empty();
        }
        // The areas changed: drop the old windows and draw them again.
        for (_, hwnd) in p.dims.drain(..) {
            let _ = DestroyWindow(hwnd);
        }
        for card in p.cards.drain(..) {
            card.destroy();
        }
        p.built = false;
        register_classes();
        // One dark layer for each screen that holds an area.
        let mut dims: Vec<(RECT, HWND)> = Vec::new();
        for zone in &zones {
            if dims.iter().any(|(r, _)| *r == zone.monitor) {
                continue;
            }
            if let Some(hwnd) = make_dim(zone.monitor) {
                dims.push((zone.monitor, hwnd));
            }
        }
        // One card for each area: an accent body with a white border, and a
        // small picture of the name. No bitmap of the area's size is kept.
        let color = (accent.0 as u32) | ((accent.1 as u32) << 8) | ((accent.2 as u32) << 16);
        let mut cards: Vec<Card> = Vec::new();
        for zone in &zones {
            if let Some(card) = make_card(zone, color) {
                cards.push(card);
            }
        }
        p.dims = dims;
        p.cards = cards;
        p.key = key;
        p.built = true;
        !p.cards.is_empty()
    });
    ready
}

/// Show the areas of the screens that have some. Returns false when no
/// overlay could be made.
fn show_panels() -> bool {
    if !unsafe { ensure_panels() } {
        return false;
    }
    PANELS.with(|p| {
        let mut p = p.borrow_mut();
        unsafe {
            // The dark layer first, then the cards above it.
            for (rect, hwnd) in &p.dims {
                let _ = SetWindowPos(
                    *hwnd,
                    HWND_TOPMOST,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(*hwnd, SW_SHOWNOACTIVATE);
                let _ = InvalidateRect(*hwnd, None, BOOL(1));
            }
            for card in &mut p.cards {
                // A card that was lit when the last drag ended goes back to
                // its normal look.
                card.show();
            }
        }
    });
    true
}

/// Hand one picture to a card window and show it where the card sits.
unsafe fn present(layer: &Layer, rect: RECT, hwnd: HWND) {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let screen = GetDC(None);
    let size = SIZE { cx: w, cy: h };
    let dst = POINT {
        x: rect.left,
        y: rect.top,
    };
    let src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = UpdateLayeredWindow(
        hwnd,
        screen,
        Some(&dst),
        Some(&size),
        layer.dc,
        Some(&src),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );
    let _ = ReleaseDC(None, screen);
}

/// Light one area's card and put it above the others, or put the old one
/// back to its normal look.
fn set_hover(old: Option<usize>, new: Option<usize>) {
    PANELS.with(|p| {
        let mut p = p.borrow_mut();
        unsafe {
            if let Some(i) = old {
                if let Some(card) = p.cards.get_mut(i) {
                    card.set_lit(false);
                }
            }
            if let Some(i) = new {
                if let Some(card) = p.cards.get_mut(i) {
                    card.set_lit(true);
                    card.raise();
                }
            }
        }
    });
}

fn hide_panels() {
    PANELS.with(|p| {
        let p = p.borrow();
        unsafe {
            for card in &p.cards {
                card.hide();
            }
            for (_, hwnd) in &p.dims {
                let _ = ShowWindow(*hwnd, SW_HIDE);
            }
        }
    });
}

// ------------------------------------------------------------ the cards ----

/// Draw one line of text into a white-on-black mask and return how much each
/// pixel is covered, 0 to 255. The mask is no wider than the text needs, cut
/// to `max_w` with an ellipsis, so it stays a small picture. GDI draws the
/// glyphs with their own smoothing, so the name stays readable on a clear
/// card.
unsafe fn text_mask(text: &str, px: i32, max_w: i32) -> Option<(i32, i32, Vec<u8>)> {
    if text.is_empty() || px <= 0 || max_w <= 0 {
        return None;
    }
    let cap = max_w.clamp(1, 1024);
    let th = (px * 3 / 2).max(1);
    let dc = CreateCompatibleDC(None);
    if dc.0.is_null() {
        return None;
    }
    let font = CreateFontW(
        -px,
        0,
        0,
        0,
        600,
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
    let old_font = SelectObject(dc, font);
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    // Measure the line first, so the picture is only as wide as it is.
    let mut ext = SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &wide, &mut ext);
    let tw = (ext.cx + 4).clamp(1, cap);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: tw,
            biHeight: -th,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let bmp = match CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
        Ok(b) if !bits.is_null() => b,
        _ => {
            let _ = SelectObject(dc, old_font);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteDC(dc);
            return None;
        }
    };
    std::ptr::write_bytes(bits as *mut u8, 0, (tw as usize) * (th as usize) * 4);
    let old = SelectObject(dc, bmp);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, COLORREF(0x00FF_FFFF));
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: tw,
        bottom: th,
    };
    DrawTextW(
        dc,
        &mut wide,
        &mut rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    // Read the coverage. The draw leaves the red channel set to the amount.
    let pixels = std::slice::from_raw_parts(bits as *const u32, (tw as usize) * (th as usize));
    let mask: Vec<u8> = pixels
        .iter()
        .map(|p| (((p >> 16) & 0xff) | ((p >> 8) & 0xff) | (p & 0xff)) as u8)
        .collect();
    let _ = SelectObject(dc, old_font);
    let _ = DeleteObject(HGDIOBJ(font.0));
    let _ = SelectObject(dc, old);
    let _ = DeleteObject(HGDIOBJ(bmp.0));
    let _ = DeleteDC(dc);
    Some((tw, th, mask))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(l: i32, t: i32, r: i32, b: i32) -> ResolvedZone {
        ResolvedZone {
            name: String::from("Area"),
            rect: RECT {
                left: l,
                top: t,
                right: r,
                bottom: b,
            },
            monitor: RECT {
                left: 0,
                top: 0,
                right: 1000,
                bottom: 1000,
            },
        }
    }

    #[test]
    fn the_smallest_area_wins_and_the_last_of_equal_areas() {
        let zones = vec![
            zone(0, 0, 1000, 1000),
            zone(100, 100, 300, 300),
            zone(100, 100, 300, 300),
        ];
        let at = |x, y| POINT { x, y };
        assert_eq!(pick_zone(&zones, at(50, 50)), Some(0));
        assert_eq!(pick_zone(&zones, at(200, 200)), Some(2));
        assert_eq!(pick_zone(&zones, at(500, 500)), Some(0));
        assert_eq!(pick_zone(&zones, at(2000, 2000)), None);
    }

    /// The card shows over the dark layer, with its fill and border visible.
    /// Ignored: it shows a small card on the screen for a moment. Run it by
    /// name after a change to the overlay windows.
    #[test]
    #[ignore = "shows a small card on screen"]
    fn card_shows_over_the_dark_layer() {
        use windows::Win32::Graphics::Gdi::{GetPixel, ReleaseDC};
        use windows::Win32::UI::HiDpi::{
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        let rgb = |c: u32| -> [i32; 3] {
            [
                (c & 0xff) as i32,
                ((c >> 8) & 0xff) as i32,
                ((c >> 16) & 0xff) as i32,
            ]
        };
        let blend = |c: (i32, i32, i32), bg: [i32; 3], a: u32| -> [i32; 3] {
            let cs = [c.0, c.1, c.2];
            let mut out = [0i32; 3];
            for i in 0..3 {
                out[i] = (cs[i] * a as i32 + bg[i] * (255 - a as i32) + 127) / 255;
            }
            out
        };
        let near = |a: u32, want: [i32; 3]| -> bool {
            let got = [
                (a & 0xff) as i32,
                ((a >> 8) & 0xff) as i32,
                ((a >> 16) & 0xff) as i32,
            ];
            (0..3).all(|i| (got[i] - want[i]).abs() <= 2)
        };
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            register_classes();
            let rect = RECT {
                left: 200,
                top: 200,
                right: 360,
                bottom: 290,
            };
            let zone = ResolvedZone {
                name: String::from("Test"),
                rect,
                monitor: RECT {
                    left: 0,
                    top: 0,
                    right: 1000,
                    bottom: 1000,
                },
            };
            let screen = GetDC(None);
            let before_fill = GetPixel(screen, 240, 230);
            let before_border = GetPixel(screen, 201, 245);
            let before_out = GetPixel(screen, 100, 100);
            // The dark layer first, as the hook thread makes it.
            let dim = make_dim(RECT {
                left: 0,
                top: 0,
                right: 2000,
                bottom: 1200,
            })
            .expect("dim");
            let _ = SetWindowPos(
                dim,
                HWND_TOPMOST,
                0,
                0,
                2000,
                1200,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(dim, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(dim, None, BOOL(1));
            // Then the card, as the first drag shows it.
            let mut card = make_card(&zone, 0x00E9AE3D).expect("card");
            card.show();
            std::thread::sleep(std::time::Duration::from_millis(200));
            // Pump the thread's message queue, as the hook thread does.
            let mut msg = MSG::default();
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
            while std::time::Instant::now() < deadline {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let fill = GetPixel(screen, 240, 230);
            let border = GetPixel(screen, 201, 245);
            let out = GetPixel(screen, 100, 100);
            let _ = ReleaseDC(None, screen);
            card.hide();
            card.destroy();
            let _ = DestroyWindow(dim);
            // The dark layer darkens the rest of the screen.
            assert!(near(out.0, blend((0, 0, 0), rgb(before_out.0), DIM_ALPHA as u32)));
            // The card sits above it: accent fill and white border.
            let bg_fill = blend((0, 0, 0), rgb(before_fill.0), DIM_ALPHA as u32);
            let bg_border = blend((0, 0, 0), rgb(before_border.0), DIM_ALPHA as u32);
            let want_fill = blend((0x3D, 0xAE, 0xE9), bg_fill, CARD_ALPHA as u32);
            let want_border = blend((255, 255, 255), bg_border, CARD_ALPHA as u32);
            assert!(near(fill.0, want_fill), "the accent fill shows over the dark layer");
            assert!(near(border.0, want_border), "the white border shows over the dark layer");
        }
    }

    #[test]
    fn a_card_has_a_fill_and_a_white_border() {
        unsafe {
            let w = 200;
            let h = 100;
            let dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0)
                .expect("a DIB");
            let old = SelectObject(dc, bmp);
            let rc = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            paint_card(dc, &rc, 96, 0x00E9AE3D);
            let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
            // A DIB pixel reads as 0x00RRGGBB.
            assert_eq!(px[(50 * w + 100) as usize], 0x003DAEE9, "the middle fills");
            assert_eq!(px[0], 0x00FF_FFFF, "the border is white");
            assert_eq!(px[(50 * w + 1) as usize], 0x00FF_FFFF, "the side border is white");
            let _ = SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(dc);
        }
    }

    #[test]
    fn the_name_draws_in_a_small_mask() {
        let (w, h, mask) = unsafe { text_mask("Left wide", 17, 300) }.expect("the mask");
        assert!(w > 0 && w < 300, "the mask is only as wide as the name");
        assert_eq!(mask.len(), (w * h) as usize);
        assert!(mask.iter().any(|&c| c > 0), "the name draws");
        // A long name is cut to the room it has.
        let (w2, _, mask2) = unsafe { text_mask("A very long area name that will not fit", 17, 60) }
            .expect("the mask");
        assert_eq!(w2, 60);
        assert!(mask2.iter().any(|&c| c > 0), "the cut name draws");
    }

    #[test]
    fn a_lit_card_is_stronger_than_a_normal_one() {
        assert!(CARD_ALPHA_LIT > CARD_ALPHA);
    }
}
