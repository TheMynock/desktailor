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
use std::time::{Duration, Instant};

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
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, KillTimer, LoadCursorW, PostMessageW, SetCursor, SetTimer, UpdateLayeredWindow,
    IDC_ARROW, IDC_SIZENS, IDC_SIZEWE, ULW_ALPHA, WM_APP,
};

use crate::config::{self, BarCfg};
use crate::layout::{self, Metrics};
use crate::modules::{self, Module};
use crate::ui::{MediaState, ModuleSlot, PanelTheme, PanelWindow};

/// Win32 timer id used to wake Slint.
pub const TIMER_SLINT: usize = 3;

/// Posted to the panel window to make the host run `pump()` (used by OS hooks
/// in modules, which fire outside Slint's own timers).
pub const WM_PUMP: u32 = WM_APP + 3;
/// The last weather report seen on an island: report version, temperature,
/// conditions and the first active alert's name.
type WeatherPeek = (u64, String, String, Option<String>);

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

/// The Windows accent color, and dark or white for words on it.
fn accent_colors() -> (Color, Color) {
    let (r, g, b) = crate::theme::accent_rgb();
    let (ir, ig, ib) = config::readable_text((r, g, b), (255, 255, 255));
    (Color::from_rgb_u8(r, g, b), Color::from_rgb_u8(ir, ig, ib))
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
    /// True while an island bar shows its full row of modules.
    island_open: Cell<bool>,
    /// The last song seen on an island, for the peek on a new song.
    last_media: RefCell<Option<(String, bool)>>,
    /// The last count of notifications seen on an island.
    last_notices: Cell<(u64, usize)>,
    /// The peek the closed island shows now: 0 none, 1 media, 2 volume,
    /// 3 weather, 4 weather alert, 5 notification.
    peek_kind: Cell<i32>,
    /// When the current peek ends.
    peek_until: Cell<Option<Instant>>,
    /// True while the closed island shows a live stopwatch or timer peek.
    live_peek: Cell<bool>,
    /// True after the user dismissed the stopwatch peek; it returns when the
    /// stopwatch or timer stops.
    live_off: Cell<bool>,
    /// The last charging state seen on a bar with the battery monitor.
    last_charging: Cell<Option<bool>>,
    /// The size and progress the media ring was last built for.
    last_ring: Cell<(i32, i32, i32, bool)>,
    /// The last volume seen on an island, for the peek on a change.
    last_volume: Cell<Option<(i32, bool)>>,
    /// The last weather report seen: version, temperature, conditions and
    /// the first active alert's name.
    last_weather: RefCell<Option<WeatherPeek>>,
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

/// The look of the launcher button and its two colors: 0 = the icon's own
/// colors, 1 = one color, 2 = two colors. The second color is the edge of a
/// one-color icon or the second color of a two-color icon.
fn launcher_button_inks(look: config::IconLook, text_color: &str) -> (i32, Color, Color) {
    let white = Color::from_rgb_u8(255, 255, 255);
    let text = config::parse_color(text_color).unwrap_or((255, 255, 255));
    let floor = crate::modules::icons::TINT_FLOOR;
    match look {
        config::IconLook::Color => (0, white, Color::from_rgb_u8(0x40, 0x40, 0x40)),
        config::IconLook::Greyscale => {
            let l = (0.299 * text.0 as f32 + 0.587 * text.1 as f32 + 0.114 * text.2 as f32).round()
                as u8;
            let edge = (l as f32 * floor).round() as u8;
            (
                1,
                Color::from_rgb_u8(l, l, l),
                Color::from_rgb_u8(edge, edge, edge),
            )
        }
        config::IconLook::Tint(r, g, b) => {
            let shade = |c: u8| (c as f32 * floor).round() as u8;
            (
                1,
                Color::from_rgb_u8(r, g, b),
                Color::from_rgb_u8(shade(r), shade(g), shade(b)),
            )
        }
        config::IconLook::Duo { dark, light, .. } => (
            2,
            Color::from_rgb_u8(light.0, light.1, light.2),
            Color::from_rgb_u8(dark.0, dark.1, dark.2),
        ),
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
        ui.on_island_toggle(move || crate::set_island_open(index, true));
        ui.on_island_peek_click(move || crate::island_peek_click(index));
        ui.on_island_peek_dismiss(move || crate::dismiss_island_peek(index));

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
            island_open: Cell::new(false),
            last_media: RefCell::new(None),
            last_notices: Cell::new((crate::notices::revision(), crate::notices::count())),
            peek_kind: Cell::new(0),
            peek_until: Cell::new(None),
            live_peek: Cell::new(false),
            live_off: Cell::new(false),
            last_charging: Cell::new(None),
            last_ring: Cell::new((0, 0, 0, false)),
            last_volume: Cell::new(None),
            last_weather: RefCell::new(None),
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

    /// Open or close the island row. The main window places it again.
    pub fn set_island_open(&self, open: bool) {
        if self.island_open.get() == open {
            return;
        }
        if open {
            self.clear_island_peek_ui();
        }
        self.island_open.set(open);
        self.ui.set_island_compact(!open);
        self.relayout();
        // No pump here: the window is placed at its new size next, and the
        // resize draws the first frame for that size. Pumping here would show
        // the closed capsule in the old full-size window for one frame.
    }

    /// Remove a peek from the closed island's capsule.
    pub fn clear_island_peek_ui(&self) {
        if self.peek_kind.get() == 0 && self.peek_until.get().is_none() && !self.live_peek.get() {
            return;
        }
        self.peek_kind.set(0);
        self.peek_until.set(None);
        self.live_peek.set(false);
        self.ui.set_island_peek(0);
        self.ui.set_peek_title("".into());
        self.ui.set_peek_sub("".into());
        self.window.request_redraw();
    }

    /// Right-click on a peek: hide it now. A stopwatch peek stays hidden
    /// until the stopwatch or timer stops.
    pub fn dismiss_peek(&self) {
        if self.peek_kind.get() == 6 {
            self.live_off.set(true);
        }
        self.clear_island_peek_ui();
    }

    /// True after the user dismissed the live stopwatch peek.
    pub fn live_dismissed(&self) -> bool {
        self.live_off.get()
    }

    /// Keep a transient peek open while the pointer rests on it.
    pub fn hold_peek(&self, ms: u64) {
        if self.peek_kind.get() != 0 && self.peek_kind.get() != 6 {
            self.peek_until
                .set(Some(Instant::now() + Duration::from_millis(ms)));
        }
    }

    // ------------------------------------------------------------ config ---

    /// Put the accent color on the bar's markers and controls, and pick the
    /// hover and highlight shades from the bar's accent options.
    fn apply_accent_theme(&self) {
        let (accent, accent_ink) = accent_colors();
        let cfg = self.cfg.borrow();
        let theme = self.ui.global::<PanelTheme>();
        let white = |alpha: u8| Color::from_argb_u8(alpha, 255, 255, 255);
        // Set only the properties that changed: a wallpaper accent that leaves
        // the hover and launcher tints alone must not dirty the whole bar.
        if theme.get_accent() != accent {
            theme.set_accent(accent);
        }
        if theme.get_accent_ink() != accent_ink {
            theme.set_accent_ink(accent_ink);
        }
        let hover = if cfg.panel.accent_hover {
            accent.transparentize(0.84)
        } else {
            white(0x28)
        };
        if theme.get_hover() != hover {
            theme.set_hover(hover);
        }
        let hover_soft = if cfg.panel.accent_hover {
            accent.transparentize(0.89)
        } else {
            white(0x1c)
        };
        if theme.get_hover_soft() != hover_soft {
            theme.set_hover_soft(hover_soft);
        }
        let task_active = if cfg.panel.accent_tasks {
            accent.transparentize(0.75)
        } else {
            white(0x1c)
        };
        if theme.get_task_active() != task_active {
            theme.set_task_active(task_active);
        }
        let launcher_mark = if cfg.panel.accent_launcher {
            accent
        } else {
            Color::from_rgb_u8(255, 255, 255)
        };
        if theme.get_launcher_mark() != launcher_mark {
            theme.set_launcher_mark(launcher_mark);
        }
        let launcher_active = if cfg.panel.accent_launcher {
            accent.transparentize(0.75)
        } else {
            white(0x1c)
        };
        if theme.get_launcher_active() != launcher_active {
            theme.set_launcher_active(launcher_active);
        }
    }

    /// Follow a new accent color on a live bar. Draw the bar now instead of
    /// waking every module: only the colors changed, so no module data or
    /// animation has to be polled.
    pub fn apply_accent(&self) {
        self.apply_accent_theme();
        self.render_if_needed();
        self.schedule_wakeup();
    }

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
        self.apply_accent_theme();
        // The menus and the settings window follow the bar.
        crate::popup::refresh_theme();
        // A pin made from the app list or the task list shows on the settings
        // pages too, while they are open.
        crate::popup::refresh_module_lists();
        self.ui.set_vertical(!cfg.panel.edge.is_horizontal());
        // The task icons grow and shrink with the bar, within limits, or keep
        // the size chosen in [bar.tasks]. Same rule as `icon_px` in
        // src/modules/tasks.rs.
        let icon = cfg.tasks.icon_logical(cfg.panel.thickness);
        self.ui.set_icon_size(icon);
        self.ui
            .set_tasks_raised(cfg.tasks.style == crate::config::TaskStyle::Raised);
        self.ui
            .set_launcher_label(cfg.launcher.label.clone().into());
        self.ui.set_launcher_icon(cfg.launcher.icon.code());
        self.ui.set_launcher_raised(cfg.launcher.raised);
        self.ui.set_launcher_orb(cfg.launcher.orb);
        let icons_cfg = crate::current_config().icons;
        let button_look =
            icons_cfg.look_for_launcher_button(&cfg.panel.text_color, &cfg.panel.background);
        let (look, glyph, edge) = launcher_button_inks(button_look, &cfg.panel.text_color);
        self.ui.set_launcher_look(look);
        self.ui.set_launcher_glyph(glyph);
        self.ui.set_launcher_glyph_edge(edge);
        self.ui.set_clock_date(cfg.clock.date.code());
        self.ui.set_showdesktop_icon(cfg.showdesktop.icon.code());
        let radii = cfg.panel.radii();
        self.ui.set_corner_radius_tl(radii[0] as f32);
        self.ui.set_corner_radius_tr(radii[1] as f32);
        self.ui.set_corner_radius_bl(radii[2] as f32);
        self.ui.set_corner_radius_br(radii[3] as f32);
        self.ui.set_module_style(cfg.panel.module_style.code());
        self.ui.set_dividers(cfg.panel.dividers);
        let island = cfg.panel.mode == config::Mode::Island;
        if !island {
            self.island_open.set(false);
            self.clear_island_peek_ui();
            self.last_ring.set((0, 0, 0, false));
            if self.ui.get_island_ring_show() {
                self.ui.set_island_ring_show(false);
            }
        }
        self.ui.set_island(island);
        self.ui
            .set_island_compact(island && !self.island_open.get());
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
                // A module with nothing to show leaves the bar, so it takes
                // no room and leaves no gap.
                for list in [&mut regions.start, &mut regions.center, &mut regions.end] {
                    list.retain(|item| {
                        mods.iter()
                            .find(|m| m.kind() == item.name)
                            .is_none_or(|m| m.on_bar())
                    });
                }
            });
        }

        let island = cfg.panel.mode == config::Mode::Island;
        let compact = island && !self.island_open.get();

        // A dock, or an open island, is only as long as its modules need.
        // Every module has said what it needs by now, so their sum is the
        // length: the task list's buttons, the tray's icons and the gaps
        // between them. Nothing here depends on the bar's current length, so
        // the bar cannot chase its own size.
        if cfg.panel.mode == config::Mode::Dock || (island && !compact) {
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

        if compact {
            // A closed island is a small pill: no module sits on it. Tell the
            // modules they have no place, so no tooltip opens on the pill.
            let mut mods = self.modules.borrow_mut();
            crate::with_bar(self.index, || {
                for m in mods.iter_mut() {
                    m.set_slot(0, 0);
                }
            });
            self.ui
                .set_slots(ModelRc::new(VecModel::from(Vec::<ModuleSlot>::new())));
            return;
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
            .enumerate()
            .map(|(i, p)| {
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
                    divider: cfg.panel.dividers && i > 0,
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
        if self.cfg.borrow().panel.mode == config::Mode::Island {
            self.update_compact_time();
            self.island_watch();
            self.update_island_ring();
        }
        self.render_if_needed();
        self.schedule_wakeup();
    }

    /// Put the time in the compact island pill, in the clock's 12 or 24 hour
    /// face.
    fn update_compact_time(&self) {
        let t = unsafe { GetLocalTime() };
        let cfg = self.cfg.borrow();
        let (text, short) = if cfg.clock.format.is_24h() {
            let s = format!("{:02}:{:02}", t.wHour, t.wMinute);
            (s.clone(), s)
        } else {
            let h = match t.wHour % 12 {
                0 => 12,
                h => h,
            };
            let suffix = if t.wHour < 12 { "am" } else { "pm" };
            (
                format!("{h}:{:02} {suffix}", t.wMinute),
                format!("{h}:{:02}", t.wMinute),
            )
        };
        if self.ui.get_compact_time().as_str() != text {
            self.ui.set_compact_time(text.into());
        }
        if self.ui.get_compact_time_short().as_str() != short {
            self.ui.set_compact_time_short(short.into());
        }
    }

    /// Watch the closed island's modules: a new song, a volume change, a new
    /// weather report or alert, or a new notification shows a short peek in
    /// the capsule. An alert takes priority over the other peeks.
    fn island_watch(&self) {
        let (title, playing) = {
            let m = self.ui.global::<MediaState>();
            (m.get_title().to_string(), m.get_playing())
        };
        let media_changed = {
            let mut last = self.last_media.borrow_mut();
            let changed = match last.as_ref() {
                Some((old_title, _)) => playing && !title.is_empty() && title != *old_title,
                None => false,
            };
            *last = Some((title.clone(), playing));
            changed
        };
        let (percent, muted) = {
            let v = self.ui.global::<crate::ui::VolumeState>();
            (v.get_percent(), v.get_muted())
        };
        let volume_changed = match self.last_volume.get() {
            Some((old_percent, old_muted)) => old_percent != percent || old_muted != muted,
            None => false,
        };
        self.last_volume.set(Some((percent, muted)));
        let weather = crate::modules::weather::report_peek();
        let (weather_changed, alert_new) = {
            let last = self.last_weather.borrow();
            match last.as_ref() {
                Some(old) => (
                    old.0 != weather.0,
                    weather.3.is_some() && old.3 != weather.3,
                ),
                None => (false, false),
            }
        };
        *self.last_weather.borrow_mut() = Some(weather.clone());
        let seen = (crate::notices::revision(), crate::notices::count());
        let prev = self.last_notices.get();
        self.last_notices.set(seen);
        let new_notice = seen.0 != prev.0 && seen.1 > prev.1;
        // Battery on charge: show a peek when the charger is plugged in, on a
        // bar that shows the monitor's battery part.
        let battery_started = if self.shows("monitor") && self.cfg.borrow().monitor.battery {
            let battery = crate::monitor::sample()
                .battery
                .map(|b| (b.charging, b.percent));
            let charging = battery.map(|(c, _)| c);
            let started = self.last_charging.get() == Some(false) && charging == Some(true);
            self.last_charging.set(charging);
            if started {
                battery.map(|(_, percent)| percent)
            } else {
                None
            }
        } else {
            self.last_charging.set(None);
            None
        };
        let stopped = crate::popup::stopwatch_running();
        if stopped.is_none() {
            self.live_off.set(false);
        }
        if self.island_open.get() {
            return;
        }
        if alert_new && self.shows("weather") {
            let alert = weather.3.clone().unwrap_or_default();
            self.show_peek(4, &alert, "Weather alert", 12_000);
        } else if media_changed && self.shows("media") {
            self.show_peek(1, &title, "Now playing", 3_000);
        } else if new_notice {
            let (what, from) = {
                let list = crate::notices::list();
                match list.last() {
                    Some(n) if !n.title.trim().is_empty() => (n.title.clone(), n.app.clone()),
                    Some(n) => (n.app.clone(), String::new()),
                    None => ("New notification".to_string(), String::new()),
                }
            };
            let sub = if from.trim().is_empty() {
                "Notification"
            } else {
                from.trim()
            };
            self.show_peek(5, &what, sub, 3_000);
        } else if volume_changed && self.shows("volume") {
            let value = if muted {
                "Muted".to_string()
            } else {
                format!("{percent}%")
            };
            self.show_peek(2, &value, "Volume", 1_500);
        } else if weather_changed && self.shows("weather") {
            let temp = if weather.1.is_empty() {
                "--".to_string()
            } else {
                weather.1.clone()
            };
            let sub = if weather.2.is_empty() {
                "Weather"
            } else {
                weather.2.as_str()
            };
            self.show_peek(3, &temp, sub, 3_000);
        } else if let Some(percent) = battery_started {
            let value = match percent {
                Some(p) => format!("{p}%"),
                None => "Battery".to_string(),
            };
            self.show_peek(7, &value, "Charging", 5_000);
        } else if let Some((label, which)) = stopped {
            if !self.live_off.get() {
                self.show_live_peek(&label, which);
            }
        }
    }

    /// Show the running stopwatch or timer as the closed island's live peek.
    fn show_live_peek(&self, title: &str, sub: &str) {
        let changed = self.peek_kind.get() != 6
            || self.ui.get_peek_title().as_str() != title
            || self.ui.get_peek_sub().as_str() != sub;
        if !changed {
            return;
        }
        let was = self.peek_kind.get() == 6;
        if !was {
            self.ui.set_island_peek(6);
        }
        self.ui.set_peek_title(title.into());
        self.ui.set_peek_sub(sub.into());
        self.peek_kind.set(6);
        self.live_peek.set(true);
        self.peek_until
            .set(Some(Instant::now() + Duration::from_secs(86_400)));
        if !was {
            crate::set_island_peek(self.index, 6, 86_400_000);
        }
        self.window.request_redraw();
    }

    /// Put the media progress ring around the closed island capsule. The
    /// ring runs from the top center clockwise around the pill and shows the
    /// part of the song that has played.
    fn update_island_ring(&self) {
        let compact = self.cfg.borrow().panel.mode == config::Mode::Island
            && !self.island_open.get()
            && self.cfg.borrow().shows("media");
        let progress = if compact {
            let m = self.ui.global::<MediaState>();
            let dur = m.get_duration();
            if m.get_has_track() && dur > 0.5 {
                Some((m.get_position() as f64 / dur as f64).clamp(0.0, 1.0) as f32)
            } else {
                None
            }
        } else {
            None
        };
        let Some(frac) = progress else {
            if self.last_ring.get().3 || self.ui.get_island_ring_show() {
                self.last_ring.set((0, 0, 0, false));
                self.ui.set_island_ring_show(false);
            }
            return;
        };
        let (w, h) = self.size.get();
        let scale = (self.dpi.get().max(96) as f32) / 96.0;
        let lw = (w as f32 / scale).round() as i32;
        let lh = (h as f32 / scale).round() as i32;
        let permille = (frac * 1000.0).round() as i32;
        let key = (lw, lh, permille, true);
        if self.last_ring.get() == key {
            return;
        }
        self.last_ring.set(key);
        if lw < 24 || lh < 8 {
            self.ui.set_island_ring_show(false);
            return;
        }
        let track = stadium_path(lw as f32, lh as f32, 2.0, 1.0);
        let part = stadium_path(lw as f32, lh as f32, 2.0, frac);
        self.ui.set_island_ring_w(lw as f32);
        self.ui.set_island_ring_h(lh as f32);
        self.ui.set_island_ring_track(track.into());
        self.ui.set_island_ring_progress(part.into());
        if !self.ui.get_island_ring_show() {
            self.ui.set_island_ring_show(true);
        }
    }

    /// Show a peek in the closed capsule for `ms` milliseconds.
    fn show_peek(&self, kind: i32, title: &str, sub: &str, ms: u64) {
        let now = Instant::now();
        let current = self
            .peek_until
            .get()
            .filter(|until| *until > now)
            .map(|_| self.peek_kind.get());
        // An alert stays until its time ends or the user clicks it.
        if current == Some(4) && kind != 4 {
            return;
        }
        // A side island is only 32 px wide: short labels fit there, and
        // longer text is cut with "..." instead of split inside a word.
        let sub = if self.ui.get_vertical() {
            match kind {
                1 => "Music",
                2 => "Sound",
                4 => "Alert",
                5 if sub == "Notification" => "Notice",
                _ => sub,
            }
        } else {
            sub
        };
        self.ui.set_island_peek(kind);
        self.ui.set_peek_title(title.into());
        self.ui.set_peek_sub(sub.into());
        self.peek_kind.set(kind);
        self.live_peek.set(false);
        self.peek_until.set(Some(now + Duration::from_millis(ms)));
        crate::set_island_peek(self.index, kind as u8, ms);
        self.window.request_redraw();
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
            // Keep every module inside the bar's rounded shape. Slint clips a
            // module only to its rectangle, so a hover highlight on an end
            // module could reach the clear corner of the bar.
            let cfg = self.cfg.borrow();
            let radii = cfg.panel.radii();
            let scale = self.dpi.get() as f32 / 96.0;
            let logical = if cfg.panel.mode == config::Mode::Island && radii == [0, 0, 0, 0] {
                // An island with no radius of its own keeps its pill shape.
                [h as f32 / scale / 2.0; 4]
            } else {
                [
                    radii[0] as f32,
                    radii[1] as f32,
                    radii[2] as f32,
                    radii[3] as f32,
                ]
            };
            mask_bar_corners(&mut dib, w, h, logical, scale);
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
        crate::tooltip::pointer_left_bar();
        set_cursor_kind(0);
        // A drag that leaves the bar ends here, and keeps the place it reached.
        if let Ok(mut mods) = self.modules.try_borrow_mut() {
            crate::with_bar(self.index, || {
                for m in mods.iter_mut() {
                    m.released();
                    m.pointer_left();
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

/// SVG path commands for a stadium shape `w` by `h`, inset by `inset`, from
/// the top center clockwise for `frac` of its edge. Empty for no progress.
fn stadium_path(w: f32, h: f32, inset: f32, frac: f32) -> String {
    let frac = frac.clamp(0.0, 1.0);
    if frac <= 0.001 {
        return String::new();
    }
    let frac = if frac >= 0.999 { 1.0 } else { frac };
    let m = inset;
    let horizontal = w >= h;
    let r = if horizontal {
        ((h - 2.0 * m) / 2.0).max(0.0)
    } else {
        ((w - 2.0 * m) / 2.0).max(0.0)
    };
    let straight = if horizontal {
        (w - h).max(0.0)
    } else {
        (h - w).max(0.0)
    };
    let per = 2.0 * straight + 2.0 * std::f32::consts::PI * r;
    if per <= 0.0 {
        return String::new();
    }
    let mut left = per * frac;
    let mut pts: Vec<(f32, f32)> = vec![(w / 2.0, m)];
    if horizontal {
        let right = w - m - r;
        let bottom = h - m;
        // Top straight, right half.
        walk_line(&mut pts, (w / 2.0, m), (right, m), &mut left);
        // Right arc, top to bottom.
        walk_arc(
            &mut pts,
            right,
            h / 2.0,
            r,
            -std::f32::consts::FRAC_PI_2,
            std::f32::consts::FRAC_PI_2,
            &mut left,
        );
        // Bottom straight.
        walk_line(&mut pts, (right, bottom), (m + r, bottom), &mut left);
        // Left arc, bottom to top.
        walk_arc(
            &mut pts,
            m + r,
            h / 2.0,
            r,
            std::f32::consts::FRAC_PI_2,
            3.0 * std::f32::consts::FRAC_PI_2,
            &mut left,
        );
        // Top straight, left half.
        walk_line(&mut pts, (m + r, m), (w / 2.0, m), &mut left);
    } else {
        // A side capsule is a tall pill: half circles on top and bottom,
        // and straight sides down the middle.
        let top = m + r;
        let bottom = h - m - r;
        // Top right quarter arc.
        walk_arc(
            &mut pts,
            w / 2.0,
            top,
            r,
            -std::f32::consts::FRAC_PI_2,
            0.0,
            &mut left,
        );
        // Right straight, top to bottom.
        walk_line(&mut pts, (w - m, top), (w - m, bottom), &mut left);
        // Bottom half circle, right to left.
        walk_arc(
            &mut pts,
            w / 2.0,
            bottom,
            r,
            0.0,
            std::f32::consts::PI,
            &mut left,
        );
        // Left straight, bottom to top.
        walk_line(&mut pts, (m, bottom), (m, top), &mut left);
        // Top left quarter arc, back to the start.
        walk_arc(
            &mut pts,
            w / 2.0,
            top,
            r,
            std::f32::consts::PI,
            3.0 * std::f32::consts::FRAC_PI_2,
            &mut left,
        );
    }
    pts.dedup_by(|a, b| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01);
    let mut out = String::new();
    for (i, (x, y)) in pts.iter().enumerate() {
        if i == 0 {
            out.push_str(&format!("M {x:.2} {y:.2}"));
        } else {
            out.push_str(&format!(" L {x:.2} {y:.2}"));
        }
    }
    out
}

/// Add the part of `left` that falls on a straight line to the path points.
fn walk_line(pts: &mut Vec<(f32, f32)>, from: (f32, f32), to: (f32, f32), left: &mut f32) {
    if *left <= 0.0 {
        return;
    }
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 0.0001 {
        return;
    }
    let t = (*left / len).min(1.0);
    pts.push((from.0 + dx * t, from.1 + dy * t));
    if t < 1.0 {
        // The line is partly used: the whole of `left` is gone now. A tiny
        // float remainder here would add the start of the next part as a
        // stray, long line across the capsule.
        *left = 0.0;
    } else {
        *left = (*left - len).max(0.0);
        if *left <= 0.0001 {
            *left = 0.0;
        }
    }
}

/// Add the part of `left` that falls on an arc to the path points, in small
/// steps so the arc stays round.
fn walk_arc(pts: &mut Vec<(f32, f32)>, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, left: &mut f32) {
    let len = r * (a1 - a0).abs();
    if len <= 0.0001 || *left <= 0.0 {
        return;
    }
    let steps = ((len / 2.0).ceil() as usize).max(8);
    let step_len = len / steps as f32;
    // A tiny remainder below the arc length would add the start of the next
    // part as a stray line, so treat it as the whole arc.
    let full = *left >= len - 0.0001;
    let total = if full { len } else { *left };
    for i in 1..=steps {
        let d = (step_len * i as f32).min(total);
        let a = a0 + (a1 - a0) * (d / len);
        pts.push((cx + r * a.cos(), cy + r * a.sin()));
        if d >= total {
            break;
        }
    }
    if full {
        *left = (*left - len).max(0.0);
        if *left <= 0.0001 {
            *left = 0.0;
        }
    } else {
        *left = 0.0;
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

/// Clear the pixels outside the bar's rounded corners. Slint clips a module
/// only to its rectangle, not to the bar's rounded surface, so a highlight on
/// an end module can show in the clear corner. The radius follows Slint's own
/// rule: logical pixels times the window scale, then all four corners shrink
/// together when two corners on one side would overlap. Edge pixels fade by
/// their coverage so the corner stays smooth.
fn mask_bar_corners(dib: &mut [u32], w: i32, h: i32, logical: [f32; 4], scale: f32) {
    if w <= 0 || h <= 0 || dib.len() < (w as usize) * (h as usize) {
        return;
    }
    let mut r = logical.map(|v| v.max(0.0) * scale);
    let (wf, hf) = (w as f32, h as f32);
    let sides = [(wf, r[0] + r[1]), (wf, r[2] + r[3]), (hf, r[0] + r[2]), (hf, r[1] + r[3])];
    if sides.iter().any(|(side, sum)| sum > side) {
        let k = sides
            .iter()
            .map(|(side, sum)| side / sum)
            .fold(1.0f32, |acc, v| if v < acc { v } else { acc });
        r = r.map(|v| v * k);
    }
    for (i, &rad) in r.iter().enumerate() {
        if rad <= 0.0 {
            continue;
        }
        let n = rad.ceil() as i32;
        let (cx, cy) = match i {
            0 => (rad, rad),
            1 => (wf - rad, rad),
            2 => (rad, hf - rad),
            _ => (wf - rad, hf - rad),
        };
        let (x0, x1) = match i {
            0 | 2 => (0, n.min(w)),
            _ => ((w - n).max(0), w),
        };
        let (y0, y1) = match i {
            0 | 1 => (0, n.min(h)),
            _ => ((h - n).max(0), h),
        };
        for y in y0..y1 {
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                if d <= rad - 0.71 {
                    continue;
                }
                let idx = (y * w + x) as usize;
                if d >= rad + 0.71 {
                    dib[idx] = 0;
                    continue;
                }
                let mut inside = 0u32;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let qx = x as f32 + (sx as f32 + 0.5) / 4.0;
                        let qy = y as f32 + (sy as f32 + 0.5) / 4.0;
                        if (qx - cx).powi(2) + (qy - cy).powi(2) <= rad * rad {
                            inside += 1;
                        }
                    }
                }
                if inside == 16 {
                    continue;
                }
                if inside == 0 {
                    dib[idx] = 0;
                    continue;
                }
                let p = dib[idx];
                let cov = inside as f32 / 16.0;
                let fade = |shift: u32| (((p >> shift) & 0xFF) as f32 * cov).round() as u32;
                dib[idx] = fade(24) << 24 | fade(16) << 16 | fade(8) << 8 | fade(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{mask_bar_corners, stadium_path};

    #[test]
    fn rounded_bar_corners_clear_end_modules() {
        // 100x40 bar with 20 px top corners only: the top corners are clear,
        // the bottom corners and the middle stay.
        let (w, h) = (100i32, 40i32);
        let pixel = 0xFF80_4080u32;
        let mut dib = vec![pixel; (w * h) as usize];
        mask_bar_corners(&mut dib, w, h, [20.0, 20.0, 0.0, 0.0], 1.0);
        let at = |x: i32, y: i32| dib[(y * w + x) as usize];
        assert_eq!(at(0, 0), 0);
        assert_eq!(at(w - 1, 0), 0);
        assert_eq!(at(0, h - 1), pixel);
        assert_eq!(at(w - 1, h - 1), pixel);
        assert_eq!(at(w / 2, h / 2), pixel);
        // A pixel on the straight edge past the corner keeps its colour.
        assert_eq!(at(30, 0), pixel);
        // The arc edge is partly faded, not cut hard.
        let edge = at(15, 0);
        assert!(edge != 0 && edge != pixel, "edge pixel {edge:#x}");
    }

    #[test]
    fn rounded_bar_corners_shrink_like_slint() {
        // A 40 px wide bar with 40 px corners on the left side: the corners
        // shrink to fit the side, as Slint draws them.
        let (w, h) = (40i32, 40i32);
        let pixel = 0xFF80_4080u32;
        let mut dib = vec![pixel; (w * h) as usize];
        mask_bar_corners(&mut dib, w, h, [40.0, 0.0, 40.0, 0.0], 1.0);
        let at = |x: i32, y: i32| dib[(y * w + x) as usize];
        assert_eq!(at(0, 0), 0);
        assert_eq!(at(w / 2, h / 2), pixel);
    }

    fn points(path: &str) -> Vec<(f32, f32)> {
        path.split_whitespace()
            .filter(|w| *w != "M" && *w != "L")
            .collect::<Vec<_>>()
            .chunks(2)
            .map(|p| (p[0].parse().unwrap(), p[1].parse().unwrap()))
            .collect()
    }

    #[test]
    fn ring_path_has_no_stray_segment_at_any_progress() {
        for &(w, h) in &[
            (124.0f32, 32.0f32),
            (230.0, 32.0),
            (32.0, 72.0),
            (132.0, 72.0),
        ] {
            let r = (w.min(h) - 4.0) / 2.0;
            let per = 2.0 * (w - h).abs() + 2.0 * std::f32::consts::PI * r;
            let mut prev_end: Option<(f32, f32)> = None;
            for i in 0..=1000 {
                let frac = i as f32 / 1000.0;
                let pts = points(&stadium_path(w, h, 2.0, frac));
                if frac <= 0.001 {
                    assert!(pts.is_empty(), "no path for no progress");
                    continue;
                }
                let len: f32 = pts
                    .windows(2)
                    .map(|p| ((p[1].0 - p[0].0).powi(2) + (p[1].1 - p[0].1).powi(2)).sqrt())
                    .sum();
                let want = per * frac;
                assert!(
                    (len - want).abs() < 0.5,
                    "path length {len:.2} vs {want:.2} at {frac} for {w}x{h}"
                );
                let end = *pts.last().unwrap();
                if let Some(prev) = prev_end {
                    let step = ((end.0 - prev.0).powi(2) + (end.1 - prev.1).powi(2)).sqrt();
                    assert!(
                        step < 2.0,
                        "end jumped {step:.2}px at {frac} for {w}x{h}: {prev:?} -> {end:?}"
                    );
                }
                prev_end = Some(end);
            }
        }
    }

    #[test]
    fn stadium_path_follows_a_tall_capsule() {
        let p = points(&stadium_path(32.0, 72.0, 2.0, 1.0));
        assert!(p.len() > 10);
        assert!((p[0].0 - 16.0).abs() < 0.1 && (p[0].1 - 2.0).abs() < 0.1);
        for &(x, y) in &p {
            assert!((2.0..=30.0).contains(&x), "x out of the pill: {x}");
            assert!((2.0..=70.0).contains(&y), "y out of the pill: {y}");
        }
        let end = p.last().unwrap();
        assert!((end.0 - 16.0).abs() < 0.1 && (end.1 - 2.0).abs() < 0.1);
        // Halfway: the bottom center, not on a broken side arc.
        let mid = points(&stadium_path(32.0, 72.0, 2.0, 0.5));
        let last = mid.last().unwrap();
        assert!((last.0 - 16.0).abs() < 0.3 && (last.1 - 70.0).abs() < 0.3);
    }
}
