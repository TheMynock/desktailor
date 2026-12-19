//! Glue between our Win32 appbar window and Slint.
//!
//! We never let Slint create a window. Instead:
//!  * Slint renders into a CPU pixel buffer (software renderer),
//!  * we blit that buffer into our window on WM_PAINT,
//!  * we forward mouse messages to Slint as pointer events,
//!  * a Win32 timer wakes us when Slint needs to run timers/animations, so the
//!    process sleeps completely when nothing is happening.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{Color, ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, VecModel};
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    EndPaint, GetDC, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, PAINTSTRUCT,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, KillTimer, LoadCursorW, PostMessageW, SetCursor, SetTimer, UpdateLayeredWindow,
    IDC_ARROW, IDC_SIZENS, IDC_SIZEWE, ULW_ALPHA, WM_APP,
};

use crate::config::{self, BarCfg};
use crate::layout::{self, Metrics};
use crate::modules::{self, Module};
use crate::ui::{ModuleSlot, PanelTheme, PanelWindow};

/// Win32 timer id used to wake Slint.
pub const TIMER_SLINT: usize = 3;

/// Posted to the panel window to make the host run `pump()` (used by OS hooks
/// in modules, which fire outside Slint's own timers).
pub const WM_PUMP: u32 = WM_APP + 3;
/// Posted to the panel window when a module needs the bar laid out again
/// (its content grew or shrank).
pub const WM_RELAYOUT: u32 = WM_APP + 4;

static PUMP_PENDING: AtomicBool = AtomicBool::new(false);
static ULW_LOGGED: AtomicBool = AtomicBool::new(false);
static RELAYOUT_PENDING: AtomicBool = AtomicBool::new(false);
/// The pointer shape a module wants over the bar: 0 arrow, 1 left-right
/// resize, 2 up-down resize.
static CURSOR_KIND: AtomicU8 = AtomicU8::new(0);

/// Change the pointer shape over the bar.
pub fn set_cursor_kind(kind: u8) {
    if CURSOR_KIND.swap(kind, Ordering::Relaxed) != kind {
        put_cursor();
    }
}

/// Put the cursor a module asked for in place.
fn put_cursor() {
    let id = match CURSOR_KIND.load(Ordering::Relaxed) {
        1 => IDC_SIZEWE,
        2 => IDC_SIZENS,
        _ => IDC_ARROW,
    };
    unsafe {
        if let Ok(cursor) = LoadCursorW(None, id) {
            SetCursor(cursor);
        }
    }
}

/// For WM_SETCURSOR: keep a module's cursor over the bar. Windows sends this
/// message on each move and would put the arrow back otherwise. Returns true
/// when a module wants its own shape.
pub fn keep_cursor() -> bool {
    if CURSOR_KIND.load(Ordering::Relaxed) == 0 {
        return false;
    }
    put_cursor();
    true
}

/// The active bar's window, for anything that needs an owner window.
pub fn panel_hwnd() -> HWND {
    crate::bar_hwnd(crate::active_bar())
}

/// A point in the bar's pixels, as a point on the screen.
pub fn to_screen(x: i32, y: i32) -> (i32, i32) {
    let mut p = windows::Win32::Foundation::POINT { x, y };
    let ok = unsafe { ClientToScreen(panel_hwnd(), &mut p) };
    if ok.as_bool() {
        (p.x, p.y)
    } else {
        (x, y)
    }
}

/// Ask the UI thread to run `pump()` soon. Safe to call often: wake-ups are
/// coalesced into one pending message.
pub fn request_pump() {
    if PUMP_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    // Every bar has its own modules, so every bar must pump. A wake-up sent to
    // one bar only left the other bars' modules waiting (the tray showed the
    // first few icons and never drew the rest).
    let mut posted = false;
    for hwnd in crate::bar_windows() {
        if !hwnd.0.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_PUMP, WPARAM(0), LPARAM(0));
            }
            posted = true;
        }
    }
    if !posted {
        // No bar yet: let the next call try again.
        PUMP_PENDING.store(false, Ordering::SeqCst);
    }
}

