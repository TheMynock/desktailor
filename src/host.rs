//! Glue between our Win32 appbar window and Slint.
//!
//! We never let Slint create a window. Instead:
//!  * Slint renders into a CPU pixel buffer (software renderer),
//!  * we blit that buffer into our window on WM_PAINT,
//!  * we forward mouse messages to Slint as pointer events,
//!  * a Win32 timer wakes us when Slint needs to run timers/animations, so the
//!    process sleeps completely when nothing is happening.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{Color, ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, VecModel};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, InvalidateRect, StretchDIBits, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, WM_APP};

use crate::config::{self, Config};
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

static WAKE_HWND: AtomicIsize = AtomicIsize::new(0);
static PUMP_PENDING: AtomicBool = AtomicBool::new(false);
static RELAYOUT_PENDING: AtomicBool = AtomicBool::new(false);

/// The bar's own window, for anything that needs an owner window.
pub fn panel_hwnd() -> HWND {
    HWND(WAKE_HWND.load(Ordering::SeqCst) as *mut _)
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
    let h = WAKE_HWND.load(Ordering::SeqCst);
    if h != 0 && !PUMP_PENDING.swap(true, Ordering::SeqCst) {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_PUMP, WPARAM(0), LPARAM(0));
        }
    }
}

/// Ask for a new layout soon, because a module's content changed size.
/// Safe to call often: requests are coalesced into one pending message.
pub fn request_relayout() {
    let h = WAKE_HWND.load(Ordering::SeqCst);
    if h != 0 && !RELAYOUT_PENDING.swap(true, Ordering::SeqCst) {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_RELAYOUT, WPARAM(0), LPARAM(0));
        }
    }
}

const TRANSPARENT: PremultipliedRgbaColor = PremultipliedRgbaColor {
    red: 0,
    green: 0,
    blue: 0,
    alpha: 0,
};

thread_local! {
    /// One Slint window per component window, in creation order:
    /// 0 = the panel, 1 = the launcher popup.
    static ADAPTERS: RefCell<Vec<Rc<MinimalSoftwareWindow>>> = RefCell::new(Vec::new());
}

/// The Slint window that belongs to the `index`-th created component window.
pub fn adapter(index: usize) -> Option<Rc<MinimalSoftwareWindow>> {
    ADAPTERS.with(|a| a.borrow().get(index).cloned())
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
    window: Rc<MinimalSoftwareWindow>,
    ui: PanelWindow,
    cfg: RefCell<Config>,
    modules: RefCell<Vec<Box<dyn Module>>>,
    size: Cell<(i32, i32)>,
    dpi: Cell<i32>,
    /// Slint's output (RGBA, premultiplied).
    buffer: RefCell<Vec<PremultipliedRgbaColor>>,
    /// Same pixels converted to Windows' BGRA order, ready to blit.
    dib: RefCell<Vec<u32>>,
}

impl Host {
    pub fn new(hwnd: HWND) -> Result<Rc<Host>, String> {
        slint::platform::set_platform(Box::new(PanelPlatform))
            .map_err(|e| format!("could not register Slint platform: {e:?}"))?;

        let ui = PanelWindow::new().map_err(|e| format!("could not create UI: {e:?}"))?;
        ui.show().map_err(|e| format!("could not show UI: {e:?}"))?;
        let window = adapter(0).ok_or_else(|| "Slint created no window".to_string())?;

        WAKE_HWND.store(hwnd.0 as isize, Ordering::SeqCst);

        Ok(Rc::new(Host {
            hwnd,
            window,
            ui,
            cfg: RefCell::new(Config::builtin()),
            modules: RefCell::new(Vec::new()),
            size: Cell::new((0, 0)),
            dpi: Cell::new(96),
            buffer: RefCell::new(Vec::new()),
            dib: RefCell::new(Vec::new()),
        }))
    }

    // ------------------------------------------------------------ config ---

    /// Called at startup and on every config reload.
    pub fn apply_config(&self, cfg: &Config, dpi: i32) {
        *self.cfg.borrow_mut() = cfg.clone();
        self.dpi.set(dpi);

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
        }

