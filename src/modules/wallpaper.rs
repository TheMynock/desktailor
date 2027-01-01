//! Wallpaper: a picture, a solid color or a folder slideshow.
//!
//! Windows' IDesktopWallpaper API sets the wallpaper of each screen on its
//! own. A screen can have its own picture, built-in preset or solid color; the
//! other screens follow the shared setting. Every picture uses the one desktop
//! style (fill, fit, stretch, tile, center or span), as Windows keeps the style
//! for the whole desktop.
//!
//! A solid color is written to a BMP in the config folder and shown as that
//! screen's wallpaper, so each screen can have its own solid color. It is
//! cached, so the same color is written once.
//!
//! Span style shows one picture across all screens, as Windows does. Each
//! screen can also have its own style (Fill, Fit and so on), but Windows keeps
//! one style for the whole desktop. When styles differ, the program draws one
//! image for the whole desktop and shows that image in Span style.
//!
//! The built-in wallpapers are original drawings made by this program, in the
//! style of older systems, not copies of their wallpaper files. They are
//! written as PNG files into the config folder the first time they are used.
//!
//! The wallpaper belongs to the program, not to a bar: a timer runs the
//! slideshow even when no bar holds the wallpaper module. A click on the bar
//! module moves to the next picture in Slideshow mode, or opens the wallpaper
//! settings in the other modes.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Image, SharedPixelBuffer, Timer, TimerMode};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper, DESKTOP_WALLPAPER_POSITION};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETDESKWALLPAPER, SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use super::Module;
use crate::config::{BarCfg, WallpaperCfg, WallpaperMode, WallpaperMonitorCfg, WallpaperStyle};
use crate::ui::{PanelWindow, WallpaperState};

thread_local! {
    /// One slideshow for the whole program, shared by every bar's wallpaper
    /// module.
    static SERVICE: RefCell<Service> = RefCell::new(Service::new());
}

struct Service {
    cfg: WallpaperCfg,
    configured: bool,
    /// The folder the picture list belongs to.
    folder: String,
    files: Vec<Slide>,
    index: usize,
    last: Instant,
    timer: Timer,
    /// True while the timer runs at the fast rate.
    fast: bool,
}

impl Service {
    fn new() -> Service {
        Service {
            cfg: WallpaperCfg::default(),
            configured: false,
            folder: String::new(),
            files: Vec::new(),
            index: 0,
            last: Instant::now(),
            timer: Timer::default(),
            fast: false,
        }
    }
}

/// A background preset or combined image is in flight. The timer checks often
/// only while this is true.
static WORK_PENDING: AtomicBool = AtomicBool::new(false);
/// A preset was missing when the wallpaper was applied. Try again when it is
/// ready.
static PENDING_RETRY: AtomicBool = AtomicBool::new(false);

/// Set the timer to the fast rate while background work is pending, and to the
/// slow rate otherwise.
fn tune_timer(s: &mut Service) {
    let fast = WORK_PENDING.load(Ordering::SeqCst)
        || COMPOSITE_ACTIVE.load(Ordering::SeqCst)
        || PENDING_RETRY.load(Ordering::SeqCst);
    if s.fast != fast {
        s.timer.start(
            TimerMode::Repeated,
            Duration::from_millis(if fast { 250 } else { 1000 }),
            tick,
        );
        s.fast = fast;
    }
}

pub struct WallpaperModule {
    timer: Timer,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl WallpaperModule {
    pub fn new() -> Self {
        WallpaperModule {
            timer: Timer::default(),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(0)),
        }
    }
}

impl Default for WallpaperModule {
    fn default() -> Self {
        Self::new()
    }
}

/// The pictures a folder holds, in name order.
pub fn list_pictures(folder: &str) -> Vec<PathBuf> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            p.extension().is_some_and(|e| {
                matches!(
                    e.to_string_lossy().to_ascii_lowercase().as_str(),
                    "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp" | "jfif"
                )
            })
        })
        .collect();
    files.sort_by_key(|p| p.to_string_lossy().to_ascii_lowercase());
    files
}

/// One picture in the slideshow: a file in the folder or a built-in wallpaper.
#[derive(Clone, Debug)]
enum Slide {
    File(PathBuf),
    Preset(String),
}

impl Slide {
    /// The file to show now. A missing folder picture is skipped. A built-in
    /// is drawn now if the background thread has not drawn it yet.
    fn path(&self) -> Option<PathBuf> {
        match self {
            Slide::File(path) => path.is_file().then(|| path.clone()),
            Slide::Preset(slug) => preset_path(slug),
        }
    }

    fn name(&self) -> String {
        match self {
            Slide::File(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Slide::Preset(slug) => preset_label(slug).to_string(),
        }
    }
}

/// The slideshow list: the folder pictures, then the built-in wallpapers when
/// the slideshow includes them.
fn list_slides(cfg: &WallpaperCfg) -> Vec<Slide> {
    let mut slides: Vec<Slide> = list_pictures(&cfg.folder)
        .into_iter()
        .map(Slide::File)
        .collect();
    if cfg.include_presets {
        slides.extend(
            PRESETS
                .iter()
                .map(|(slug, _)| Slide::Preset((*slug).to_string())),
        );
    }
    slides
}

/// The monitor paths of Windows' wallpaper API, each with its rectangle.
struct WinMonitor {
    id: String,
    rect: RECT,
}

unsafe fn take_wide(raw: PWSTR) -> String {
    if raw.0.is_null() {
        return String::new();
    }
    let text = raw.to_string().unwrap_or_default();
    CoTaskMemFree(Some(raw.0 as *const c_void));
    text
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wallpaper_monitors(w: &IDesktopWallpaper) -> Vec<WinMonitor> {
    let mut out = Vec::new();
    let count = unsafe { w.GetMonitorDevicePathCount() }.unwrap_or(0);
    for i in 0..count {
        let id = match unsafe { w.GetMonitorDevicePathAt(i) } {
            Ok(raw) => unsafe { take_wide(raw) },
            Err(_) => continue,
        };
        if id.is_empty() {
            continue;
        }
        let idw = wide(&id);
        let rect = unsafe { w.GetMonitorRECT(PCWSTR(idw.as_ptr())) }.unwrap_or_default();
        out.push(WinMonitor { id, rect });
    }
    out
}

/// The picture Windows shows on the main screen now. Asks the shell's
/// wallpaper object first: Windows 11 keeps a separate copy for each screen,
/// and the old `TranscodedWallpaper` file that `SPI_GETDESKWALLPAPER` names
/// can hold another picture or an old one. Call this from a worker thread,
/// never from the UI thread: the wallpaper object can wait while the desktop
/// changes.
pub fn current_picture_path() -> Option<PathBuf> {
    if let Some(path) = desktop_wallpaper_path().filter(|path| !is_transcoded_copy(path)) {
        return Some(path);
    }
    // Fall back to the old call for a system that gives no path above.
    let mut buf = vec![0u16; 1024];
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    result.ok()?;
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if len == 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buf[..len]);
    let text = text.trim();
    (!text.is_empty())
        .then(|| PathBuf::from(text))
        .filter(|path| !is_transcoded_copy(path))
}

/// True for the small copies Windows keeps in its Themes folder for the
/// logon screen and the shell. They can be stale or recompressed, so their
/// color differs a little from the picture they were made from.
fn is_transcoded_copy(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_ascii_lowercase())
        .unwrap_or_default();
    let transcoded = name == "transcodedwallpaper"
        || name.starts_with("transcoded_")
        || name.starts_with("transcodedwallpaper_");
    transcoded
        && path
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("\\microsoft\\windows\\themes\\")
}

