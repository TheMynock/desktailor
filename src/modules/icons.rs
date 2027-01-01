//! Getting an icon for a window and turning it into a `slint::Image`.
//!
//! Alpha trick: GDI can't reliably give us an alpha channel for every kind of
//! icon (old mask-style and modern 32-bit ones). So we draw the icon twice,
//! once on black and once on white. Drawn on black, the result is exactly the
//! premultiplied color. The difference between the two renders gives alpha.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, BOOL, FALSE, HANDLE, HWND, LPARAM, SIZE, TRUE, WPARAM,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{CoInitializeEx, IBindCtx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHDefExtractIconW, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::IconLook;

/// Ask the window for its icon, falling back to its window class.
fn find_icon(hwnd: HWND) -> Option<HICON> {
    unsafe {
        // WM_GETICON wParam: 1 = big, 2 = small (app-provided), 0 = small.
        for kind in [1usize, 2, 0] {
            let mut result: usize = 0;
            let ok = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(kind),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                50,
                Some(&mut result),
            );
            if ok.0 != 0 && result != 0 {
                return Some(HICON(result as *mut c_void));
            }
        }
        for index in [GCLP_HICON, GCLP_HICONSM] {
            let h = GetClassLongPtrW(hwnd, index);
            if h != 0 {
                return Some(HICON(h as *mut c_void));
            }
        }
    }
    None
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

// ---------------------------------------------------------------- UWP ------

struct ChildSearch {
    frame_pid: u32,
    found: Option<u32>,
}

/// Find the real app's CoreWindow inside the frame (it belongs to a different
/// process than the frame host) and remember its process id.
unsafe extern "system" fn enum_child(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut ChildSearch);
    if class_name(hwnd) == "Windows.UI.Core.CoreWindow" {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 && pid != search.frame_pid {
            search.found = Some(pid);
            return FALSE; // stop enumerating
        }
    }
    TRUE
}

/// Application User Model ID of the app shown in a UWP frame window.
fn uwp_aumid(frame: HWND) -> Option<String> {
    unsafe {
        let mut frame_pid = 0u32;
        GetWindowThreadProcessId(frame, Some(&mut frame_pid));
        let mut search = ChildSearch {
            frame_pid,
            found: None,
        };
        let _ = EnumChildWindows(
            frame,
            Some(enum_child),
            LPARAM(&mut search as *mut ChildSearch as isize),
        );
        let pid = search.found?;

        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 130]; // APPLICATION_USER_MODEL_ID_MAX_LENGTH
        let mut len = buf.len() as u32;
        let rc = GetApplicationUserModelId(process, &mut len, PWSTR(buf.as_mut_ptr()));
        let _ = CloseHandle(process);
        if rc.0 != 0 || len < 2 {
            return None;
        }
        Some(String::from_utf16_lossy(
            &buf[..(len as usize - 1).min(buf.len())],
        ))
    }
}

/// UWP apps (Calculator, Settings, ...) are hosted in an
/// `ApplicationFrameWindow` whose own icon is a generic placeholder, so for
/// those we look up the real app through the shell.
fn uwp_icon_raw(frame: HWND, px: i32) -> Option<RawIcon> {
    let aumid = uwp_aumid(frame)?;
    shell_image_raw(&format!("shell:AppsFolder\\{aumid}"), px)
}

/// The icon file and index a launcher path points at: the path itself, or
/// the icon file and index a shortcut names. A shortcut with its own icon
/// location keeps that icon; one without uses its program's first icon.
fn icon_file(name: &str) -> Option<(std::path::PathBuf, i32)> {
    let path = std::path::Path::new(name);
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    if ext == "lnk" {
        let (file, index) = crate::apps::shortcut_icon(path)?;
        return has_icon_resource(&file).then_some((file, index));
    }
    has_icon_resource(path).then(|| (path.to_path_buf(), 0))
}

/// True for the files `SHDefExtractIconW` can take an icon from.
fn has_icon_resource(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|ext| {
        matches!(
            ext.to_string_lossy().to_ascii_lowercase().as_str(),
            "exe" | "dll" | "ico" | "cpl"
        )
    })
}