/// Ask for a new layout soon, because a module's content changed size.
/// Safe to call often: requests are coalesced into one pending message.
pub fn request_relayout() {
    if RELAYOUT_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    // A module that grew sits on one bar, but send it to every bar: the
    // request may come from a bar that is not the active one.
    let mut posted = false;
    for hwnd in crate::bar_windows() {
        if !hwnd.0.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_RELAYOUT, WPARAM(0), LPARAM(0));
            }
            posted = true;
        }
    }
    if !posted {
        RELAYOUT_PENDING.store(false, Ordering::SeqCst);
    }
}

thread_local! {
    /// One Slint window per component window, in creation order:
    /// 0 = the panel, 1 = the launcher popup.
    static ADAPTERS: RefCell<Vec<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(Vec::new()) };
}

/// The Slint window that belongs to the `index`-th created component window.
pub fn adapter(index: usize) -> Option<Rc<MinimalSoftwareWindow>> {
    ADAPTERS.with(|a| a.borrow().get(index).cloned())
}

/// How many component windows exist now. A window that is about to be made
/// takes this number, whatever the order of creation.
pub fn adapter_count() -> usize {
    ADAPTERS.with(|a| a.borrow().len())
}

/// The Slint platform is made once, for every bar.
fn init_platform() -> Result<(), String> {
    static FIRST: std::sync::Once = std::sync::Once::new();
    let mut result = Ok(());
    FIRST.call_once(|| {
        if let Err(e) = slint::platform::set_platform(Box::new(PanelPlatform)) {
            result = Err(format!("could not register Slint platform: {e:?}"));
        }
    });
    result
}

struct PanelPlatform;

impl Platform for PanelPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        ADAPTERS.with(|a| a.borrow_mut().push(window.clone()));
        Ok(window)
    }
}

pub struct Host {
    hwnd: HWND,
    /// Which bar this window shows, in config order.
    index: usize,
    window: Rc<MinimalSoftwareWindow>,
    ui: PanelWindow,
    cfg: RefCell<BarCfg>,
    modules: RefCell<Vec<Box<dyn Module>>>,
    size: Cell<(i32, i32)>,
    dpi: Cell<i32>,
    /// Slint's output (RGBA, premultiplied).
    buffer: RefCell<Vec<PremultipliedRgbaColor>>,
    /// Same pixels converted to Windows' BGRA order, ready to blit.
    dib: RefCell<Vec<u32>>,
    /// The bitmap the window shows, made once per window size.
    mem: RefCell<Option<MemDib>>,
    /// The length of the last logged layout, so a log line is written when the
    /// layout changes size, not on every redraw.
    logged_len: Cell<i32>,
}

/// A DIB section and the memory DC that holds it, for the layered window. The
/// window shows the pixels with their own alpha, so a partly clear bar and its
/// rounded corners show the desktop.
struct MemDib {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut std::ffi::c_void,
    size: (i32, i32),
}

impl MemDib {
    fn new(w: i32, h: i32) -> Option<MemDib> {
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
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap =
                match CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) {
                    Ok(b) => b,
                    Err(_) => {
                        let _ = DeleteDC(dc);
                        return None;
                    }
                };
            let old = SelectObject(dc, bitmap);
            Some(MemDib {
                dc,
                bitmap,
                old,
                bits,
                size: (w, h),
            })
        }
    }
}

impl Drop for MemDib {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

impl Host {
    pub fn new(hwnd: HWND, index: usize) -> Result<Rc<Host>, String> {
        init_platform()?;
        // The window this component makes takes the next adapter, whatever
        // the other windows did before it.
        let at = adapter_count();
        let ui = PanelWindow::new().map_err(|e| format!("could not create UI: {e:?}"))?;
        ui.show().map_err(|e| format!("could not show UI: {e:?}"))?;
        let window = adapter(at).ok_or_else(|| "Slint created no window".to_string())?;

        Ok(Rc::new(Host {
            hwnd,
            index,
            window,
            ui,
            cfg: RefCell::new(BarCfg::default()),
            modules: RefCell::new(Vec::new()),
            size: Cell::new((0, 0)),
            dpi: Cell::new(96),
            buffer: RefCell::new(Vec::new()),
            dib: RefCell::new(Vec::new()),
            mem: RefCell::new(None),
            logged_len: Cell::new(-1),
        }))
    }

    /// True when this bar's layout holds a module of that kind.
    pub fn shows(&self, kind: &str) -> bool {
        self.cfg.borrow().shows(kind)
    }