/// The wallpaper file of the main screen from the shell's wallpaper object,
/// or the shared file of a picture that spans all screens.
fn desktop_wallpaper_path() -> Option<PathBuf> {
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| {
            let w: IDesktopWallpaper = CoCreateInstance(
                &DesktopWallpaper,
                None::<&windows::core::IUnknown>,
                CLSCTX_ALL,
            )
            .ok()?;
            let monitors = wallpaper_monitors(&w);
            if let Some(id) = screen_id(&monitors, 0) {
                let idw = wide(&id);
                if let Ok(raw) = w.GetWallpaper(PCWSTR(idw.as_ptr())) {
                    let text = take_wide(raw);
                    let text = text.trim();
                    if !text.is_empty() {
                        return Some(PathBuf::from(text));
                    }
                }
            }
            let raw = w.GetWallpaper(PCWSTR::null()).ok()?;
            let text = take_wide(raw);
            let text = text.trim();
            (!text.is_empty()).then(|| PathBuf::from(text))
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

/// The Windows monitor path for screen `index` (0 is the main screen), matched
/// by its rectangle. When Windows lists the screens in another order, the same
/// place in its list is the fallback.
fn screen_id(monitors: &[WinMonitor], index: usize) -> Option<String> {
    if let Some(rect) = crate::monitor_rect_at(index) {
        if let Some(m) = monitors.iter().find(|m| m.rect == rect) {
            return Some(m.id.clone());
        }
    }
    monitors.get(index).map(|m| m.id.clone())
}

fn position(style: WallpaperStyle) -> DESKTOP_WALLPAPER_POSITION {
    DESKTOP_WALLPAPER_POSITION(match style {
        WallpaperStyle::Center => 0,
        WallpaperStyle::Tile => 1,
        WallpaperStyle::Stretch => 2,
        WallpaperStyle::Fit => 3,
        WallpaperStyle::Fill => 4,
        WallpaperStyle::Span => 5,
    })
}

/// What a screen shows: a picture file or a solid color.
enum Shown {
    Picture(PathBuf),
    Solid((u8, u8, u8)),
}

/// The picture file or solid color one screen's setting shows.
fn shown_source(
    mode: WallpaperMode,
    picture: &str,
    preset: &str,
    color: &str,
) -> Result<Shown, String> {
    let solid = || -> Result<Shown, String> {
        crate::config::parse_color(color)
            .map(Shown::Solid)
            .ok_or_else(|| format!("could not make a solid color image for {color}"))
    };
    match mode {
        WallpaperMode::Solid => solid(),
        WallpaperMode::Picture | WallpaperMode::Slideshow => {
            let picture = picture.trim();
            if !picture.is_empty() {
                if !Path::new(picture).is_file() {
                    return Err(format!("picture not found: {picture}"));
                }
                Ok(Shown::Picture(PathBuf::from(picture)))
            } else if !preset.trim().is_empty() {
                preset_path(preset.trim())
                    .map(Shown::Picture)
                    .ok_or_else(|| format!("no built-in wallpaper named {preset}"))
            } else {
                solid()
            }
        }
    }
}

/// A BMP filled with one colour, as large as the screen it shows on. A
/// full-size solid image fills the screen with every Windows style, and Windows
/// keeps one style for the whole desktop.
fn solid_image((r, g, b): (u8, u8, u8), width: i32, height: i32) -> Option<PathBuf> {
    let dir = crate::config::config_dir().join("wallpaper");
    std::fs::create_dir_all(&dir).ok()?;
    let width = width.max(1) as u32;
    let height = height.max(1) as u32;
    let name = format!("solid-{r:02X}{g:02X}{b:02X}-{width}x{height}.bmp");
    let path = dir.join(name);
    if path.is_file() {
        return Some(path);
    }
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([r, g, b]));
    image
        .save_with_format(&path, image::ImageFormat::Bmp)
        .ok()?;
    Some(path)
}

/// Put one screen's picture or solid color on the desktop.
fn set_shown(
    w: &IDesktopWallpaper,
    monitor: Option<&str>,
    shown: &Shown,
    rect: RECT,
) -> Result<(), String> {
    let path = match shown {
        Shown::Picture(path) => path.clone(),
        Shown::Solid(rgb) => {
            let width = (rect.right - rect.left).max(1);
            let height = (rect.bottom - rect.top).max(1);
            solid_image(*rgb, width, height).ok_or_else(|| {
                format!(
                    "could not make a solid color image for #{:02X}{:02X}{:02X}",
                    rgb.0, rgb.1, rgb.2
                )
            })?
        }
    };
    let path = path.to_string_lossy().into_owned();
    let pw = wide(&path);
    match monitor {
        Some(id) => {
            let idw = wide(id);
            unsafe { w.SetWallpaper(PCWSTR(idw.as_ptr()), PCWSTR(pw.as_ptr())) }
                .map_err(|e| e.to_string())
        }
        None => unsafe { w.SetWallpaper(PCWSTR::null(), PCWSTR(pw.as_ptr())) }
            .map_err(|e| e.to_string()),
    }
}

/// The hint the accent sampler gets for a shown source: the picture file, or
/// the solid color itself.
fn hint_of(shown: &Shown) -> (Option<PathBuf>, Option<(u8, u8, u8)>) {
    match shown {
        Shown::Picture(path) => (Some(path.clone()), None),
        Shown::Solid(rgb) => (None, Some(*rgb)),
    }
}

/// Put the shared setting, or a slideshow picture, on every screen. Returns
/// the source of the main screen when it was applied, so the accent can be
/// sampled from it.
fn apply_screens(
    w: &IDesktopWallpaper,
    monitors: &[WinMonitor],
    rects: &[RECT],
    own: &[Option<&WallpaperMonitorCfg>],
    cfg: &WallpaperCfg,
    slide: Option<&Path>,
) -> Option<Shown> {
    let mut applied_main = None;
    for (i, rect) in rects.iter().enumerate() {
        let id = screen_id(monitors, i);
        let rect = *rect;
        let chosen = if let Some(m) = own[i] {
            shown_source(m.mode, &m.picture, &m.preset, &m.color)
        } else if let Some(file) = slide {
            Ok(Shown::Picture(file.to_path_buf()))
        } else {
            shown_source(cfg.mode, &cfg.picture, &cfg.preset, &cfg.color)
        };
        match chosen {
            Ok(shown) => {
                if let Err(e) = set_shown(w, id.as_deref(), &shown, rect) {
                    crate::warn!("wallpaper: screen {i}: {e}");
                } else if i == 0 {
                    applied_main = Some(shown);
                }
            }
            Err(e) => crate::warn!("wallpaper: screen {i}: {e}"),
        }
    }
    applied_main
}

/// The place of one screen on the composite desktop image.
#[derive(Clone, Copy)]
struct Area {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Area {
    fn from_rect(rect: RECT, bounds: RECT) -> Area {
        Area {
            x: (rect.left - bounds.left).max(0) as u32,
            y: (rect.top - bounds.top).max(0) as u32,
            w: (rect.right - rect.left).max(1) as u32,
            h: (rect.bottom - rect.top).max(1) as u32,
        }
    }

    fn union(a: Area, b: Area) -> Area {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        let right = (a.x + a.w).max(b.x + b.w);
        let bottom = (a.y + a.h).max(b.y + b.h);
        Area {
            x,
            y,
            w: right - x,
            h: bottom - y,
        }
    }
}

fn screen_rect(index: usize) -> RECT {
    crate::monitor_rect_at(index).unwrap_or(RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    })
}

fn rgb_of(color: &str) -> [u8; 3] {
    crate::config::parse_color(color)
        .map(|(r, g, b)| [r, g, b])
        .unwrap_or([0x2B, 0x4C, 0x7E])
}

/// File size, modified time and decoded pixels of one source picture.
type SourceEntry = (u64, u64, Rc<image::RgbaImage>);

thread_local! {
    /// Decoded wallpapers for the composite image. Four large pictures is
    /// enough, and keeps the memory use low.
    static SOURCE_CACHE: RefCell<HashMap<PathBuf, SourceEntry>> = RefCell::new(HashMap::new());
}

fn load_source(path: &Path) -> Option<Rc<image::RgbaImage>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    SOURCE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((cached_len, cached_mod, image)) = cache.get(path) {
            if *cached_len == len && *cached_mod == modified {
                return Some(image.clone());
            }
        }
        let image = Rc::new(image::open(path).ok()?.to_rgba8());
        if cache.len() >= 4 {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), (len, modified, image.clone()));
        Some(image)
    })
}

/// The file a setting shows on a screen: the slideshow picture, a picture, a
/// built-in wallpaper, or none for a solid color.
fn layer_source(
    mode: WallpaperMode,
    picture: &str,
    preset: &str,
    slide: Option<&Path>,
) -> Option<PathBuf> {
    match mode {
        WallpaperMode::Solid => None,
        WallpaperMode::Picture | WallpaperMode::Slideshow => {
            if let Some(path) = slide {
                return path.is_file().then(|| path.to_path_buf());
            }
            let picture = picture.trim();
            if !picture.is_empty() {
                let path = PathBuf::from(picture);
                return path.is_file().then_some(path);
            }
            let preset = preset.trim();
            if !preset.is_empty() {
                return preset_path(preset);
            }
            None
        }
    }
}

fn fill_area(canvas: &mut image::RgbImage, area: Area, color: [u8; 3]) {
    let cw = canvas.width();
    let ch = canvas.height();
    let x0 = area.x.min(cw);
    let y0 = area.y.min(ch);
    let x1 = (area.x + area.w).min(cw);
    let y1 = (area.y + area.h).min(ch);
    for y in y0..y1 {
        for x in x0..x1 {
            canvas.put_pixel(x, y, image::Rgb(color));
        }
    }
}

/// Draw `image` with its top left at (x0, y0), kept inside `clip`.
fn paste(canvas: &mut image::RgbImage, image: &image::RgbaImage, x0: i64, y0: i64, clip: Area) {
    let cx0 = clip.x as i64;
    let cy0 = clip.y as i64;
    let cx1 = (clip.x + clip.w) as i64;
    let cy1 = (clip.y + clip.h) as i64;
    let ix0 = x0.max(cx0).max(0);
    let iy0 = y0.max(cy0).max(0);
    let ix1 = (x0 + image.width() as i64).min(cx1);
    let iy1 = (y0 + image.height() as i64).min(cy1);
    if ix0 >= ix1 || iy0 >= iy1 {
        return;
    }
    for y in iy0..iy1 {
        let sy = (y - y0) as u32;
        for x in ix0..ix1 {
            let sx = (x - x0) as u32;
            let p = image.get_pixel(sx, sy);
            canvas.put_pixel(x as u32, y as u32, image::Rgb([p[0], p[1], p[2]]));
        }
    }
}