/// Extract an icon straight from its program file. The shell keeps every icon
/// it hands out at 256 x 256 for as long as the process lives, so a file with
/// its own icon is read here instead. Returns `None` when the file has no icon
/// resource; the caller then asks the shell.
fn file_icon_raw(name: &str, px: i32) -> Option<RawIcon> {
    let (path, index) = icon_file(name)?;
    if !path.is_file() {
        return None;
    }
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let size = px.clamp(8, 256) as u32;
    let n = (size & 0xFFFF) | ((size & 0xFFFF) << 16);
    unsafe {
        let mut hicon = HICON::default();
        let result = SHDefExtractIconW(PCWSTR(wide.as_ptr()), index, 0, Some(&mut hicon), None, n);
        if result.is_err() || hicon.0.is_null() {
            return None;
        }
        let raw = hicon_to_raw(hicon, px);
        let _ = DestroyIcon(hicon);
        raw
    }
}

/// Ask the shell for an item's image as plain pixels that can cross threads
/// (the same source Alt-Tab and the Start menu use). Works for anything with
/// a shell parsing name. A Slint image cannot leave the thread that made it.
fn shell_image_raw(parsing_name: &str, px: i32) -> Option<RawIcon> {
    if let Some(raw) = file_icon_raw(parsing_name, px) {
        return Some(raw);
    }
    unsafe {
        let name = HSTRING::from(parsing_name);
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&name, None::<&IBindCtx>).ok()?;
        let hbm = factory
            .GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY)
            .ok()?;
        let image = hbitmap_to_raw(hbm);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        image
    }
}

/// An icon as premultiplied RGBA pixels, copied off the worker thread so the
/// bar's thread can make the Slint image.
#[derive(Clone)]
struct RawIcon {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl RawIcon {
    fn to_image(&self, look: IconLook) -> Image {
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(self.width, self.height);
        for (dst, p) in buf
            .make_mut_slice()
            .iter_mut()
            .zip(self.pixels.as_chunks::<4>().0)
        {
            *dst = pixel(p[0], p[1], p[2], p[3], look);
        }
        Image::from_rgba8_premultiplied(buf)
    }
}

/// The brightness of a premultiplied pixel, never more than its alpha.
fn luma(r: u8, g: u8, b: u8, a: u8) -> u8 {
    (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32)
        .round()
        .min(a as f32) as u8
}

/// The lightest shade of the single color that dark parts get: black parts
/// become 40 percent of the color, not black.
pub(crate) const TINT_FLOOR: f32 = 0.40;

/// One premultiplied pixel in the chosen look. Greyscale and single color
/// keep the brightness of the color, so the light and dark parts of the icon
/// stay; the alpha stays as it was. Single color draws the brightness in
/// shades of the chosen color: white parts become the color, and dark parts
/// become a darker shade of it. Two color draws dark parts in the dark color
/// and light parts in the light color.
fn pixel(r: u8, g: u8, b: u8, a: u8, look: IconLook) -> Rgba8Pixel {
    match look {
        IconLook::Color => Rgba8Pixel { r, g, b, a },
        IconLook::Greyscale => {
            let l = luma(r, g, b, a);
            Rgba8Pixel {
                r: l,
                g: l,
                b: l,
                a,
            }
        }
        IconLook::Tint(tr, tg, tb) => {
            let l = luma(r, g, b, a) as f32 / 255.0;
            let k = TINT_FLOOR + (1.0 - TINT_FLOOR) * l;
            let shade = |c: u8| ((c as f32 * k).round() as u8).min(a);
            Rgba8Pixel {
                r: shade(tr),
                g: shade(tg),
                b: shade(tb),
                a,
            }
        }
        IconLook::Duo {
            dark,
            light,
            contrast,
        } => {
            // Where the pixel sits between dark and light, from its brightness.
            let t = if a == 0 {
                0.0
            } else {
                luma(r, g, b, a) as f32 / a as f32
            };
            // Contrast sharpens the step around the middle: each 20 points
            // doubles it, so 0 blends smoothly and 100 makes a hard cut.
            let k = 2.0f32.powf(contrast as f32 / 20.0);
            let t = ((t - 0.5) * k + 0.5).clamp(0.0, 1.0);
            let alpha = a as f32 / 255.0;
            let mix = |d: u8, l: u8| {
                (((d as f32 * (1.0 - t) + l as f32 * t) * alpha).round() as u8).min(a)
            };
            Rgba8Pixel {
                r: mix(dark.0, light.0),
                g: mix(dark.1, light.1),
                b: mix(dark.2, light.2),
                a,
            }
        }
    }
}

// ------------------------------------------------ background icon lookups ---

/// A job for the icon worker thread.
enum IconJob {
    /// A shell item, keyed by its parsing name and pixel size.
    Shell { key: String, name: String, px: i32 },
    /// A window's icon, keyed by a number unique to that window.
    Window {
        token: u64,
        hwnd: isize,
        px: i32,
        last_try: bool,
    },
    /// A tray icon drawn again in a new style, keyed by the caller's number.
    Tray {
        key: u64,
        hicon: isize,
        hwnd: isize,
        px: i32,
        update: bool,
    },
}

/// Where a window icon lookup stands.
pub enum WindowIcon {
    /// The icon is ready.
    Ready(Image),
    /// The lookup gave nothing this time; the caller may ask again.
    Failed,
    /// The worker is still loading it.
    Pending,
}

/// Icons that a worker thread loads while the bar stays free.
struct ShellIcons {
    /// Finished shell lookups: the icon, or None when the shell gave nothing.
    done: HashMap<String, Option<RawIcon>>,
    /// Shell keys asked for, so the same icon is never queued twice.
    asked: HashSet<String>,
    /// Finished window lookups, waiting for the bar to take them.
    windows: HashMap<u64, Option<RawIcon>>,
    /// Window tokens whose lookup is in flight.
    window_asked: HashSet<u64>,
    /// Window tokens that went away; their late answers are dropped.
    dropped: HashSet<u64>,
    /// Finished tray redraws: the raw icon, and whether it is the icon the
    /// program gave (a `false` means it is a stand-in).
    tray_done: HashMap<u64, (Option<RawIcon>, bool)>,
    tx: Option<Sender<IconJob>>,
}

static SHELL_ICONS: OnceLock<Mutex<ShellIcons>> = OnceLock::new();
/// Goes up each time the worker finishes a batch, so the launcher and the task
/// list look again.
static SHELL_ICON_VERSION: AtomicU64 = AtomicU64::new(0);

fn shell_icons() -> &'static Mutex<ShellIcons> {
    SHELL_ICONS.get_or_init(|| {
        Mutex::new(ShellIcons {
            done: HashMap::new(),
            asked: HashSet::new(),
            windows: HashMap::new(),
            window_asked: HashSet::new(),
            dropped: HashSet::new(),
            tray_done: HashMap::new(),
            tx: None,
        })
    })
}