    /// Open or close the launcher, as its own button does.
    pub fn toggle_launcher(&self) {
        self.ui.global::<crate::ui::LauncherState>().invoke_toggle();
    }

    // ------------------------------------------------------------ config ---

    /// Called at startup and on every config reload.
    pub fn apply_config(&self, cfg: &BarCfg, dpi: i32) {
        *self.cfg.borrow_mut() = cfg.clone();
        self.dpi.set(dpi);
        // A config change repaints the whole bar. A partial repaint would keep
        // old pixels in a buffer that was cleared, and the bar would show the
        // desktop through them.
        self.window.request_redraw();

        // Start modules that appeared; drop (and thereby stop) ones that left.
        let mut wanted: Vec<String> = Vec::new();
        for item in cfg
            .layout
            .start
            .iter()
            .chain(&cfg.layout.center)
            .chain(&cfg.layout.end)
        {
            if !wanted.contains(&item.module) {
                wanted.push(item.module.clone());
            }
        }
        {
            let mut mods = self.modules.borrow_mut();
            crate::with_bar(self.index, || {
                mods.retain(|m| wanted.iter().any(|k| k.as_str() == m.kind()));
                // Existing modules first, so a reload costs one configure each.
                for m in mods.iter_mut() {
                    m.configure(cfg);
                }
                for kind in &wanted {
                    if !mods.iter().any(|m| m.kind() == kind.as_str()) {
                        if let Some(mut m) = modules::create(kind) {
                            m.configure(cfg);
                            m.start(&self.ui);
                            mods.push(m);
                        }
                    }
                }
            });
        }

        let (r, g, b) = config::parse_color(&cfg.panel.background).unwrap_or((0x25, 0x2A, 0x30));
        // A clear, glass or frosted bar keeps its own alpha, so the desktop
        // shows through it.
        self.ui
            .set_bar_background(Color::from_argb_u8(cfg.alpha(), r, g, b));
        self.ui.set_font(cfg.panel.font.clone().into());
        let (tr, tg, tb) = config::parse_color(&cfg.panel.text_color).unwrap_or((255, 255, 255));
        let (hr, hg, hb) = crate::config::holiday_color(r, g, b);
        let theme = self.ui.global::<PanelTheme>();
        theme.set_text(Color::from_rgb_u8(tr, tg, tb));
        theme.set_holiday(Color::from_rgb_u8(hr, hg, hb));
        // The menus and the settings window follow the bar.
        crate::popup::refresh_theme();
        // A pin made from the app list or the task list shows on the settings
        // pages too, while they are open.
        crate::popup::refresh_module_lists();
        self.ui.set_vertical(!cfg.panel.edge.is_horizontal());
        // The task icons grow and shrink with the bar, within limits. Same rule
        // as `icon_px` in src/modules/tasks.rs.
        let icon = (cfg.panel.thickness as f32 * 0.5).clamp(12.0, 32.0);
        self.ui.set_icon_size(icon);
        self.ui
            .set_tasks_raised(cfg.tasks.style == crate::config::TaskStyle::Raised);
        self.ui
            .set_launcher_label(cfg.launcher.label.clone().into());
        self.ui.set_launcher_icon(cfg.launcher.icon.code());
        self.ui.set_launcher_raised(cfg.launcher.raised);
        self.ui.set_launcher_orb(cfg.launcher.orb);
        self.ui.set_clock_date(cfg.clock.date.code());
        self.ui.set_showdesktop_icon(cfg.showdesktop.icon.code());
        self.ui.set_corner_radius(cfg.panel.radius as f32);
        self.relayout();
        self.pump();
    }

    // ------------------------------------------------------------ layout ---