/// Draw one screen's image in its own style on the composite canvas.
fn render_monitor(
    canvas: &mut image::RgbImage,
    area: Area,
    source: Option<&image::RgbaImage>,
    style: WallpaperStyle,
    background: [u8; 3],
) {
    fill_area(canvas, area, background);
    let Some(source) = source else {
        return;
    };
    let (sw, sh) = source.dimensions();
    if sw == 0 || sh == 0 {
        return;
    }
    match style {
        WallpaperStyle::Fill | WallpaperStyle::Span => {
            let scaled = center_cover(source, area.w, area.h);
            paste(canvas, &scaled, area.x as i64, area.y as i64, area);
        }
        WallpaperStyle::Fit => {
            let scale = (area.w as f32 / sw as f32)
                .min(area.h as f32 / sh as f32)
                .max(0.001);
            let nw = ((sw as f32 * scale).round() as u32).clamp(1, area.w);
            let nh = ((sh as f32 * scale).round() as u32).clamp(1, area.h);
            let scaled =
                image::imageops::resize(source, nw, nh, image::imageops::FilterType::Triangle);
            let ox = area.x as i64 + (area.w as i64 - nw as i64) / 2;
            let oy = area.y as i64 + (area.h as i64 - nh as i64) / 2;
            paste(canvas, &scaled, ox, oy, area);
        }
        WallpaperStyle::Stretch => {
            let scaled = image::imageops::resize(
                source,
                area.w,
                area.h,
                image::imageops::FilterType::Triangle,
            );
            paste(canvas, &scaled, area.x as i64, area.y as i64, area);
        }
        WallpaperStyle::Center => {
            let ox = area.x as i64 + (area.w as i64 - sw as i64) / 2;
            let oy = area.y as i64 + (area.h as i64 - sh as i64) / 2;
            paste(canvas, source, ox, oy, area);
        }
        WallpaperStyle::Tile => {
            let mut y = area.y as i64;
            while y < (area.y + area.h) as i64 {
                let mut x = area.x as i64;
                while x < (area.x + area.w) as i64 {
                    paste(canvas, source, x, y, area);
                    x += sw as i64;
                }
                y += sh as i64;
            }
        }
    }
}

fn hash_file(hasher: &mut DefaultHasher, path: &Option<PathBuf>) {
    let Some(path) = path else {
        return;
    };
    path.to_string_lossy().to_lowercase().hash(hasher);
    if let Ok(meta) = std::fs::metadata(path) {
        meta.len().hash(hasher);
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        modified.hash(hasher);
    }
}

/// The id of the newest combined-desktop image job.
static COMPOSITE_JOB: AtomicU64 = AtomicU64::new(0);
/// True while the background worker draws a combined image.
static COMPOSITE_ACTIVE: AtomicBool = AtomicBool::new(false);
/// The finished combined image, waiting for the next timer tick.
static COMPOSITE_RESULT: Mutex<Option<(u64, Option<PathBuf>)>> = Mutex::new(None);

/// What happened to a combined-desktop image request.
enum CompositeOutcome {
    /// The image is ready to show now.
    Ready(PathBuf),
    /// A background thread is drawing the image now.
    Building,
    /// The image cannot be made.
    Failed,
}

/// One combined image to draw on a background thread.
struct CompositePlan {
    job: u64,
    cfg: WallpaperCfg,
    own: Vec<Option<WallpaperMonitorCfg>>,
    areas: Vec<Area>,
    sources: Vec<Option<PathBuf>>,
    width: u32,
    height: u32,
    file: PathBuf,
    dir: PathBuf,
}

impl CompositePlan {
    fn build(&self) -> Option<PathBuf> {
        if COMPOSITE_JOB.load(Ordering::SeqCst) != self.job {
            return None;
        }
        let screens = self.areas.len();
        let mut canvas = image::RgbImage::from_pixel(
            self.width,
            self.height,
            image::Rgb(rgb_of(&self.cfg.color)),
        );
        let shared: Vec<usize> = (0..screens).filter(|i| self.own[*i].is_none()).collect();
        if !shared.is_empty() {
            let background = rgb_of(&self.cfg.color);
            if self.cfg.style == WallpaperStyle::Span {
                let shared_area = shared
                    .iter()
                    .map(|&i| self.areas[i])
                    .reduce(Area::union)
                    .unwrap_or(self.areas[shared[0]]);
                fill_area(&mut canvas, shared_area, background);
                let source = self.sources[shared[0]].as_deref().and_then(load_source);
                if let Some(source) = source {
                    let scaled = center_cover(&source, shared_area.w, shared_area.h);
                    for &i in &shared {
                        paste(
                            &mut canvas,
                            &scaled,
                            shared_area.x as i64,
                            shared_area.y as i64,
                            self.areas[i],
                        );
                    }
                }
            } else {
                let source = self.sources[shared[0]].as_deref().and_then(load_source);
                for &i in &shared {
                    render_monitor(
                        &mut canvas,
                        self.areas[i],
                        source.as_deref(),
                        self.cfg.style,
                        background,
                    );
                }
            }
        }
        for i in 0..screens {
            let Some(m) = &self.own[i] else {
                continue;
            };
            let background = rgb_of(&m.color);
            let source = self.sources[i].as_deref().and_then(load_source);
            let style = match m.style {
                WallpaperStyle::Span => WallpaperStyle::Fill,
                other => other,
            };
            render_monitor(
                &mut canvas,
                self.areas[i],
                if m.mode == WallpaperMode::Solid {
                    None
                } else {
                    source.as_deref()
                },
                style,
                background,
            );
        }
        // Write a temporary file first, so a half-written image is never
        // shown. Every job has its own temporary file.
        let stem = self
            .file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tmp = self.file.with_file_name(format!("{stem}-{}.tmp", self.job));
        if canvas
            .save_with_format(&tmp, image::ImageFormat::Bmp)
            .is_err()
        {
            let _ = std::fs::remove_file(&tmp);
            return None;
        }
        if COMPOSITE_JOB.load(Ordering::SeqCst) != self.job {
            let _ = std::fs::remove_file(&tmp);
            return None;
        }
        if std::fs::rename(&tmp, &self.file).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return None;
        }
        // Only the newest composite image is needed.
        if let Ok(entries) = std::fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path != self.file
                    && path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("bmp"))
                {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        Some(self.file.clone())
    }
}

fn finish_composite(job: u64, path: Option<PathBuf>) {
    if COMPOSITE_JOB.load(Ordering::SeqCst) == job {
        COMPOSITE_ACTIVE.store(false, Ordering::SeqCst);
        *COMPOSITE_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some((job, path));
    } else if let Some(path) = path {
        let _ = std::fs::remove_file(path);
    }
}

/// Windows keeps one style for the whole desktop. When screens have different
/// styles, or share a Span picture next to a screen with its own setting, one
/// image is drawn for the whole desktop and shown in Span style. The image is
/// drawn on a background thread, so the settings window does not pause.
fn composite_wallpaper(
    cfg: &WallpaperCfg,
    own: &[Option<&WallpaperMonitorCfg>],
    rects: &[RECT],
    slide_path: Option<&Path>,
) -> CompositeOutcome {
    let screens = rects.len();
    let left = rects.iter().map(|r| r.left).min();
    let top = rects.iter().map(|r| r.top).min();
    let right = rects.iter().map(|r| r.right).max();
    let bottom = rects.iter().map(|r| r.bottom).max();
    let (Some(left), Some(top), Some(right), Some(bottom)) = (left, top, right, bottom) else {
        return CompositeOutcome::Failed;
    };
    let bounds = RECT {
        left,
        top,
        right,
        bottom,
    };
    let width = (bounds.right - bounds.left).max(1) as u32;
    let height = (bounds.bottom - bounds.top).max(1) as u32;
    if width > 32_768 || height > 32_768 || width as u64 * height as u64 > 120_000_000 {
        return CompositeOutcome::Failed;
    }
    let areas: Vec<Area> = rects.iter().map(|r| Area::from_rect(*r, bounds)).collect();
    let sources: Vec<Option<PathBuf>> = (0..screens)
        .map(|i| match own[i] {
            Some(m) => layer_source(m.mode, &m.picture, &m.preset, None),
            None => layer_source(
                cfg.mode,
                &cfg.picture,
                &cfg.preset,
                if cfg.mode == WallpaperMode::Slideshow {
                    slide_path
                } else {
                    None
                },
            ),
        })
        .collect();
    let mut hasher = DefaultHasher::new();
    "composite-v1".hash(&mut hasher);
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    for i in 0..screens {
        let a = areas[i];
        (a.x, a.y, a.w, a.h).hash(&mut hasher);
        match own[i] {
            Some(m) => {
                m.mode.word().hash(&mut hasher);
                m.picture.trim().hash(&mut hasher);
                m.preset.trim().hash(&mut hasher);
                m.color.hash(&mut hasher);
                m.style.word().hash(&mut hasher);
            }
            None => {
                cfg.mode.word().hash(&mut hasher);
                cfg.picture.trim().hash(&mut hasher);
                cfg.preset.trim().hash(&mut hasher);
                cfg.color.hash(&mut hasher);
                cfg.style.word().hash(&mut hasher);
            }
        }
        hash_file(&mut hasher, &sources[i]);
    }
    let key = hasher.finish();
    let dir = crate::config::config_dir()
        .join("wallpaper")
        .join("composite");
    if std::fs::create_dir_all(&dir).is_err() {
        return CompositeOutcome::Failed;
    }
    let file = dir.join(format!("{key:016x}.bmp"));
    if file.is_file() {
        return CompositeOutcome::Ready(file);
    }
    let job = COMPOSITE_JOB.fetch_add(1, Ordering::SeqCst) + 1;
    *COMPOSITE_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let plan = CompositePlan {
        job,
        cfg: cfg.clone(),
        own: own.iter().map(|o| o.cloned()).collect(),
        areas,
        sources,
        width,
        height,
        file,
        dir,
    };
    COMPOSITE_ACTIVE.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        let path = plan.build();
        finish_composite(plan.job, path);
    });
    CompositeOutcome::Building
}

fn apply_span_file(w: &IDesktopWallpaper, path: &Path) {
    if let Err(e) = unsafe { w.SetPosition(position(WallpaperStyle::Span)) } {
        crate::warn!("wallpaper: could not set the style: {e}");
    }
    let path = path.to_string_lossy().into_owned();
    let pw = wide(&path);
    if let Err(e) = unsafe { w.SetWallpaper(PCWSTR::null(), PCWSTR(pw.as_ptr())) } {
        crate::warn!("wallpaper: composite: {e}");
    }
}