        let (r, g, b) = config::parse_color(&cfg.panel.background).unwrap_or((0x25, 0x2A, 0x30));
        self.ui.set_bar_background(Color::from_rgb_u8(r, g, b));
        self.ui.set_font(cfg.panel.font.clone().into());
        let (tr, tg, tb) = config::parse_color(&cfg.panel.text_color).unwrap_or((255, 255, 255));
        self.ui
            .global::<PanelTheme>()
            .set_text(Color::from_rgb_u8(tr, tg, tb));
        // The menus and the settings window follow the bar.
        crate::popup::refresh_theme();
        self.ui.set_vertical(!cfg.panel.edge.is_horizontal());
        // The task icons grow and shrink with the bar, within limits. Same rule
        // as `icon_px` in src/modules/tasks.rs.
        let icon = (cfg.panel.thickness as f32 * 0.5).clamp(12.0, 32.0);
        self.ui.set_icon_size(icon);
        self.relayout();
        self.pump();
    }

    // ------------------------------------------------------------ layout ---

    /// The Win32 window changed size (or DPI).
    pub fn resize(&self, w: i32, h: i32, dpi: i32) {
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

        let n = (w as usize) * (h as usize);
        {
            let mut buf = self.buffer.borrow_mut();
            buf.clear();
            buf.resize(n, TRANSPARENT);
            let mut dib = self.dib.borrow_mut();
            dib.clear();
            dib.resize(n, 0);
        }

        self.window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: dpi as f32 / 96.0,
        });
        self.window.set_size(PhysicalSize::new(w as u32, h as u32));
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
        }

        let placed = layout::compute(
            &regions,
            Metrics {
                length,
                padding: cfg.panel.padding * dpi / 96,
                spacing: cfg.panel.spacing * dpi / 96,
            },
        );

        // Modules that lay their content out themselves need to know where
        // they are, to follow the pointer during a drag.
        {
            let mut mods = self.modules.borrow_mut();
            for p in &placed {
                if let Some(m) = mods.iter_mut().find(|m| m.kind() == p.name) {
                    m.set_slot(p.offset, p.length);
                }
            }
        }

        let inset = 4.0_f32; // logical px between the bar edge and modules
        let thickness = (cfg.panel.thickness * dpi / 96) as f32 / scale;
        let thick = (thickness - 2.0 * inset).max(0.0);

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
                ModuleSlot {
                    kind: p.name.clone().into(),
                    x,
                    y,
                    width,
                    height,
                    tint: module_color(&p.name),
                    placeholder: !modules::is_builtin(&p.name),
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
        slint::platform::update_timers_and_animations();
        // try_borrow: Windows can re-enter us while a module is inside a
        // cross-process call; just skip that round instead of panicking.
        if let Ok(mut mods) = self.modules.try_borrow_mut() {
            for m in mods.iter_mut() {
                m.poll(&self.ui);
            }
        }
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
            self.window.draw_if_needed(|renderer| {
                // NewBuffer mode: contents are undefined, so start clean.
                buf.fill(TRANSPARENT);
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
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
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

    /// WM_PAINT: copy the last rendered frame to the window.
    pub fn blit(&self) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            let (w, h) = self.size.get();
            let dib = self.dib.borrow();
            if w > 0 && h > 0 && dib.len() == (w as usize) * (h as usize) {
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
                StretchDIBits(
                    hdc,
                    0,
                    0,
                    w,
                    h,
                    0,
                    0,
                    w,
                    h,
                    Some(dib.as_ptr() as *const c_void),
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            }
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    // ------------------------------------------------------------- input ---

    fn logical(&self, x: i32, y: i32) -> LogicalPosition {
        let s = self.dpi.get() as f32 / 96.0;
        LogicalPosition::new(x as f32 / s, y as f32 / s)
    }

    pub fn pointer_moved(&self, x: i32, y: i32) {
        crate::tooltip::begin_move();
        if let Ok(mut mods) = self.modules.try_borrow_mut() {
            for m in mods.iter_mut() {
                m.pointer(x, y);
            }
        }
        crate::tooltip::end_move();
        self.window.dispatch_event(WindowEvent::PointerMoved {
            position: self.logical(x, y),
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
                for m in mods.iter_mut() {
                    m.released();
                }
            }
        }
        let position = self.logical(x, y);
        self.window.dispatch_event(if pressed {
            WindowEvent::PointerPressed { position, button }
        } else {
            WindowEvent::PointerReleased { position, button }
        });
        self.pump();
    }

    pub fn pointer_exited(&self) {
        crate::tooltip::hide();
        // A drag that leaves the bar ends here, and keeps the place it reached.
        if let Ok(mut mods) = self.modules.try_borrow_mut() {
            for m in mods.iter_mut() {
                m.released();
            }
        }
        // Leaving the bar closes the app list, unless the pointer moved up into
        // the list itself (it is a separate window).
        crate::popup::hide_if_cursor_outside();
        self.window.dispatch_event(WindowEvent::PointerExited);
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