/// The cache key of a shell item: its name and the size asked for. The look is
/// not part of the key: the cache holds the icon's own colors, and `to_image`
/// draws them in the look in use. A new look then reuses the same entry
/// instead of keeping a second copy of every icon.
fn shell_key(parsing_name: &str, px: i32) -> String {
    format!("{px}|{parsing_name}")
}

/// Put one job on the worker, starting the worker the first time.
fn send_job(cache: &mut ShellIcons, job: IconJob) {
    if cache.tx.is_none() {
        let (tx, rx) = mpsc::channel::<IconJob>();
        if std::thread::Builder::new()
            .name("desktailor-icons".into())
            .spawn(move || shell_icon_worker(rx))
            .is_ok()
        {
            cache.tx = Some(tx);
        }
    }
    if let Some(tx) = &cache.tx {
        let _ = tx.send(job);
    }
}

/// Ask the worker thread for the icon of a shell item, without waiting.
/// Returns the icon when it is ready, or `None` while it loads. The worker
/// wakes the bar with `host::request_pump()` when a batch is done. `look`
/// changes the colors of the result.
pub fn shell_image_async(parsing_name: &str, px: i32, look: IconLook) -> Option<Image> {
    let key = shell_key(parsing_name, px);
    let mut cache = shell_icons().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = cache.done.get(&key) {
        return found.as_ref().map(|raw| raw.to_image(look));
    }
    if cache.asked.insert(key.clone()) {
        send_job(
            &mut cache,
            IconJob::Shell {
                key,
                name: parsing_name.to_string(),
                px,
            },
        );
    }
    None
}

/// The finished lookup for a shell item, or `None` while it is still running.
/// `look` changes the colors of the result.
pub fn shell_image_result(parsing_name: &str, px: i32, look: IconLook) -> Option<Option<Image>> {
    let key = shell_key(parsing_name, px);
    let cache = shell_icons().lock().unwrap_or_else(|e| e.into_inner());
    cache
        .done
        .get(&key)
        .map(|done| done.as_ref().map(|raw| raw.to_image(look)))
}

/// The icon of a window, loaded now on the caller's thread. The title module
/// uses it, because its window changes only when the focus changes.
pub fn window_icon_now(hwnd: HWND, px: i32, look: IconLook) -> Option<Image> {
    window_icon_raw(hwnd, px, true).map(|raw| raw.to_image(look))
}