/// Show a finished combined image. Called on the UI thread.
fn apply_span_path(path: &Path) {
    let w: IDesktopWallpaper = match unsafe {
        CoCreateInstance(
            &DesktopWallpaper,
            None::<&windows::core::IUnknown>,
            CLSCTX_ALL,
        )
    } {
        Ok(w) => w,
        Err(e) => {
            crate::warn!("wallpaper: could not open the desktop wallpaper: {e}");
            return;
        }
    };
    apply_span_file(&w, path);
    crate::wallpaper_applied(Some(path.to_path_buf()), None);
}

/// Put the configured wallpaper on every screen. Screens with their own entry
/// get their own picture, preset, color and style; in Slideshow mode the rest
/// get the current slideshow picture, and in the other modes the shared
/// setting.
fn apply(cfg: &WallpaperCfg, files: &[Slide], index: usize) {
    let w: IDesktopWallpaper = match unsafe {
        CoCreateInstance(
            &DesktopWallpaper,
            None::<&windows::core::IUnknown>,
            CLSCTX_ALL,
        )
    } {
        Ok(w) => w,
        Err(e) => {
            crate::warn!("wallpaper: could not open the desktop wallpaper: {e}");
            return;
        }
    };
    let monitors = wallpaper_monitors(&w);
    let screens = crate::monitor_count().max(1) as usize;
    let slide = if cfg.mode == WallpaperMode::Slideshow && !files.is_empty() {
        (0..files.len())
            .map(|step| &files[(index + step) % files.len()])
            .find_map(|item| item.path().map(|path| (item, path)))
    } else {
        None
    };
    let slide_path: Option<&Path> = slide.as_ref().map(|(_, path)| path.as_path());
    let own: Vec<Option<&WallpaperMonitorCfg>> = (0..screens)
        .map(|i| cfg.monitors.iter().find(|m| m.monitor == i as i32 + 1))
        .collect();
    let rects: Vec<RECT> = (0..screens).map(screen_rect).collect();
    // A missing built-in wallpaper is drawn in the background: keep the old
    // desktop until it is ready, then try again.
    if !presets_ready(cfg, &own, slide_path) {
        return;
    }
    let any_own = own.iter().any(|o| o.is_some());
    // Shared Span next to a screen with its own setting needs the composite.
    let shared_span =
        any_own && cfg.style == WallpaperStyle::Span && (0..screens).any(|i| own[i].is_none());
    if !shared_span {
        let mut all_same = true;
        let mut style0: Option<WallpaperStyle> = None;
        for entry in &own {
            let style = match *entry {
                Some(m) if m.style == WallpaperStyle::Span => WallpaperStyle::Fill,
                Some(m) => m.style,
                None => cfg.style,
            };
            match style0 {
                None => style0 = Some(style),
                Some(first) if first != style => all_same = false,
                _ => {}
            }
        }
        if all_same {
            let style = style0.unwrap_or(WallpaperStyle::Fill);
            if let Err(e) = unsafe { w.SetPosition(position(style)) } {
                crate::warn!("wallpaper: could not set the style: {e}");
            }
            if style == WallpaperStyle::Span {
                // No screen has its own setting: one picture covers them all.
                let rect = rects[0];
                let shown = if let Some((_, file)) = &slide {
                    Ok(Shown::Picture(file.clone()))
                } else {
                    shown_source(cfg.mode, &cfg.picture, &cfg.preset, &cfg.color)
                };
                match shown {
                    Ok(shown) => {
                        if let Err(e) = set_shown(&w, None, &shown, rect) {
                            crate::warn!("wallpaper: span: {e}");
                        } else {
                            let (picture, color) = hint_of(&shown);
                            crate::wallpaper_applied(picture, color);
                        }
                    }
                    Err(e) => crate::warn!("wallpaper: span: {e}"),
                }
                return;
            }
            if let Some(shown) = apply_screens(&w, &monitors, &rects, &own, cfg, slide_path) {
                let (picture, color) = hint_of(&shown);
                crate::wallpaper_applied(picture, color);
            }
            return;
        }
    }
    match composite_wallpaper(cfg, &own, &rects, slide_path) {
        CompositeOutcome::Ready(path) => {
            apply_span_file(&w, &path);
            crate::wallpaper_applied(Some(path), None);
        }
        CompositeOutcome::Building => {}
        CompositeOutcome::Failed => {
            // The composite could not be made: use the shared image on every
            // screen rather than leave the old one up.
            let style = match cfg.style {
                WallpaperStyle::Span => WallpaperStyle::Fill,
                other => other,
            };
            let _ = unsafe { w.SetPosition(position(style)) };
            if let Some(shown) = apply_screens(&w, &monitors, &rects, &own, cfg, slide_path) {
                let (picture, color) = hint_of(&shown);
                crate::wallpaper_applied(picture, color);
            }
        }
    }
}

/// Check that every built-in wallpaper the settings ask for exists. Missing
/// ones go to the background worker and the apply waits for the next tick.
fn presets_ready(
    cfg: &WallpaperCfg,
    own: &[Option<&WallpaperMonitorCfg>],
    slide: Option<&Path>,
) -> bool {
    let mut ready = true;
    let mut check = |mode: WallpaperMode, picture: &str, preset: &str, on_slide: bool| {
        if on_slide || mode == WallpaperMode::Solid || !picture.trim().is_empty() {
            return;
        }
        let slug = preset.trim();
        let Some((known, _)) = PRESETS.iter().find(|(s, _)| *s == slug) else {
            return;
        };
        if !preset_full_file(known).is_file() {
            ready = false;
            queue_preset(known, true);
        }
    };
    for entry in own {
        match entry {
            Some(m) => check(m.mode, &m.picture, &m.preset, false),
            None if slide.is_some() => {}
            None => check(cfg.mode, &cfg.picture, &cfg.preset, false),
        }
    }
    if ready {
        PENDING_RETRY.store(false, Ordering::SeqCst);
    } else {
        PENDING_RETRY.store(true, Ordering::SeqCst);
    }
    ready
}

fn random_index(len: usize, not: Option<usize>) -> usize {
    if len <= 1 {
        return 0;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0);
    let mut pick = nanos % len;
    if Some(pick) == not {
        pick = (pick + 1) % len;
    }
    pick
}

/// The module's config changed. Apply it when it differs from what was last
/// seen, so an unrelated config reload does not reset the slideshow.
pub fn configure(cfg: WallpaperCfg) {
    // Change the service under a short borrow. Never hold the borrow across
    // `apply`: a Win32 or COM call can pump messages, and the timer can then
    // fire and borrow the service again (RefCell already borrowed).
    let job = SERVICE.with(|service| {
        let mut s = service.borrow_mut();
        if s.configured && s.cfg == cfg {
            return None;
        }
        let first = !s.configured;
        let folder_changed = s.folder != cfg.folder;
        let include_changed = s.cfg.include_presets != cfg.include_presets;
        let random_changed = s.cfg.random != cfg.random;
        if first || folder_changed || include_changed {
            s.files = list_slides(&cfg);
            s.folder = cfg.folder.clone();
            s.index = if cfg.random {
                random_index(s.files.len(), None)
            } else {
                0
            };
        } else if random_changed && cfg.random && !s.files.is_empty() {
            s.index = random_index(s.files.len(), Some(s.index));
        }
        let warm = cfg.include_presets;
        s.cfg = cfg;
        s.configured = true;
        if first {
            // The slideshow belongs to the program, not to one bar. The timer
            // starts once and keeps going even when no module is on a bar.
            s.timer
                .start(TimerMode::Repeated, Duration::from_secs(1), tick);
        }
        tune_timer(&mut s);
        Some((s.cfg.clone(), s.files.clone(), s.index, warm))
    });
    let Some((cfg, files, index, warm)) = job else {
        return;
    };
    if warm {
        warm_presets();
    }
    apply(&cfg, &files, index);
    SERVICE.with(|service| service.borrow_mut().last = Instant::now());
}

#[derive(Clone, Copy)]
enum Step {
    Next,
    Prev,
    Random,
    Click,
}

fn advance(step: Step) {
    let (open_settings, job) = SERVICE.with(|service| {
        let mut s = service.borrow_mut();
        if s.cfg.mode != WallpaperMode::Slideshow || s.files.is_empty() {
            return (matches!(step, Step::Click), None);
        }
        let len = s.files.len();
        let next = match step {
            Step::Next => (s.index + 1) % len,
            Step::Prev => (s.index + len - 1) % len,
            Step::Random => random_index(len, Some(s.index)),
            Step::Click => {
                if s.cfg.random {
                    random_index(len, Some(s.index))
                } else {
                    (s.index + 1) % len
                }
            }
        };
        s.index = next;
        s.last = Instant::now();
        tune_timer(&mut s);
        (false, Some((s.cfg.clone(), s.files.clone(), s.index)))
    });
    if open_settings {
        crate::popup::show_module_page("wallpaper");
        return;
    }
    if let Some((cfg, files, index)) = job {
        apply(&cfg, &files, index);
    }
}

/// The wallpaper timer: show a finished combined image, retry an apply that
/// waited for a built-in wallpaper, and move the slideshow on when its time
/// comes.
fn tick() {
    let pending = COMPOSITE_RESULT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some((job, outcome)) = pending {
        if job == COMPOSITE_JOB.load(Ordering::SeqCst) {
            match outcome {
                Some(path) => apply_span_path(&path),
                None => crate::warn!("wallpaper: could not draw the combined wallpaper"),
            }
        }
    }
    let job = SERVICE.with(|service| {
        let mut s = service.borrow_mut();
        if !s.configured {
            return None;
        }
        let mut apply_now = PENDING_RETRY.load(Ordering::SeqCst);
        if s.cfg.mode == WallpaperMode::Slideshow && !s.files.is_empty() {
            let wait = Duration::from_secs((s.cfg.interval.max(1) as u64) * 60);
            if s.last.elapsed() >= wait {
                let len = s.files.len();
                s.index = if s.cfg.random {
                    random_index(len, Some(s.index))
                } else {
                    (s.index + 1) % len
                };
                s.last = Instant::now();
                apply_now = true;
            }
        }
        tune_timer(&mut s);
        if apply_now {
            Some((s.cfg.clone(), s.files.clone(), s.index))
        } else {
            None
        }
    });
    if let Some((cfg, files, index)) = job {
        apply(&cfg, &files, index);
    }
}