    /// The Win32 window changed size (or DPI).
    pub fn resize(&self, w: i32, h: i32) {
        // Ask the window, not the message. A size message can belong to a
        // window that is still being made, and taking its small size would
        // cut this bar down to it.
        let mut rc = RECT::default();
        let (w, h) = match unsafe { GetClientRect(self.hwnd, &mut rc) } {
            Ok(()) if rc.right > 0 && rc.bottom > 0 => (rc.right, rc.bottom),
            _ => (w, h),
        };
        // The scale of this window, from this window.
        let dpi = (unsafe { GetDpiForWindow(self.hwnd) } as i32).max(96);
        if w <= 0 || h <= 0 {
            return;
        }
        // Same size and scale: keep the frame instead of clearing the buffer
        // for a repaint Slint may not consider necessary.
        if self.size.get() == (w, h) && self.dpi.get() == dpi && !self.buffer.borrow().is_empty() {
            self.pump();
            return;
        }
        self.size.set((w, h));
        self.dpi.set(dpi);
        crate::warn!("bar {} window: {w}x{h} at {dpi} dpi", self.index);

        let n = (w as usize) * (h as usize);
        // Nothing is painted yet: fully clear. Slint paints the bar, and its
        // rounded corners stay clear, so the desktop shows there.
        let clear = PremultipliedRgbaColor {
            red: 0,
            green: 0,
            blue: 0,
            alpha: 0,
        };
        {
            let mut buf = self.buffer.borrow_mut();
            buf.clear();
            buf.resize(n, clear);
            let mut dib = self.dib.borrow_mut();
            dib.clear();
            dib.resize(n, 0);
            *self.mem.borrow_mut() = None;
        }

        self.window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: dpi as f32 / 96.0,
        });
        self.window.set_size(PhysicalSize::new(w as u32, h as u32));
        // A new buffer needs a full paint, even when the UI did not change:
        // Slint may repaint only what it sees as dirty.
        self.window.request_redraw();
        self.relayout();
        self.pump();
    }

    /// Run the layout engine and hand Slint the resulting slots.
    /// The engine works in device pixels; Slint wants logical ones.
    fn relayout(&self) {
        let (w, h) = self.size.get();
        if w <= 0 || h <= 0 {
            return;
        }
        let cfg = self.cfg.borrow();
        let dpi = self.dpi.get();
        let scale = dpi as f32 / 96.0;
        let horizontal = cfg.panel.edge.is_horizontal();
        // The window can be taller than the bar while the app list is open, so
        // the length comes from the window and the thickness from the config.
        let length = if horizontal { w } else { h };

        // A module can ask for a size that fits its content (the launcher
        // grows with its pinned apps), instead of the size in the config.
        let mut regions = cfg.regions(dpi);
        {
            let mods = self.modules.borrow();
            // A module's size can depend on its own bar's settings (the
            // launcher grows with its pins), so make that bar the active one.
            crate::with_bar(self.index, || {
                for item in regions
                    .start
                    .iter_mut()
                    .chain(regions.center.iter_mut())
                    .chain(regions.end.iter_mut())
                {
                    if let Some(m) = mods.iter().find(|m| m.kind() == item.name) {
                        if let Some(size) = m.preferred_size(dpi) {
                            item.size = size;
                        }
                    }
                }
            });
        }

        // A dock is only as long as its modules need. Every module has said
        // what it needs by now, so their sum is the length: the task list's
        // buttons, the tray's icons and the gaps between them. Nothing here
        // depends on the bar's current length, so the bar cannot chase its own
        // size.
        if cfg.panel.mode == config::Mode::Dock {
            let s = |v: i32| v * dpi / 96;
            let mut need = s(cfg.panel.padding) * 2;
            let mut count = 0;
            for item in regions
                .start
                .iter()
                .chain(regions.center.iter())
                .chain(regions.end.iter())
            {
                count += 1;
                if let layout::Size::Fixed(v) = item.size {
                    need += v.max(0);
                }
            }
            need += s(cfg.panel.spacing) * (count - 1).max(0);
            crate::with_bar(self.index, || crate::set_dock_want(need));
        }

        let placed = layout::compute(
            &regions,
            Metrics {
                length,
                padding: cfg.panel.padding * dpi / 96,
                spacing: cfg.panel.spacing * dpi / 96,
            },
        );
        if self.logged_len.get() != length {
            self.logged_len.set(length);
            let slots: Vec<String> = placed
                .iter()
                .map(|p| format!("{} {}..{}", p.name, p.offset, p.offset + p.length))
                .collect();
            crate::warn!(
                "bar {} layout: length {length}, {}",
                self.index,
                slots.join(", ")
            );
        }

        // Modules that lay their content out themselves need to know where
        // they are, to follow the pointer during a drag.
        {
            let mut mods = self.modules.borrow_mut();
            crate::with_bar(self.index, || {
                for p in &placed {
                    if let Some(m) = mods.iter_mut().find(|m| m.kind() == p.name) {
                        m.set_slot(p.offset, p.length);
                    }
                }
            });
        }

        // Logical px between the bar edge and the modules. The Windows 95 look
        // wants the cells almost as tall as the bar, so it keeps 1.
        let inset = if cfg.panel.classic { 1.0_f32 } else { 4.0 };
        // Logical pixels, as the UI uses them. No round trip through device
        // pixels: at 125% that loses a pixel and the clock drops its date.
        let thick = (cfg.panel.thickness as f32 - 2.0 * inset).max(0.0);

        let slots: Vec<ModuleSlot> = placed
            .iter()
            .map(|p| {
                let off = p.offset as f32 / scale;
                let len = p.length as f32 / scale;
                let (x, y, width, height) = if horizontal {
                    (off, inset, len, thick)
                } else {
                    (inset, off, thick, len)
                };
                let tint = cfg.tint(&p.name);
                ModuleSlot {
                    kind: p.name.clone().into(),
                    x,
                    y,
                    width,
                    height,
                    tint: tint
                        .map(|(r, g, b)| Color::from_rgb_u8(r, g, b))
                        .unwrap_or_else(|| module_color(&p.name)),
                    has_tint: tint.is_some(),
                    placeholder: !modules::is_builtin(&p.name),
                    frame: cfg.frame(&p.name).code(),
                }
            })
            .collect();
        self.ui.set_slots(ModelRc::new(VecModel::from(slots)));
    }

    // --------------------------------------------------------- rendering ---

    /// Run Slint timers/animations, redraw if anything changed, and arrange
    /// the next wake-up. Cheap to call often.
    /// Handler for WM_PUMP.
    pub fn on_wake(&self) {
        PUMP_PENDING.store(false, Ordering::SeqCst);
        self.pump();
    }

    /// Handler for WM_RELAYOUT.
    pub fn on_relayout(&self) {
        RELAYOUT_PENDING.store(false, Ordering::SeqCst);
        self.relayout();
        self.pump();
    }

    pub fn pump(&self) {
        crate::with_bar(self.index, || {
            slint::platform::update_timers_and_animations();
            // try_borrow: Windows can re-enter us while a module is inside a
            // cross-process call; just skip that round instead of panicking.
            if let Ok(mut mods) = self.modules.try_borrow_mut() {
                for m in mods.iter_mut() {
                    m.poll(&self.ui);
                }
            }
        });
        self.render_if_needed();
        self.schedule_wakeup();
    }

    fn render_if_needed(&self) {
        let (w, h) = self.size.get();
        if w <= 0 || h <= 0 {
            return;
        }
        let drawn = {
            let mut buf = self.buffer.borrow_mut();
            if buf.len() != (w as usize) * (h as usize) {
                return; // resize() hasn't allocated yet
            }
            let clear = PremultipliedRgbaColor {
                red: 0,
                green: 0,
                blue: 0,
                alpha: 0,
            };
            self.window.draw_if_needed(|renderer| {
                // NewBuffer mode: contents are undefined, so start from the
                // bar's own colour. Slint can repaint only part of the frame.
                buf.fill(clear);
                renderer.render(buf.as_mut_slice(), w as usize);
            })
        };
        if !drawn {
            return;
        }

        {
            let buf = self.buffer.borrow();
            let mut dib = self.dib.borrow_mut();
            for (d, s) in dib.iter_mut().zip(buf.iter()) {
                *d = (s.alpha as u32) << 24
                    | (s.red as u32) << 16
                    | (s.green as u32) << 8
                    | s.blue as u32;
            }
        }
        self.present();
    }

    /// Hand the frame to Windows as a layered window. A layered window takes
    /// the pixels with their own alpha, so the bar can be clear or rounded.
    fn present(&self) {
        let (w, h) = self.size.get();
        if w <= 0 || h <= 0 {
            return;
        }
        let dib = self.dib.borrow();
        if dib.len() != (w as usize) * (h as usize) {
            return;
        }
        let mut slot = self.mem.borrow_mut();
        let fresh = slot.as_ref().is_none_or(|m| m.size != (w, h));
        if fresh {
            *slot = MemDib::new(w, h);
        }
        let Some(mem) = slot.as_ref() else {
            return;
        };
        unsafe {
            std::ptr::copy_nonoverlapping(dib.as_ptr(), mem.bits as *mut u32, dib.len());
            let screen = GetDC(None);
            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if let Err(e) = UpdateLayeredWindow(
                self.hwnd,
                screen,
                None,
                Some(&size),
                mem.dc,
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            ) {
                if !ULW_LOGGED.swap(true, Ordering::SeqCst) {
                    crate::warn!("panel: could not show the frame: {e}");
                }
            }
            let _ = ReleaseDC(None, screen);
        }
    }

    fn schedule_wakeup(&self) {
        let ms = if self.window.has_active_animations() {
            Some(16)
        } else {
            slint::platform::duration_until_next_timer_update()
                .map(|d| (d.as_millis() as u32).clamp(10, 1000))
        };
        unsafe {
            match ms {
                Some(ms) => {
                    SetTimer(self.hwnd, TIMER_SLINT, ms, None);
                }
                None => {
                    let _ = KillTimer(self.hwnd, TIMER_SLINT);
                }
            }
        }
    }

    /// WM_PAINT: the layered window already holds the frame, so only end the
    /// paint. Windows keeps the shown pixels when the message comes back.
    pub fn blit(&self) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let _hdc = BeginPaint(self.hwnd, &mut ps);
            let _ = EndPaint(self.hwnd, &ps);
        }
        self.present();
    }

    // ------------------------------------------------------------- input ---

    fn logical(&self, x: i32, y: i32) -> LogicalPosition {
        let s = self.dpi.get() as f32 / 96.0;
        LogicalPosition::new(x as f32 / s, y as f32 / s)
    }

    pub fn pointer_moved(&self, x: i32, y: i32) {
        crate::tooltip::begin_move();
        if let Ok(mut mods) = self.modules.try_borrow_mut() {
            crate::with_bar(self.index, || {
                for m in mods.iter_mut() {
                    m.pointer(x, y);
                }
            });
        }
        crate::tooltip::end_move();
        // The UI's callbacks belong to this bar, even when another bar's timer
        // ran last. A pin or a launch must reach the bar that was clicked.
        let position = self.logical(x, y);
        crate::with_bar(self.index, || {
            self.window
                .dispatch_event(WindowEvent::PointerMoved { position });
        });
        self.pump();
    }

    pub fn pointer_button(&self, x: i32, y: i32, button: PointerEventButton, pressed: bool) {
        // A tip has no place over an open menu.
        crate::tooltip::hide();
        if !pressed {
            // End any drag before the UI sees the release, so a drag that ends
            // away from its module still ends.
            if let Ok(mut mods) = self.modules.try_borrow_mut() {
                crate::with_bar(self.index, || {
                    for m in mods.iter_mut() {
                        m.released();
                    }
                });
            }
        }
        let position = self.logical(x, y);
        crate::with_bar(self.index, || {
            self.window.dispatch_event(if pressed {
                WindowEvent::PointerPressed { position, button }
            } else {
                WindowEvent::PointerReleased { position, button }
            });
        });
        self.pump();
    }

    pub fn pointer_exited(&self) {
        crate::tooltip::hide();
        set_cursor_kind(0);
        // A drag that leaves the bar ends here, and keeps the place it reached.
        if let Ok(mut mods) = self.modules.try_borrow_mut() {
            crate::with_bar(self.index, || {
                for m in mods.iter_mut() {
                    m.released();
                }
            });
        }
        // Leaving the bar closes the app list, unless the pointer moved up into
        // the list itself (it is a separate window).
        crate::popup::hide_if_cursor_outside();
        crate::with_bar(self.index, || {
            self.window.dispatch_event(WindowEvent::PointerExited);
        });
        self.pump();
    }
}

/// Stable color per module name, for placeholders.
fn module_color(name: &str) -> Color {
    const PALETTE: [(u8, u8, u8); 6] = [
        (0x3D, 0xAE, 0xE9),
        (0x1D, 0x99, 0xF3),
        (0x9B, 0x59, 0xB6),
        (0x27, 0xAE, 0x60),
        (0xE6, 0x7E, 0x22),
        (0xC0, 0x39, 0x2B),
    ];
    let h = name
        .bytes()
        .fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let (r, g, b) = PALETTE[(h as usize) % PALETTE.len()];
    Color::from_rgb_u8(r, g, b)
}
