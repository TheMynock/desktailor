//! Getting an icon for a window and turning it into a `slint::Image`.
//!
//! Alpha trick: GDI can't reliably give us an alpha channel for every kind of
//! icon (old mask-style and modern 32-bit ones). So we draw the icon twice,
//! once on black and once on white. Drawn on black, the result is exactly the
//! premultiplied color. The difference between the two renders gives alpha.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use windows::core::{HSTRING, PWSTR};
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
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::*;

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

/// The icon of `hwnd` rendered at `px` x `px` device pixels.
///
/// UWP apps (Calculator, Settings, ...) are hosted in an
/// `ApplicationFrameWindow` whose own icon is a generic placeholder, so for
/// those we look up the real app through the shell. We only accept the
/// placeholder on `last_try`, so a window whose real app hasn't appeared yet
/// gets retried instead of being stuck with the wrong icon.
pub fn window_icon(hwnd: HWND, px: i32, last_try: bool) -> Option<Image> {
    if class_name(hwnd) == "ApplicationFrameWindow" {
        if let Some(img) = uwp_icon(hwnd, px) {
            return Some(img);
        }
        if !last_try {
            return None;
        }
    }
    hicon_to_image(find_icon(hwnd)?, px)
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

fn uwp_icon(frame: HWND, px: i32) -> Option<Image> {
    let aumid = uwp_aumid(frame)?;
    shell_image(&format!("shell:AppsFolder\\{aumid}"), px)
}

/// Ask the shell for an item's image (the same source Alt-Tab and the Start
/// menu use). Works for anything with a shell parsing name.
pub fn shell_image(parsing_name: &str, px: i32) -> Option<Image> {
    shell_image_raw(parsing_name, px).map(|raw| raw.to_image())
}

/// The same lookup as `shell_image`, as plain pixels that can cross threads.
/// A Slint image cannot leave the thread that made it.
fn shell_image_raw(parsing_name: &str, px: i32) -> Option<RawIcon> {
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
    fn to_image(&self) -> Image {
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(self.width, self.height);
        for (dst, p) in buf
            .make_mut_slice()
            .iter_mut()
            .zip(self.pixels.as_chunks::<4>().0)
        {
            *dst = Rgba8Pixel {
                r: p[0],
                g: p[1],
                b: p[2],
                a: p[3],
            };
        }
        Image::from_rgba8_premultiplied(buf)
    }
}

// ------------------------------------------------ background icon lookups ---

/// Shell icons that a worker thread loads while the bar stays free. Keyed by
/// the shell parsing name; the first size asked for wins.
struct ShellIcons {
    /// Finished lookups: the icon, or None when the shell gave nothing.
    done: HashMap<String, Option<RawIcon>>,
    /// Names asked for, so the same icon is never queued twice.
    asked: HashSet<String>,
    tx: Option<Sender<(String, i32)>>,
}

static SHELL_ICONS: OnceLock<Mutex<ShellIcons>> = OnceLock::new();
/// Goes up each time the worker finishes a batch, so the launcher looks again.
static SHELL_ICON_VERSION: AtomicU64 = AtomicU64::new(0);

fn shell_icons() -> &'static Mutex<ShellIcons> {
    SHELL_ICONS.get_or_init(|| {
        Mutex::new(ShellIcons {
            done: HashMap::new(),
            asked: HashSet::new(),
            tx: None,
        })
    })
}

/// Ask the worker thread for the icon of a shell item, without waiting.
/// Returns the icon when it is ready, or `None` while it loads. The worker
/// wakes the bar with `host::request_pump()` when a batch is done.
pub fn shell_image_async(parsing_name: &str, px: i32) -> Option<Image> {
    let mut cache = shell_icons().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = cache.done.get(parsing_name) {
        return found.as_ref().map(|raw| raw.to_image());
    }
    if cache.asked.insert(parsing_name.to_string()) {
        if cache.tx.is_none() {
            let (tx, rx) = mpsc::channel::<(String, i32)>();
            if std::thread::Builder::new()
                .name("desktailor-icons".into())
                .spawn(move || shell_icon_worker(rx))
                .is_ok()
            {
                cache.tx = Some(tx);
            }
        }
        if let Some(tx) = &cache.tx {
            let _ = tx.send((parsing_name.to_string(), px));
        }
    }
    None
}

/// The finished lookup for a shell item, or `None` while it is still running.
pub fn shell_image_result(parsing_name: &str) -> Option<Option<Image>> {
    let cache = shell_icons().lock().unwrap_or_else(|e| e.into_inner());
    cache
        .done
        .get(parsing_name)
        .map(|done| done.as_ref().map(|raw| raw.to_image()))
}

/// Goes up each time the worker finishes a batch of icons.
pub fn shell_image_version() -> u64 {
    SHELL_ICON_VERSION.load(Ordering::Relaxed)
}

/// Load the asked-for icons in batches, off the bar's own thread. One shell
/// lookup costs a few milliseconds or more, so doing them on the bar's thread
/// made typing and the mouse stutter while the list warmed up.
fn shell_icon_worker(rx: mpsc::Receiver<(String, i32)>) {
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
        let mut loaded = Vec::new();
        for (name, px) in batch {
            let image = shell_image_raw(&name, px);
            loaded.push((name, image));
        }
        if let Ok(mut cache) = shell_icons().lock() {
            for (name, image) in loaded {
                cache.done.insert(name, image);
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

/// A tray icon from a notification message. The handle belongs to the app that
/// added the icon, so drawing it can fail here; then the program's own icon is
/// used instead, and a generic icon after that.
///
/// The program's icon is a good fallback, but the window's own icon is not: for
/// a helper window it is often something else entirely (a keyboard, a folder).
/// Answers with the picture, and whether it is the icon from the message (a
/// `false` means the picture is a stand-in).
pub fn tray_icon(hicon: isize, hwnd: HWND, px: i32) -> (Option<Image>, bool) {
    if hicon != 0 {
        if let Some(image) = hicon_to_image(HICON(hicon as *mut c_void), px) {
            return (Some(image), true);
        }
    }
    (program_icon(hwnd, px).or_else(|| default_icon(px)), false)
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

fn program_icon(hwnd: HWND, px: i32) -> Option<Image> {
    shell_image(&program_path(hwnd)?, px)
}

/// Generic application icon, used when a window has none.
pub fn default_icon(px: i32) -> Option<Image> {
    let hicon = unsafe { LoadIconW(None, IDI_APPLICATION).ok()? };
    hicon_to_image(hicon, px)
}

fn hicon_to_image(hicon: HICON, px: i32) -> Option<Image> {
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

        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(px as u32, px as u32);
        for ((dst, &b), &w) in buf.make_mut_slice().iter_mut().zip(&black).zip(&white) {
            // 0xAARRGGBB
            let (br, bg, bb) = ((b >> 16) & 0xFF, (b >> 8) & 0xFF, b & 0xFF);
            let (wr, wg, wb) = ((w >> 16) & 0xFF, (w >> 8) & 0xFF, w & 0xFF);
            let alpha = |bc: u32, wc: u32| 255i32 - (wc as i32 - bc as i32);
            let a = alpha(br, wr)
                .max(alpha(bg, wg))
                .max(alpha(bb, wb))
                .clamp(0, 255) as u32;
            *dst = Rgba8Pixel {
                r: br.min(a) as u8,
                g: bg.min(a) as u8,
                b: bb.min(a) as u8,
                a: a as u8,
            };
        }
        Some(Image::from_rgba8_premultiplied(buf))
    }
}