/// True while the slideshow can move to another picture: Slideshow mode with
/// at least one picture in its list. The command center shows its wallpaper
/// controls only then.
pub fn slideshow_ready() -> bool {
    SERVICE.with(|service| {
        let s = service.borrow();
        s.configured && s.cfg.mode == WallpaperMode::Slideshow && !s.files.is_empty()
    })
}

/// The right-click menu's Next and Previous: always in folder order.
pub fn menu_next() {
    advance(Step::Next);
}

pub fn menu_prev() {
    advance(Step::Prev);
}

pub fn menu_random() {
    advance(Step::Random);
}

/// The wallpaper module's left click: next (or random when the option is on),
/// or the settings page when no slideshow folder is set.
pub fn click() {
    advance(Step::Click);
}

/// Open the slideshow folder in Explorer.
pub fn open_folder() {
    let folder = SERVICE.with(|s| s.borrow().cfg.folder.clone());
    if folder.trim().is_empty() {
        return;
    }
    let file = windows::core::HSTRING::from(folder);
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            w!("open"),
            &file,
            PCWSTR::null(),
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// The text under the pointer.
fn tip_text() -> String {
    SERVICE.with(|service| {
        let s = service.borrow();
        if s.cfg.mode == WallpaperMode::Slideshow {
            if let Some(item) = s.files.get(s.index) {
                return format!(
                    "Wallpaper\n{}\n{} pictures in the slideshow",
                    item.name(),
                    s.files.len()
                );
            }
            return "Wallpaper\nSlideshow folder is empty".to_string();
        }
        match s.cfg.mode {
            WallpaperMode::Solid => format!("Wallpaper\nSolid color {}", s.cfg.color),
            WallpaperMode::Slideshow => String::new(),
            WallpaperMode::Picture => {
                if !s.cfg.preset.trim().is_empty() {
                    format!("Wallpaper\n{}", preset_label(s.cfg.preset.trim()))
                } else if s.cfg.picture.trim().is_empty() {
                    "Wallpaper\nNo picture set".to_string()
                } else {
                    let name = Path::new(s.cfg.picture.trim())
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    format!("Wallpaper\n{name}")
                }
            }
        }
    })
}

// --------------------------------------------------- built-in wallpapers --- //

/// The built-in wallpapers: slug, name. The drawings are original and made in
/// the style of the named system, not copies of its wallpaper files.
pub const PRESETS: &[(&str, &str)] = &[
    ("slate", "Slate"),
    ("win31", "Windows 3.1"),
    ("sys7", "System 7"),
    ("macos9", "Mac OS 8 / 9"),
    ("macos", "macOS"),
    ("win95", "Windows 95"),
    ("winxp", "Windows XP"),
    ("vista", "Windows Vista"),
    ("win7", "Windows 7"),
    ("win10dark", "Windows 10 (dark)"),
    ("win10light", "Windows 10 (light)"),
    ("win11dark", "Windows 11 (dark)"),
    ("win11light", "Windows 11 (light)"),
    ("gnome", "GNOME"),
    ("mate", "MATE"),
    ("elementary", "elementary"),
    ("beos", "BeOS"),
    ("nextstep", "NeXTSTEP"),
    ("cde", "CDE"),
    ("amiga", "Amiga Workbench"),
    ("kde1", "KDE 1 / 2"),
    ("side", "Side Dock"),
    ("islanddark", "Island Dark"),
    ("islandlight", "Island Light"),
    ("gruvboxdark", "Gruvbox Dark"),
    ("gruvboxlight", "Gruvbox Light"),
    ("dracula", "Dracula"),
    ("minimal", "Minimal"),
    ("console", "Console"),
    ("work", "Work Mode"),
];

const PRESET_VERSION: &str = "officiumsera-wallpapers-v3";
const PRESET_W: u32 = 1024;
const PRESET_H: u32 = 576;
const THUMB_W: u32 = 320;
const THUMB_H: u32 = 180;

/// The display name of a built-in wallpaper slug.
pub fn preset_label(slug: &str) -> &str {
    PRESETS
        .iter()
        .find(|(s, _)| *s == slug)
        .map(|(_, name)| *name)
        .unwrap_or(slug)
}

fn presets_dir() -> PathBuf {
    crate::config::config_dir()
        .join("wallpaper")
        .join("presets")
}

/// Remove old drawings when their code changes. Done once per run, before
/// any drawing starts.
fn ensure_preset_version() {
    static READY: OnceLock<()> = OnceLock::new();
    READY.get_or_init(|| {
        let dir = presets_dir();
        let stamp = dir.join("version");
        let current = std::fs::read_to_string(&stamp).unwrap_or_default();
        if current.trim() != PRESET_VERSION {
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&stamp, PRESET_VERSION);
        }
    });
}

/// One lock per preset, so drawing one never holds up another.
fn preset_lock(slug: &str) -> Option<&'static Mutex<()>> {
    static LOCKS: OnceLock<Vec<Mutex<()>>> = OnceLock::new();
    let index = PRESETS.iter().position(|(s, _)| *s == slug)?;
    LOCKS
        .get_or_init(|| (0..PRESETS.len()).map(|_| Mutex::new(())).collect())
        .get(index)
}

/// One folder thumbnail is made at a time, so two threads never write the same
/// file.
static THUMB_LOCK: Mutex<()> = Mutex::new(());

/// Slugs waiting for the preset worker, and the slug it is drawing now.
static PRESET_QUEUE: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static PRESET_WARMING: AtomicBool = AtomicBool::new(false);

fn preset_full_file(slug: &str) -> PathBuf {
    presets_dir().join(format!("{slug}.png"))
}

fn preset_thumb_path(slug: &str) -> PathBuf {
    presets_dir().join(format!("{slug}-thumb.png"))
}

/// Make the full image and its thumbnail for a built-in wallpaper. Each slug
/// has its own lock, and the version check runs once.
fn ensure_preset(slug: &str) -> Option<(PathBuf, PathBuf)> {
    let lock = preset_lock(slug)?;
    ensure_preset_version();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let dir = presets_dir();
    let _ = std::fs::create_dir_all(&dir);
    let full = preset_full_file(slug);
    let thumb = preset_thumb_path(slug);
    if !full.is_file() {
        let image = render_preset(slug, PRESET_W, PRESET_H);
        let tmp = dir.join(format!("{slug}.tmp"));
        image.save_with_format(&tmp, image::ImageFormat::Png).ok()?;
        if std::fs::rename(&tmp, &full).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return None;
        }
    }
    if !thumb.is_file() {
        let image = image::open(&full).ok()?.to_rgba8();
        let small = image::imageops::resize(
            &image,
            THUMB_W,
            THUMB_H,
            image::imageops::FilterType::Triangle,
        );
        small
            .save_with_format(&thumb, image::ImageFormat::Png)
            .ok()?;
    }
    Some((full, thumb))
}

/// Make only the thumbnail of a built-in wallpaper for the settings grid.
/// The full image is made later, when the wallpaper is applied.
pub fn preset_thumb_file(slug: &str) -> Option<PathBuf> {
    let lock = preset_lock(slug)?;
    ensure_preset_version();
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let dir = presets_dir();
    let _ = std::fs::create_dir_all(&dir);
    let full = preset_full_file(slug);
    let thumb = preset_thumb_path(slug);
    if !thumb.is_file() {
        let image = if full.is_file() {
            image::open(&full).ok()?.to_rgba8()
        } else {
            render_preset(slug, THUMB_W * 2, THUMB_H * 2)
        };
        let small = image::imageops::resize(
            &image,
            THUMB_W,
            THUMB_H,
            image::imageops::FilterType::Triangle,
        );
        small
            .save_with_format(&thumb, image::ImageFormat::Png)
            .ok()?;
    }
    Some(thumb)
}

/// Ask the background worker to draw one preset. The UI never waits for it.
fn queue_preset(slug: &'static str, front: bool) {
    if preset_full_file(slug).is_file() {
        return;
    }
    {
        let mut queue = PRESET_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        if queue.contains(&slug) {
            return;
        }
        if front {
            queue.insert(0, slug);
        } else {
            queue.push(slug);
        }
    }
    WORK_PENDING.store(true, Ordering::SeqCst);
    if PRESET_WARMING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("officiumsera-presets".into())
        .spawn(|| loop {
            let next = {
                let queue = PRESET_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                queue.first().copied()
            };
            let Some(slug) = next else {
                PRESET_WARMING.store(false, Ordering::SeqCst);
                // Another thread may have queued one just before the flag
                // cleared: check once more under the same lock rule.
                if !PRESET_QUEUE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_empty()
                    && !PRESET_WARMING.swap(true, Ordering::SeqCst)
                {
                    continue;
                }
                WORK_PENDING.store(false, Ordering::SeqCst);
                break;
            };
            {
                let mut queue = PRESET_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(pos) = queue.iter().position(|s| *s == slug) {
                    queue.remove(pos);
                }
            }
            let _ = ensure_preset(slug);
        })
        .ok();
}