/// Ask the worker thread for the icon of a window, without waiting. `token`
/// is a number that is unique to that window, so a late answer for a closed
/// window can never land on a new one that reuses the same handle.
pub fn window_icon_async(
    token: u64,
    hwnd: HWND,
    px: i32,
    last_try: bool,
    look: IconLook,
) -> WindowIcon {
    let mut cache = shell_icons().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(result) = cache.windows.remove(&token) {
        return match result {
            Some(raw) => WindowIcon::Ready(raw.to_image(look)),
            None => WindowIcon::Failed,
        };
    }
    if cache.window_asked.insert(token) {
        send_job(
            &mut cache,
            IconJob::Window {
                token,
                hwnd: hwnd.0 as isize,
                px,
                last_try,
            },
        );
    }
    WindowIcon::Pending
}

/// Ask the worker to draw a tray icon again, away from the bar's thread, so a
/// style change does not stop the bar and the mouse. `key` is the caller's
/// number for this icon. `update` draws the bar's own Windows Update icon.
pub fn tray_redraw_async(key: u64, hicon: isize, hwnd: HWND, px: i32, update: bool) {
    let mut cache = shell_icons().lock().unwrap_or_else(|e| e.into_inner());
    cache.tray_done.remove(&key);
    send_job(
        &mut cache,
        IconJob::Tray {
            key,
            hicon,
            hwnd: hwnd.0 as isize,
            px,
            update,
        },
    );
}

/// The finished tray redraw for `key`, or `None` while the worker still draws
/// it. `look` changes the colors of the result.
pub fn tray_redraw_result(key: u64, look: IconLook) -> Option<(Option<Image>, bool)> {
    let mut cache = shell_icons().lock().unwrap_or_else(|e| e.into_inner());
    cache
        .tray_done
        .remove(&key)
        .map(|(raw, own)| (raw.map(|raw| raw.to_image(look)), own))
}

/// The window closed: throw away its icon and any late answer for it.
pub fn forget_window_icon(token: u64) {
    let mut cache = shell_icons().lock().unwrap_or_else(|e| e.into_inner());
    cache.windows.remove(&token);
    if cache.window_asked.remove(&token) {
        cache.dropped.insert(token);
    }
}

/// Goes up each time the worker finishes a batch of icons.
pub fn shell_image_version() -> u64 {
    SHELL_ICON_VERSION.load(Ordering::Relaxed)
}

/// The icon of `hwnd` in raw pixels, loaded on the worker thread.
fn window_icon_raw(hwnd: HWND, px: i32, last_try: bool) -> Option<RawIcon> {
    if class_name(hwnd) == "ApplicationFrameWindow" {
        if let Some(raw) = uwp_icon_raw(hwnd, px) {
            return Some(raw);
        }
        if !last_try {
            return None;
        }
    }
    hicon_to_raw(find_icon(hwnd)?, px)
}

/// Load the asked-for icons in batches, off the bar's own thread. One shell
/// lookup costs a few milliseconds or more, so doing them on the bar's thread
/// made typing and the mouse stutter while the list warmed up.
fn shell_icon_worker(rx: mpsc::Receiver<IconJob>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while batch.len() < 16 {
            match rx.try_recv() {
                Ok(job) => batch.push(job),
                Err(_) => break,
            }
        }
        let mut shell_loaded = Vec::new();
        let mut window_loaded = Vec::new();
        let mut tray_loaded = Vec::new();
        for job in batch {
            match job {
                IconJob::Shell { key, name, px } => {
                    shell_loaded.push((key, shell_image_raw(&name, px)));
                }
                IconJob::Window {
                    token,
                    hwnd,
                    px,
                    last_try,
                } => {
                    let image = window_icon_raw(HWND(hwnd as *mut c_void), px, last_try);
                    window_loaded.push((token, image));
                }
                IconJob::Tray {
                    key,
                    hicon,
                    hwnd,
                    px,
                    update,
                } => {
                    let result = if update {
                        (update_raw(px), true)
                    } else {
                        tray_raw(hicon, HWND(hwnd as *mut c_void), px)
                    };
                    tray_loaded.push((key, result));
                }
            }
        }
        if let Ok(mut cache) = shell_icons().lock() {
            for (key, image) in shell_loaded {
                cache.done.insert(key, image);
            }
            for (token, image) in window_loaded {
                cache.window_asked.remove(&token);
                if cache.dropped.remove(&token) {
                    continue;
                }
                cache.windows.insert(token, image);
            }
            for (key, result) in tray_loaded {
                cache.tray_done.insert(key, result);
            }
        }
        SHELL_ICON_VERSION.fetch_add(1, Ordering::Release);
        crate::host::request_pump();
    }
}