/// Ask for every missing built-in wallpaper in the background. Slideshow mode
/// calls this when it includes the built-ins, so the first turns do not wait.
pub fn warm_presets() {
    for (slug, _) in PRESETS {
        if !preset_full_file(slug).is_file() {
            queue_preset(slug, false);
        }
    }
}

/// The full file of a preset if it exists. A missing one is queued, and the
/// apply is tried again when it is ready.
fn preset_path(slug: &str) -> Option<PathBuf> {
    let full = preset_full_file(slug);
    if full.is_file() {
        return Some(full);
    }
    if let Some((known, _)) = PRESETS.iter().find(|(s, _)| *s == slug) {
        queue_preset(known, true);
        PENDING_RETRY.store(true, Ordering::SeqCst);
    }
    None
}

/// A thumbnail file as a Slint image, kept in a small cache.
pub fn thumb_image(path: &Path) -> Image {
    cached_image(path)
}

/// Let the cached thumbnails go, when the settings window closes.
pub fn clear_thumb_cache() {
    THUMB_CACHE.with(|cache| cache.borrow_mut().clear());
}

/// Make a 16:9 thumbnail file of a picture for the settings grid.
pub fn picture_thumb_file(path: &Path) -> Option<PathBuf> {
    folder_thumb_path(path)
}

fn folder_thumb_path(path: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut hasher = DefaultHasher::new();
    path.to_string_lossy().to_lowercase().hash(&mut hasher);
    meta.len().hash(&mut hasher);
    modified.hash(&mut hasher);
    let key = hasher.finish();
    let dir = crate::config::config_dir().join("wallpaper").join("thumbs");
    std::fs::create_dir_all(&dir).ok()?;
    let file = dir.join(format!("{key:016x}.png"));
    if !file.is_file() {
        let _guard = THUMB_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !file.is_file() {
            let source = image::open(path).ok()?.to_rgba8();
            let small = center_cover(&source, THUMB_W, THUMB_H);
            small
                .save_with_format(&file, image::ImageFormat::Png)
                .ok()?;
        }
    }
    Some(file)
}

/// Cut the middle of a picture to fill the thumbnail without stretching it.
fn center_cover(source: &image::RgbaImage, target_w: u32, target_h: u32) -> image::RgbaImage {
    let (w, h) = source.dimensions();
    if w == 0 || h == 0 {
        return image::RgbaImage::new(target_w, target_h);
    }
    let source_aspect = w as f32 / h as f32;
    let target_aspect = target_w as f32 / target_h as f32;
    let (crop_w, crop_h) = if source_aspect > target_aspect {
        let cw = (h as f32 * target_aspect).round().max(1.0) as u32;
        (cw.min(w), h)
    } else {
        let ch = (w as f32 / target_aspect).round().max(1.0) as u32;
        (w, ch.min(h))
    };
    let x = (w - crop_w) / 2;
    let y = (h - crop_h) / 2;
    let cropped = image::imageops::crop_imm(source, x, y, crop_w, crop_h).to_image();
    image::imageops::resize(
        &cropped,
        target_w,
        target_h,
        image::imageops::FilterType::Triangle,
    )
}

thread_local! {
    static THUMB_CACHE: RefCell<HashMap<PathBuf, Image>> = RefCell::new(HashMap::new());
}

fn cached_image(path: &Path) -> Image {
    THUMB_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(image) = cache.get(path) {
            return image.clone();
        }
        let mut image = Image::default();
        if let Ok(file) = image::open(path) {
            let rgba = file.to_rgba8();
            let (w, h) = rgba.dimensions();
            if w > 0 && h > 0 {
                let mut buffer = SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
                buffer.make_mut_bytes().copy_from_slice(rgba.as_raw());
                image = Image::from_rgba8(buffer);
            }
        }
        // Each thumbnail is about 320 x 180 pixels. Keep the cache small so
        // a long look through the wallpaper page stays low on memory.
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), image.clone());
        image
    })
}

fn hex(rgb: u32) -> [f32; 3] {
    [
        ((rgb >> 16) & 0xFF) as f32 / 255.0,
        ((rgb >> 8) & 0xFF) as f32 / 255.0,
        (rgb & 0xFF) as f32 / 255.0,
    ]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn radial(u: f32, v: f32, cu: f32, cv: f32, radius: f32) -> f32 {
    let d = ((u - cu).powi(2) + (v - cv).powi(2)).sqrt() / radius.max(0.001);
    smooth(1.0 - d)
}

/// Draw one of the built-in wallpapers, pixel by pixel.
fn render_preset(slug: &str, width: u32, height: u32) -> image::RgbaImage {
    let mut out = image::RgbaImage::new(width, height);
    let wf = width.max(1) as f32;
    let hf = height.max(1) as f32;
    for (y, row) in out.enumerate_rows_mut() {
        let v = y as f32 / hf;
        for (x, _, pixel) in row {
            let u = x as f32 / wf;
            let color = preset_pixel(slug, u, v, x, y);
            *pixel = image::Rgba([
                (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                255,
            ]);
        }
    }
    out
}

/// The Windows 10 and 11 "Hero" style: a glowing four-pane window on the
/// right, with soft beams of light across a blue background. The light version
/// keeps the same shape in soft, muted tones.
fn hero_pixel(u: f32, v: f32, light: bool) -> [f32; 3] {
    let (top, bottom, beam_col, pane_col, glow_col) = if light {
        (
            hex(0x2B425C),
            hex(0x6E8CAB),
            hex(0xBFD4E8),
            hex(0xE6F0FA),
            hex(0x9FBDD9),
        )
    } else {
        (
            hex(0x04122B),
            hex(0x0C3566),
            hex(0x3E8FE0),
            hex(0x9FD4FF),
            hex(0x2F7FD0),
        )
    };
    let mut c = mix(top, bottom, v * 0.85 + u * 0.15);
    let cx = 0.70;
    let cy = 0.46;
    let dx = u - cx;
    let dy = v - cy;
    // The window leans a little, as the Hero window does.
    let s = 0.20f32.sin();
    let co = 0.20f32.cos();
    let rx = dx * co - dy * s;
    let ry = dx * s + dy * co;
    let ax = rx.abs();
    let ay = ry.abs();
    let pane = if ax > 0.018 && ax < 0.20 && ay > 0.018 && ay < 0.24 {
        let edge = ((0.20 - ax) / 0.05).min((0.24 - ay) / 0.05).clamp(0.0, 1.0);
        smooth(edge)
    } else {
        0.0
    };
    let ang = dy.atan2(dx);
    let dist = (dx * dx + dy * dy).sqrt();
    let rays = ((ang * 9.0 + 0.4).sin() * 0.5 + 0.5).powf(2.5);
    let fall = (1.0 - dist * 1.15).clamp(0.0, 1.0);
    let beam = rays * fall * smooth((0.85 - v) * 1.5) * if dx < 0.0 { 1.0 } else { 0.35 };
    c = mix(c, beam_col, beam * if light { 0.22 } else { 0.30 });
    c = mix(
        c,
        glow_col,
        radial(u, v, cx, cy, 0.55) * if light { 0.20 } else { 0.35 },
    );
    mix(c, pane_col, pane * if light { 0.55 } else { 0.80 })
}

/// The Windows 11 "Bloom" style: a soft folded flower on a deep blue ground.
/// The light version uses muted slate and steel blue tones.
fn bloom_pixel(u: f32, v: f32, light: bool) -> [f32; 3] {
    let (top, bottom, petal_a, petal_b, glow) = if light {
        (
            hex(0x2E3F55),
            hex(0x6B7F96),
            hex(0x8FA9C4),
            hex(0xC2D4E6),
            hex(0xA9C0D8),
        )
    } else {
        (
            hex(0x050B1E),
            hex(0x0E2350),
            hex(0x2B5FC4),
            hex(0x6FA8F0),
            hex(0x3A78D8),
        )
    };
    let mut c = mix(top, bottom, v * 0.7 + u * 0.3);
    let dx = u - 0.5;
    let dy = (v - 0.5) * 0.5625;
    let r = (dx * dx + dy * dy).sqrt();
    let theta = dy.atan2(dx);
    let twist = theta * 4.0 + r * 14.0;
    let petal = (twist.sin() * 0.5 + 0.5).powf(1.6);
    let body = smooth(1.0 - (r / 0.46).clamp(0.0, 1.0));
    let inner = smooth(1.0 - (r / 0.20).clamp(0.0, 1.0));
    let shape = body * (0.35 + 0.65 * petal);
    c = mix(c, petal_a, shape * if light { 0.45 } else { 0.55 });
    c = mix(
        c,
        petal_b,
        inner * (0.4 + 0.6 * petal) * if light { 0.35 } else { 0.45 },
    );
    // A soft core, so the petals meet in a glow rather than a dark point.
    c = mix(
        c,
        petal_b,
        smooth(1.0 - r / 0.09) * if light { 0.30 } else { 0.40 },
    );
    mix(
        c,
        glow,
        radial(u, v, 0.5, 0.5, 0.62) * if light { 0.18 } else { 0.22 },
    )
}

/// The Island pair: a low island on the horizon and its light on calm water.
/// Dark is a deep night sea with a cool glow. Light is a muted dawn in dusty
/// blue-gray tones, kept soft so it is not bright.
fn island_pixel(u: f32, v: f32, dark: bool) -> [f32; 3] {
    let horizon = 0.64;
    let ridge = |u: f32| -> f32 {
        horizon
            - 0.040
            - 0.060 * (-((u - 0.54) / 0.17).powi(2)).exp()
            - 0.032 * (-((u - 0.31) / 0.065).powi(2)).exp()
            - 0.018 * (-((u - 0.79) / 0.075).powi(2)).exp()
    };
    let (sky_top, sky_bot, glow, ridge_col, ridge_lit, water_top, water_bot, ripple_col) = if dark {
        (
            hex(0x050A12),
            hex(0x143545),
            hex(0x3E8DA3),
            hex(0x07131C),
            hex(0x0D2330),
            hex(0x0B2634),
            hex(0x050C14),
            hex(0x4A9CB0),
        )
    } else {
        (
            hex(0x5B6E80),
            hex(0x93A4B2),
            hex(0xC6D1DA),
            hex(0x334453),
            hex(0x435768),
            hex(0x566B7D),
            hex(0x3D5061),
            hex(0xB6C4CF),
        )
    };
    if v < horizon {
        let t = (v / horizon).clamp(0.0, 1.0);
        let mut c = mix(sky_top, sky_bot, t.powf(1.15));
        let g = radial(u, v, 0.56, horizon - 0.02, 0.60);
        c = mix(c, glow, g * if dark { 0.36 } else { 0.30 });
        if !dark {
            // Thin, soft cloud bands in the dawn sky.
            let band = ((v * 26.0 + (u * 3.2).sin() * 0.8).sin() * 0.5 + 0.5).powf(4.0);
            c = mix(
                c,
                hex(0xD2DBE2),
                band * 0.10 * smooth((0.45 - (v - 0.26).abs()) * 4.0),
            );
        }
        let h = ridge(u);
        if v > h {
            let depth = ((v - h) / 0.03).clamp(0.0, 1.0);
            let lit = radial(u, v, 0.54, horizon, 0.30) * 0.6;
            let land = mix(ridge_col, ridge_lit, lit * smooth(depth));
            c = mix(c, land, smooth(depth));
        }
        c
    } else {
        let d = ((v - horizon) / (1.0 - horizon)).clamp(0.0, 1.0);
        let mut c = mix(water_top, water_bot, d);
        // A soft reflection of the sky glow on the water near the horizon.
        c = mix(
            c,
            glow,
            radial(u, v, 0.56, horizon + 0.02, 0.34) * if dark { 0.26 } else { 0.20 },
        );
        // A dark reflection of the island below the ridge.
        let refl = (-((u - 0.54) / 0.20).powi(2)).exp() * (1.0 - d * 1.4).clamp(0.0, 1.0);
        c = mix(c, ridge_col, refl * 0.50);
        // Calm horizontal ripples, fading away from the horizon.
        let wave = ((v * 70.0 + (u * 9.0).sin() * 1.1).sin() * 0.5 + 0.5).powf(2.0);
        let fade = smooth(1.0 - d / 0.45);
        c = mix(c, ripple_col, wave * fade * if dark { 0.16 } else { 0.13 });
        mix(
            c,
            glow,
            radial(u, v, 0.82, 0.42, 0.55) * if dark { 0.06 } else { 0.08 },
        )
    }
}

fn preset_pixel(slug: &str, u: f32, v: f32, x: u32, y: u32) -> [f32; 3] {
    match slug {
        "slate" => {
            let c = mix(hex(0x1E2933), hex(0x3C4A57), v);
            mix(c, hex(0x58718A), radial(u, v, 0.25, 0.2, 0.85) * 0.45)
        }
        // The old teal desktop is a flat color.
        "win31" | "win95" => hex(0x008080),
        // A quiet gray dither, as the System 7 desktop had. The 2 pixel checks
        // repeat every 4 pixels, so the pattern tiles without a seam.
        "sys7" => {
            if (x / 2 + y / 2).is_multiple_of(2) {
                hex(0xA8A8A8)
            } else {
                hex(0xB6B6B6)
            }
        }
        // Mac OS 8 and 9: deep indigo with a soft blue cloud swirl.
        "macos9" => {
            let base = mix(hex(0x141E4E), hex(0x3A4A96), v);
            let cloud = ((u * 5.0 + (v * 7.0).sin() * 0.6).sin() * 0.5 + 0.5)
                * radial(u, v, 0.62, 0.34, 0.72);
            mix(base, hex(0xB8C8F0), cloud * 0.40)
        }
        // Recent macOS: layered flowing curves in blue, purple and warm tones.
        "macos" => {
            let mut c = mix(hex(0x0A1238), hex(0x1B2F7A), v);
            let bands: [(f32, f32, f32, u32, u32); 4] = [
                (0.50, 0.10, 0.6, 0x2C4FC4, 0x5C7CE0),
                (0.60, 0.12, 2.1, 0x5A3AA8, 0xA864C8),
                (0.71, 0.09, 3.7, 0x9C4678, 0xD47A62),
                (0.83, 0.07, 5.0, 0xC67E48, 0xE0B078),
            ];
            for (base, amp, phase, top, bot) in bands {
                let edge = base
                    + amp * (u * 3.2 + phase).sin()
                    + amp * 0.4 * (u * 7.1 + phase * 1.7).sin();
                if v > edge {
                    let t = ((v - edge) / (1.0 - edge).max(0.01)).clamp(0.0, 1.0);
                    let band = mix(hex(top), hex(bot), t);
                    let blend = smooth(((v - edge) / 0.035).clamp(0.0, 1.0));
                    c = mix(c, band, blend * 0.85);
                }
            }
            mix(c, hex(0xFFD9B0), radial(u, v, 0.72, 0.70, 0.45) * 0.18)
        }
        // Windows XP "Bliss": one rounded green hill under a blue sky.
        "winxp" => {
            let crest = (-(u - 0.38).powi(2) / 0.18).exp();
            let hill = 0.64 - 0.16 * crest + 0.015 * (u * 9.0).sin();
            if v < hill {
                let sky = mix(hex(0x2C6BC9), hex(0xA6D2F2), (v / 0.68).powf(1.25));
                let mut c = sky;
                let cloud = (radial(u, v, 0.20, 0.20, 0.26) * 0.55
                    + radial(u, v, 0.31, 0.26, 0.20) * 0.45)
                    .clamp(0.0, 1.0);
                c = mix(c, hex(0xF2F8FF), smooth(cloud) * 0.50);
                let cloud2 = (radial(u, v, 0.74, 0.16, 0.24) * 0.55
                    + radial(u, v, 0.84, 0.21, 0.18) * 0.45)
                    .clamp(0.0, 1.0);
                mix(c, hex(0xF2F8FF), smooth(cloud2) * 0.35)
            } else {
                let depth = ((v - hill) / (1.0 - hill).max(0.01)).clamp(0.0, 1.0);
                let g = mix(hex(0x6DBF4C), hex(0x1E6B2E), depth);
                let sunlit = radial(u, v, 0.34, 0.55, 0.55) * 0.28;
                mix(g, hex(0xB4E070), sunlit)
            }
        }
        // Windows Vista "Aurora": soft blue and teal ribbons on deep navy.
        "vista" => {
            let mut c = mix(hex(0x02060F), hex(0x0A1E3A), v);
            let y1 = 0.34 + 0.16 * (u * 3.1 + 0.4).sin() + 0.05 * (u * 7.0 + 1.0).sin();
            let y2 = 0.58 + 0.13 * (u * 2.6 + 2.2).sin() + 0.04 * (u * 6.2 + 0.3).sin();
            let r1 = (-((v - y1) / 0.085).powi(2)).exp();
            let r2 = (-((v - y2) / 0.075).powi(2)).exp();
            c = mix(c, hex(0x2E9BE0), r1 * 0.42);
            c = mix(c, hex(0x3FC8A8), r2 * 0.28);
            mix(c, hex(0x8FD8FF), radial(u, v, 0.55, 0.55, 0.5) * 0.14)
        }
        // Windows 7 "Harmony": deep blue with soft light streaks fanning out
        // from the lower left, with a hint of the flag colors in the light.
        "win7" => {
            let mut c = mix(hex(0x061428), hex(0x0C3A6E), v * 0.9 + u * 0.1);
            let dx = u - 0.18;
            let dy = v - 1.05;
            let ang = dy.atan2(dx);
            let dist = (dx * dx + dy * dy).sqrt();
            let streak = ((ang * 14.0).sin() * 0.5 + 0.5).powf(3.0);
            let fall = (1.0 - dist * 0.9).clamp(0.0, 1.0);
            let glow = streak * fall * smooth((0.9 - v) * 1.6);
            c = mix(c, hex(0x4FA8E8), glow * 0.42);
            c = mix(
                c,
                hex(0xE8B45A),
                glow * radial(u, v, 0.30, 0.35, 0.5) * 0.16,
            );
            c = mix(
                c,
                hex(0x6FD08A),
                glow * radial(u, v, 0.55, 0.45, 0.5) * 0.14,
            );
            mix(c, hex(0x2E7FD0), radial(u, v, 0.72, 0.30, 0.65) * 0.28)
        }
        "win10dark" => hero_pixel(u, v, false),
        "win10light" => hero_pixel(u, v, true),
        "win11dark" => bloom_pixel(u, v, false),
        "win11light" => bloom_pixel(u, v, true),
        // GNOME: a calm dark blue and violet sweep.
        "gnome" => {
            let mut c = mix(hex(0x101A3C), hex(0x2B2A6E), v);
            let wave = (u * 2.2 + v * 1.4 + 0.6).sin() * 0.5 + 0.5;
            c = mix(c, hex(0x3A5BC0), smooth(wave) * 0.28);
            mix(c, hex(0x6A4FC8), radial(u, v, 0.72, 0.28, 0.65) * 0.25)
        }
        "mate" => {
            let mut c = mix(hex(0x113A36), hex(0x3E8C60), v);
            let wave = (u * 5.0 + (v * 4.0).sin() * 0.7).sin() * 0.5 + 0.5;
            c = mix(c, hex(0x7FCB88), wave * 0.22);
            mix(c, hex(0x1A6E7A), radial(u, v, 0.8, 0.2, 0.65) * 0.35)
        }
        // elementary: a quiet dusk valley with layering hills and soft light.
        "elementary" => {
            let mut c = mix(hex(0x1C3350), hex(0x4A7391), v);
            c = mix(c, hex(0xBFD6E6), radial(u, v, 0.72, 0.28, 0.35) * 0.32);
            let h1 = 0.70 + 0.05 * (u * 4.0 + 0.8).sin();
            let h2 = 0.80 + 0.04 * (u * 3.0 + 2.4).sin();
            if v > h1 {
                let t = ((v - h1) / (1.0 - h1).max(0.01)).clamp(0.0, 1.0);
                c = mix(hex(0x2A4A5C), hex(0x142A38), t);
            }
            if v > h2 {
                let t = ((v - h2) / (1.0 - h2).max(0.01)).clamp(0.0, 1.0);
                c = mix(hex(0x1C3444), hex(0x0C1E2A), t);
            }
            c
        }
        "beos" => {
            let band = (v * 7.0 + (u * 4.0).sin() * 0.55).sin() * 0.5 + 0.5;
            let mut c = mix(hex(0x071E42), hex(0x1761A8), v);
            c = mix(c, hex(0x59C6F2), smooth(band) * 0.32);
            mix(c, hex(0xE8F8FF), radial(u, v, 0.5, 0.55, 0.5) * 0.28)
        }
        // NeXTSTEP: a medium gray desk with a tiled beveled square pattern.
        "nextstep" => {
            let mut c = hex(0x3E3E3E);
            let tx = x % 64;
            let ty = y % 64;
            if tx == 0 || ty == 0 {
                c = mix(c, hex(0x6E6E6E), 0.55);
            }
            if tx == 1 || ty == 1 {
                c = mix(c, hex(0x565656), 0.5);
            }
            if tx == 63 || ty == 63 {
                c = mix(c, hex(0x242424), 0.6);
            }
            c
        }
        "cde" => {
            let mut c = mix(hex(0x2E6464), hex(0x7FA3A3), v);
            let diamond = ((u * 8.0 + v * 5.0).floor() + (u * 8.0 - v * 5.0).floor()) as i32;
            if diamond.rem_euclid(2) == 0 {
                c = mix(c, hex(0xA9C6C6), 0.18);
            }
            mix(c, hex(0xD8E8E8), radial(u, v, 0.5, 0.5, 0.7) * 0.18)
        }
        "amiga" => {
            let band = ((u + v * 0.6) * 3.5).rem_euclid(1.0);
            let base = mix(hex(0x9C9C9C), hex(0x787878), v);
            if band < 0.17 {
                mix(base, hex(0xFF7A00), 0.85)
            } else if band > 0.83 {
                mix(base, hex(0x0055AA), 0.85)
            } else {
                base
            }
        }
        "kde1" => {
            let mut c = mix(hex(0x154E7A), hex(0x3AA6A2), v);
            let dx = u - 0.5;
            let dy = (v - 0.5) * 0.5625;
            let d = (dx * dx + dy * dy).sqrt();
            let ring = smooth(1.0 - ((d - 0.24).abs() / 0.035));
            let teeth = if (dy.atan2(dx) * 12.0).sin() > 0.3 && (0.20..0.30).contains(&d) {
                1.0
            } else {
                0.0
            };
            c = mix(
                c,
                hex(0xD2ECF2),
                (ring * 0.45 + teeth * 0.30) * (1.0 - (d * 1.4).min(0.6)),
            );
            c
        }
        "side" => {
            let c = mix(hex(0x12172E), hex(0x3B2E6E), u * 0.35 + v * 0.65);
            mix(c, hex(0x7A6CE8), radial(u, v, 0.80, 0.40, 0.7) * 0.35)
        }
        "islanddark" => island_pixel(u, v, true),
        "islandlight" => island_pixel(u, v, false),
        // Gruvbox Dark: warm charcoal with an orange glow and an aqua corner.
        "gruvboxdark" => {
            let c = mix(hex(0x1D2021), hex(0x3C3836), u * 0.35 + v * 0.65);
            let warm = radial(u, v, 0.78, 0.22, 0.65) * 0.38;
            let cool = radial(u, v, 0.20, 0.75, 0.60) * 0.22;
            mix(mix(c, hex(0xD65D0E), warm), hex(0x458588), cool)
        }
        // Gruvbox Light: soft cream with a warm yellow glow and a sage corner.
        "gruvboxlight" => {
            let c = mix(hex(0xFBF1C7), hex(0xEBDBB2), u * 0.30 + v * 0.70);
            let warm = radial(u, v, 0.75, 0.25, 0.65) * 0.30;
            let cool = radial(u, v, 0.20, 0.78, 0.62) * 0.20;
            mix(mix(c, hex(0xD79921), warm), hex(0x689D6A), cool)
        }
        // Dracula: dusty purple-gray with pink and purple glows.
        "dracula" => {
            let c = mix(hex(0x282A36), hex(0x44475A), v);
            let pink = radial(u, v, 0.80, 0.22, 0.60) * 0.30;
            let purple = radial(u, v, 0.22, 0.78, 0.60) * 0.30;
            mix(mix(c, hex(0xFF79C6), pink), hex(0xBD93F9), purple)
        }
        // Minimal: one flat, dark slate color.
        "minimal" => hex(0x1E232A),
        "console" => {
            let mut c = mix(hex(0x050A06), hex(0x0A1A0E), v);
            if x.is_multiple_of(32) || y.is_multiple_of(32) {
                c = mix(c, hex(0x1E7A44), 0.25);
            }
            mix(c, hex(0x3CAE6A), radial(u, v, 0.5, 0.45, 0.6) * 0.15)
        }
        "work" => {
            let c = mix(hex(0x18222C), hex(0x2C4356), v);
            let warm = radial(u, v, 0.78, 0.25, 0.6) * 0.25;
            let cool = radial(u, v, 0.25, 0.75, 0.65) * 0.25;
            mix(mix(c, hex(0xE8B87A), warm), hex(0x6AA6D8), cool)
        }
        _ => hex(0x252A30),
    }
}

impl Module for WallpaperModule {
    fn kind(&self) -> &'static str {
        "wallpaper"
    }

    fn preferred_size(&self, dpi: i32) -> Option<crate::layout::Size> {
        Some(crate::layout::Size::Fixed(40 * dpi / 96))
    }

    fn configure(&mut self, _cfg: &BarCfg) {
        configure(crate::current_config().wallpaper);
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn pointer(&mut self, x: i32, y: i32) {
        let (offset, length) = (self.offset.get(), self.length.get());
        if length <= 0 {
            return;
        }
        let cfg = crate::current_bar();
        let horizontal = cfg.panel.edge.is_horizontal();
        let along = if horizontal { x } else { y };
        if along < offset || along >= offset + length {
            return;
        }
        let dpi =
            unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(crate::host::panel_hwnd()) } as i32;
        let scale = dpi.max(96) as f32 / 96.0;
        let inset = if cfg.panel.classic { 1.0 } else { 4.0 };
        let thick = (cfg.panel.thickness as f32 - 2.0 * inset).max(0.0);
        let (px, py, pw, ph) = if horizontal {
            (offset as f32 / scale, inset, length as f32 / scale, thick)
        } else {
            (inset, offset as f32 / scale, thick, length as f32 / scale)
        };
        let (sx, sy) =
            crate::host::to_screen((px * scale).round() as i32, (py * scale).round() as i32);
        let item = crate::tooltip::Item {
            x: sx,
            y: sy,
            width: (pw * scale).round() as i32,
            height: (ph * scale).round() as i32,
        };
        crate::tooltip::show(&tip_text(), item);
    }

    fn start(&mut self, ui: &PanelWindow) {
        crate::menu::wire();
        ui.global::<WallpaperState>().on_next(click);
        ui.global::<WallpaperState>()
            .on_context(crate::menu::show_wallpaper);
        self.timer
            .start(TimerMode::Repeated, Duration::from_secs(1), tick);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_wallpaper_draws() {
        for (slug, name) in PRESETS {
            let image = render_preset(slug, 64, 36);
            assert_eq!(image.dimensions(), (64, 36), "{name}");
            assert!(image.as_raw().iter().any(|b| *b != 0), "{name} is blank");
        }
    }

    #[test]
    fn slideshow_includes_builtins_only_when_asked() {
        let mut cfg = WallpaperCfg::default();
        assert!(list_slides(&cfg).is_empty());
        cfg.include_presets = true;
        assert_eq!(list_slides(&cfg).len(), PRESETS.len());
    }

    #[test]
    fn pictures_are_sorted_and_filtered() {
        let dir = std::env::temp_dir().join("officiumsera_test_wallpaper");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["b.JPG", "a.png", "notes.txt", "c.webp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let list = list_pictures(&dir.to_string_lossy());
        let names: Vec<String> = list
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["a.png", "b.JPG", "c.webp"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_solid_image_is_written_once_and_has_the_right_size() {
        let path = solid_image((0xFF, 0x80, 0x00), 64, 32).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        // BITMAPFILEHEADER: "BM", then the width and height in the info header.
        assert_eq!(&bytes[0..2], b"BM");
        let width = i32::from_le_bytes(bytes[18..22].try_into().unwrap());
        let height = i32::from_le_bytes(bytes[22..26].try_into().unwrap());
        assert_eq!((width, height), (64, 32));
        let again = solid_image((0xFF, 0x80, 0x00), 64, 32).unwrap();
        assert_eq!(path, again);
        let _ = std::fs::remove_file(path);
    }
}