/// 32-bit (premultiplied) HBITMAP from the shell -> raw pixels.
fn hbitmap_to_raw(hbm: HBITMAP) -> Option<RawIcon> {
    unsafe {
        let mut bm = BITMAP::default();
        let got = GetObjectW(
            HGDIOBJ(hbm.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut c_void),
        );
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        if got == 0 || w <= 0 || h <= 0 {
            return None;
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // ask for top-down rows whatever the source is
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = vec![0u8; (w as usize) * (h as usize) * 4];
        let screen = GetDC(None);
        let lines = GetDIBits(
            screen,
            hbm,
            0,
            h as u32,
            Some(data.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        if lines == 0 {
            return None;
        }

        // Some sources give opaque pixels with alpha left at 0; treat those
        // as fully opaque instead of drawing nothing.
        let no_alpha = data.as_chunks::<4>().0.iter().all(|p| p[3] == 0);

        let mut pixels = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for p in data.as_chunks::<4>().0 {
            // memory order is B, G, R, A
            let a = if no_alpha { 255 } else { p[3] };
            pixels.extend_from_slice(&[p[2].min(a), p[1].min(a), p[0].min(a), a]);
        }
        Some(RawIcon {
            width: w as u32,
            height: h as u32,
            pixels,
        })
    }
}

/// A tray icon from a notification message, as plain pixels. The handle
/// belongs to the app that added the icon, so drawing it can fail here; then
/// the program's own icon is used instead, and a generic icon after that.
///
/// The program's icon is a good fallback, but the window's own icon is not: for
/// a helper window it is often something else entirely (a keyboard, a folder).
/// Answers with the picture and whether it is the icon from the message (a
/// `false` means the picture is a stand-in).
fn tray_raw(hicon: isize, hwnd: HWND, px: i32) -> (Option<RawIcon>, bool) {
    if hicon != 0 {
        if let Some(raw) = hicon_to_raw(HICON(hicon as *mut c_void), px) {
            return (Some(raw), true);
        }
    }
    (program_raw(hwnd, px).or_else(|| default_raw(px)), false)
}

/// A tray icon from a notification message, drawn in `look`.
pub fn tray_icon(hicon: isize, hwnd: HWND, px: i32, look: IconLook) -> (Option<Image>, bool) {
    let (raw, own) = tray_raw(hicon, hwnd, px);
    (raw.map(|raw| raw.to_image(look)), own)
}

/// The icon of the program that owns `hwnd`.
/// The program file behind a window, if it can be read. This is also the name
/// a tray icon is known by when the order is saved.
pub fn program_path(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(process);
        if !ok || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn program_raw(hwnd: HWND, px: i32) -> Option<RawIcon> {
    shell_image_raw(&program_path(hwnd)?, px)
}

fn default_raw(px: i32) -> Option<RawIcon> {
    let hicon = unsafe { LoadIconW(None, IDI_APPLICATION).ok()? };
    hicon_to_raw(hicon, px)
}

/// Generic application icon, used when a window has none.
pub fn default_icon(px: i32, look: IconLook) -> Option<Image> {
    default_raw(px).map(|raw| raw.to_image(look))
}

/// The Windows Update icon for the tray: a blue circle with two white arrows
/// in a ring, as plain pixels. Windows shows its own update icon in Explorer's
/// tray, which is not a normal tray icon, so the bar draws one when an update
/// waits for a restart.
fn update_raw(px: i32) -> Option<RawIcon> {
    let n = px.max(8) as u32;
    let mut pixels = vec![0u8; (n as usize) * (n as usize) * 4];
    let c = n as f32 / 2.0;
    let r = c - 0.5;
    let blue = [0x0f, 0x6c, 0xbd];
    let white = [0xff, 0xff, 0xff];
    let arrow = |end_deg: f32| -> [(f32, f32); 3] {
        let a = end_deg.to_radians();
        let base_r = r * 0.65;
        let half = r * 0.24;
        let len = r * 0.62;
        let (ux, uy) = (a.cos(), a.sin());
        let (vx, vy) = (-a.sin(), a.cos());
        let (bx, by) = (base_r * ux, base_r * uy);
        [
            (bx - ux * half, by - uy * half),
            (bx + ux * half, by + uy * half),
            (bx + vx * len, by + vy * len),
        ]
    };
    let heads = [arrow(107.0), arrow(287.0)];
    for y in 0..n {
        for x in 0..n {
            let dx = x as f32 + 0.5 - c;
            let dy = y as f32 + 0.5 - c;
            let d = (dx * dx + dy * dy).sqrt();
            if d > r {
                continue;
            }
            let mut col = blue;
            let deg = dy.atan2(dx).to_degrees().rem_euclid(360.0);
            let in_arc = |center: f32| {
                let mut diff = (deg - center).abs();
                if diff > 180.0 {
                    diff = 360.0 - diff;
                }
                diff < 60.0
            };
            let ring = d > r * 0.50 && d < r * 0.78;
            let mut ink = ring && (in_arc(45.0) || in_arc(225.0));
            for [a, b, t] in heads {
                let d1 = (dx - b.0) * (a.1 - b.1) - (a.0 - b.0) * (dy - b.1);
                let d2 = (dx - t.0) * (b.1 - t.1) - (b.0 - t.0) * (dy - t.1);
                let d3 = (dx - a.0) * (t.1 - a.1) - (t.0 - a.0) * (dy - a.1);
                let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
                let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
                if !(neg && pos) {
                    ink = true;
                }
            }
            if ink {
                col = white;
            }
            let at = ((y * n + x) as usize) * 4;
            pixels[at] = col[0];
            pixels[at + 1] = col[1];
            pixels[at + 2] = col[2];
            pixels[at + 3] = 255;
        }
    }
    Some(RawIcon {
        width: n,
        height: n,
        pixels,
    })
}

/// The Windows Update icon for the tray, drawn in `look`.
pub fn update_icon(px: i32, look: IconLook) -> Option<Image> {
    update_raw(px).map(|raw| raw.to_image(look))
}

/// Two sample icons drawn in `look`, for the preview on the Icons page: a
/// colored picture and a grid of colored tiles. Each shows how the style
/// changes its colors.
pub fn preview_icons(look: IconLook, px: i32) -> Vec<Image> {
    let n = px.clamp(8, 128);
    vec![
        sample_icon(n, sample_landscape).to_image(look),
        sample_icon(n, sample_tiles).to_image(look),
    ]
}

/// One sample icon of `px` x `px` pixels, drawn by `f` on a 32 x 32 grid with
/// four samples per pixel, so the edges are soft.
fn sample_icon(px: i32, f: impl Fn(f32, f32) -> Option<[u8; 3]>) -> RawIcon {
    let n = px as usize;
    let scale = 32.0 / px as f32;
    let mut pixels = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let (mut r, mut g, mut b, mut hits) = (0u32, 0u32, 0u32, 0u32);
            for (ox, oy) in [(0.25f32, 0.25f32), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let nx = (x as f32 + ox) * scale;
                let ny = (y as f32 + oy) * scale;
                if let Some(c) = f(nx, ny) {
                    r += c[0] as u32;
                    g += c[1] as u32;
                    b += c[2] as u32;
                    hits += 1;
                }
            }
            if hits == 0 {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let a = (hits * 255 / 4) as u8;
            let rr = (r / hits) as u8;
            let gg = (g / hits) as u8;
            let bb = (b / hits) as u8;
            pixels.extend_from_slice(&[rr.min(a), gg.min(a), bb.min(a), a]);
        }
    }
    RawIcon {
        width: n as u32,
        height: n as u32,
        pixels,
    }
}

/// True when the point is inside a box with rounded corners, in the 32 x 32
/// grid of a sample icon.
fn in_round_box(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let cx = x.clamp(x0 + r, x1 - r);
    let cy = y.clamp(y0 + r, y1 - r);
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= r * r
}

/// A little picture: blue sky, a yellow sun and two green hills.
fn sample_landscape(nx: f32, ny: f32) -> Option<[u8; 3]> {
    if !in_round_box(nx, ny, 1.0, 1.0, 31.0, 31.0, 6.0) {
        return None;
    }
    let (dx, dy) = (nx - 21.5, ny - 10.0);
    if dx * dx + dy * dy <= 4.5 * 4.5 {
        return Some([0xFF, 0xD3, 0x4D]);
    }
    let (bx, by) = (nx - 24.0, ny - 34.0);
    if bx * bx + by * by <= 11.5 * 11.5 {
        return Some([0x1F, 0x7A, 0x3C]);
    }
    let (fx, fy) = (nx - 9.0, ny - 36.0);
    if fx * fx + fy * fy <= 16.0 * 16.0 {
        return Some([0x4C, 0xC0, 0x5A]);
    }
    let t = ((ny - 1.0) / 30.0).clamp(0.0, 1.0);
    let mix = |a: [u8; 3], b: [u8; 3]| -> [u8; 3] {
        [0, 1, 2].map(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
    };
    Some(mix([0x7C, 0xC4, 0xF7], [0x1E, 0x5E, 0xB8]))
}

/// Four colored tiles on a dark square.
fn sample_tiles(nx: f32, ny: f32) -> Option<[u8; 3]> {
    if !in_round_box(nx, ny, 1.0, 1.0, 31.0, 31.0, 6.0) {
        return None;
    }
    let tile = |ox: f32, oy: f32| in_round_box(nx, ny, ox, oy, ox + 9.0, oy + 9.0, 2.0);
    if tile(7.0, 7.0) {
        return Some([0xF2, 0x7B, 0x2C]);
    }
    if tile(16.0, 7.0) {
        return Some([0x4F, 0xC3, 0xF7]);
    }
    if tile(7.0, 16.0) {
        return Some([0xF5, 0xD1, 0x4A]);
    }
    if tile(16.0, 16.0) {
        return Some([0xFF, 0xFF, 0xFF]);
    }
    Some([0x2E, 0x3A, 0x52])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_cache_key_does_not_depend_on_the_look() {
        let key = shell_key("C:\\Program Files\\App.exe", 32);
        assert_eq!(key, shell_key("C:\\Program Files\\App.exe", 32));
        assert_ne!(key, shell_key("C:\\Program Files\\App.exe", 48));
        assert_ne!(key, shell_key("C:\\Program Files\\Other.exe", 32));
    }

    #[test]
    fn single_color_draws_shades_of_the_color() {
        // Opaque white: the full color.
        let white = pixel(255, 255, 255, 255, IconLook::Tint(0x30, 0x60, 0x90));
        assert_eq!(
            (white.r, white.g, white.b, white.a),
            (0x30, 0x60, 0x90, 255)
        );
        // Black: a dark shade of the color, not black.
        let black = pixel(0, 0, 0, 255, IconLook::Tint(0x30, 0x60, 0x90));
        assert_eq!((black.r, black.g, black.b), (19, 38, 58));
        // A darker gray sits between black and white.
        let dim = pixel(100, 100, 100, 255, IconLook::Tint(0x30, 0x60, 0x90));
        assert!(dim.r > black.r && dim.r < white.r);
        assert!(dim.b > black.b && dim.b < white.b);
        // A faint edge stays premultiplied: no channel passes the alpha.
        let faint = pixel(200, 200, 200, 200, IconLook::Tint(0x30, 0x60, 0x90));
        assert_eq!(faint.a, 200);
        assert!(faint.r <= 200 && faint.g <= 200 && faint.b <= 200);
        let edge = pixel(10, 10, 10, 4, IconLook::Tint(0xFF, 0xFF, 0xFF));
        assert!(edge.r <= edge.a && edge.g <= edge.a && edge.b <= edge.a);
    }

    #[test]
    fn two_color_draws_dark_and_light_parts_in_the_two_colors() {
        let look = IconLook::Duo {
            dark: (0x10, 0x20, 0x30),
            light: (0xE0, 0xD0, 0xC0),
            contrast: 50,
        };
        let dark = pixel(0, 0, 0, 255, look);
        assert_eq!((dark.r, dark.g, dark.b, dark.a), (0x10, 0x20, 0x30, 255));
        let light = pixel(255, 255, 255, 255, look);
        assert_eq!(
            (light.r, light.g, light.b, light.a),
            (0xE0, 0xD0, 0xC0, 255)
        );
        // A mid gray sits between the two.
        let mid = pixel(128, 128, 128, 255, look);
        assert!(mid.r > dark.r && mid.r < light.r);
        // Faint pixels keep their alpha and stay premultiplied.
        let edge = pixel(200, 200, 200, 100, look);
        assert_eq!(edge.a, 100);
        assert!(edge.r <= 100 && edge.g <= 100 && edge.b <= 100);
    }

    #[test]
    fn two_color_contrast_splits_the_middle() {
        let gray = pixel(
            100,
            100,
            100,
            255,
            IconLook::Duo {
                dark: (0, 0, 0),
                light: (255, 255, 255),
                contrast: 0,
            },
        );
        // No contrast: the brightness passes through as a blend.
        assert!((gray.r as i32 - 100).abs() <= 2);
        let split = pixel(
            100,
            100,
            100,
            255,
            IconLook::Duo {
                dark: (0, 0, 0),
                light: (255, 255, 255),
                contrast: 100,
            },
        );
        // Full contrast: a darker pixel goes all the way to the dark color.
        assert_eq!(split.r, 0);
        // Half contrast keeps a visible blend for a pixel near the middle,
        // while the same pixel stays near its brightness at zero contrast.
        let half = pixel(
            115,
            115,
            115,
            255,
            IconLook::Duo {
                dark: (0, 0, 0),
                light: (255, 255, 255),
                contrast: 50,
            },
        );
        let plain = pixel(
            115,
            115,
            115,
            255,
            IconLook::Duo {
                dark: (0, 0, 0),
                light: (255, 255, 255),
                contrast: 0,
            },
        );
        assert!((plain.r as i32 - 115).abs() <= 2);
        assert!(half.r > 30 && half.r < 80, "half contrast: {}", half.r);
        let bright = pixel(
            160,
            160,
            160,
            255,
            IconLook::Duo {
                dark: (0, 0, 0),
                light: (255, 255, 255),
                contrast: 100,
            },
        );
        assert_eq!(bright.r, 255);
    }

    #[test]
    fn preview_draws_both_samples_in_the_look() {
        let color = preview_icons(IconLook::Color, 32);
        let grey = preview_icons(IconLook::Greyscale, 32);
        let tint = preview_icons(IconLook::Tint(0xE0, 0x40, 0x40), 32);
        assert_eq!(color.len(), 2);
        assert_eq!(grey.len(), 2);
        assert_eq!(tint.len(), 2);
        let pixels = |img: &Image| -> Vec<u8> {
            img.to_rgba8()
                .expect("premultiplied RGBA image")
                .as_bytes()
                .to_vec()
        };
        // Color keeps different channels apart; grey keeps them equal.
        let c = pixels(&color[0]);
        let g = pixels(&grey[0]);
        assert!(c.chunks(4).any(|p| p[0] != p[2]));
        assert!(g.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2]));
        // Single color has a red stronger than blue on the lit parts.
        let t = pixels(&tint[0]);
        assert!(t.chunks(4).any(|p| p[3] > 128 && p[0] > p[2]));
    }
}

/// Draw an icon at `px` x `px`, as premultiplied RGBA pixels.
fn hicon_to_raw(hicon: HICON, px: i32) -> Option<RawIcon> {
    if px <= 0 {
        return None;
    }
    let n = (px as usize) * (px as usize);

    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: px,
                biHeight: -px, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = match CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0)
        {
            Ok(d) if !bits.is_null() => d,
            _ => {
                let _ = DeleteDC(mem);
                ReleaseDC(None, screen);
                return None;
            }
        };
        let old = SelectObject(mem, HGDIOBJ(dib.0));
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, n);

        // Render on black.
        pixels.fill(0xFF00_0000);
        let drew_black =
            DrawIconEx(mem, 0, 0, hicon, px, px, 0, HBRUSH::default(), DI_NORMAL).is_ok();
        let _ = GdiFlush();
        let black: Vec<u32> = pixels.to_vec();

        // Render on white.
        pixels.fill(0xFFFF_FFFF);
        let drew_white =
            DrawIconEx(mem, 0, 0, hicon, px, px, 0, HBRUSH::default(), DI_NORMAL).is_ok();
        let _ = GdiFlush();
        let white: Vec<u32> = pixels.to_vec();

        SelectObject(mem, old);
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);

        if !(drew_black && drew_white) {
            return None;
        }

        let mut pixels = Vec::with_capacity(n * 4);
        for (&b, &w) in black.iter().zip(&white) {
            // 0xAARRGGBB
            let (br, bg, bb) = ((b >> 16) & 0xFF, (b >> 8) & 0xFF, b & 0xFF);
            let (wr, wg, wb) = ((w >> 16) & 0xFF, (w >> 8) & 0xFF, w & 0xFF);
            let alpha = |bc: u32, wc: u32| 255i32 - (wc as i32 - bc as i32);
            let a = alpha(br, wr)
                .max(alpha(bg, wg))
                .max(alpha(bb, wb))
                .clamp(0, 255) as u32;
            pixels.extend_from_slice(&[br.min(a) as u8, bg.min(a) as u8, bb.min(a) as u8, a as u8]);
        }
        Some(RawIcon {
            width: px as u32,
            height: px as u32,
            pixels,
        })
    }
}
