//! Windows light and dark mode, and the accent color.
//!
//! Windows keeps the mode choice in two values under the user's registry:
//! `AppsUseLightTheme` for apps (and the title bars of their windows) and
//! `SystemUsesLightTheme` for the Windows shell (and its taskbar). 1 is light
//! and 0 is dark. A switch writes both values and tells every window that the
//! colors changed. Microsoft does not document this as a public interface, so
//! a switch that fails opens the Colors page of Windows Settings instead.
//!
//! The accent color comes from the layout, from Windows, or from the current
//! wallpaper picture. Desktailor only reads the color; it never changes the
//! Windows accent.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, ERROR_SUCCESS, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::System::Registry::{
    RegCloseKey, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_DWORD, RRF_RT_REG_DWORD,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    SendNotifyMessageW, HWND_BROADCAST, SW_SHOWNORMAL, WM_SETTINGCHANGE,
};

/// The key that holds the two mode values, under the current user.
const PERSONALIZE: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

/// The accent color used when Windows gives no usable one: Desktailor's blue.
pub const FALLBACK_ACCENT: (u8, u8, u8) = (0x3D, 0xAE, 0xE9);

/// Where the accent color comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AccentSource {
    Layout,
    Windows,
    Wallpaper,
}

/// The accent source of the config in use.
pub fn accent_source() -> AccentSource {
    match crate::config::file_config().theme.accent_source() {
        "windows" => AccentSource::Windows,
        "wallpaper" => AccentSource::Wallpaper,
        _ => AccentSource::Layout,
    }
}

fn value(name: PCWSTR) -> Option<u32> {
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    (r == ERROR_SUCCESS).then_some(data)
}

/// True when Windows is set to the light mode for apps and title bars. A
/// missing value means light, which is the Windows default.
pub fn apps_light() -> bool {
    value(w!("AppsUseLightTheme"))
        .map(|v| v != 0)
        .unwrap_or(true)
}

/// True when Windows is set to the light mode for the Windows shell and its
/// taskbar. A missing value means dark, which is the Windows default.
pub fn system_light() -> bool {
    value(w!("SystemUsesLightTheme"))
        .map(|v| v != 0)
        .unwrap_or(false)
}

/// Both Windows modes: (Windows shell mode is light, app mode is light).
pub fn modes() -> (bool, bool) {
    (system_light(), apps_light())
}

fn write(name: PCWSTR, light: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, PERSONALIZE, 0, KEY_SET_VALUE, &mut key)
            .ok()
            .map_err(|e| format!("{e}"))?;
        let data: u32 = if light { 1 } else { 0 };
        let bytes = data.to_le_bytes();
        let res = RegSetValueExW(key, name, 0, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(key);
        res.ok().map_err(|e| format!("{e}"))
    }
}

/// Switch Windows to light or dark mode: both the app mode and the Windows
/// mode, the same two values the Colors page of Windows Settings writes.
pub fn switch_mode(light: bool) -> Result<(), String> {
    write(w!("AppsUseLightTheme"), light)
        .map_err(|e| format!("the app mode could not be set: {e}"))?;
    write(w!("SystemUsesLightTheme"), light)
        .map_err(|e| format!("the Windows mode could not be set: {e}"))?;
    broadcast_change();
    Ok(())
}

/// Tell the windows that the colors changed, as Windows Settings does after a
/// switch. `SendNotifyMessageW` hands the message to each window and returns
/// at once, so a window that is busy does not hold up the caller. The text
/// pointer must stay valid while the message is delivered, so it is a static
/// string literal.
pub fn broadcast_change() {
    let param = w!("ImmersiveColorSet");
    unsafe {
        let _ = SendNotifyMessageW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(param.0 as isize),
        );
    }
}

/// Open the Colors page of Windows Settings, for when a switch fails.
pub fn open_color_settings() {
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:colors"),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// The Windows accent color from DWM as red, green, blue. Uses the DWM
/// colorization color, in 0xAARRGGBB form; a missing or fully transparent
/// value falls back to the app's blue.
pub fn windows_accent_rgb() -> (u8, u8, u8) {
    let mut color = 0u32;
    let mut opaque = BOOL(0);
    let result = unsafe { DwmGetColorizationColor(&mut color, &mut opaque) };
    if result.is_ok() {
        if let Some(rgb) = accent_from_argb(color) {
            return rgb;
        }
    }
    FALLBACK_ACCENT
}

/// The accent color in use: the layout's own color, the Windows accent color,
/// or a prominent color from the current wallpaper. A missing layout color
/// falls back to the Windows accent color, and then to the app's blue.
pub fn accent_rgb() -> (u8, u8, u8) {
    let cfg = crate::config::file_config();
    let layout = crate::config::parse_color(&cfg.theme.accent);
    match accent_source() {
        AccentSource::Windows => windows_accent_rgb(),
        AccentSource::Wallpaper => wallpaper_accent()
            .or(layout)
            .unwrap_or_else(windows_accent_rgb),
        AccentSource::Layout => layout.unwrap_or_else(windows_accent_rgb),
    }
}

/// The RGB part of an 0xAARRGGBB accent color, or None when it is fully
/// transparent.
fn accent_from_argb(argb: u32) -> Option<(u8, u8, u8)> {
    if argb >> 24 == 0 {
        return None;
    }
    Some((
        ((argb >> 16) & 0xFF) as u8,
        ((argb >> 8) & 0xFF) as u8,
        (argb & 0xFF) as u8,
    ))
}

/// The accent color in use as 0xRRGGBB, for the title bar skins.
pub fn accent_word() -> u32 {
    let (r, g, b) = accent_rgb();
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// What the wallpaper module put on the main screen: a picture file or a
/// solid color.
enum WallpaperHint {
    Picture(PathBuf),
    Solid((u8, u8, u8)),
}

/// The cached color of the current wallpaper picture.
struct WallpaperCache {
    /// Key of the picture the color came from.
    key: String,
    color: Option<(u8, u8, u8)>,
    /// True after the picture at `key` has been decoded, even if it failed.
    checked: bool,
    loading: bool,
    last_check: Option<Instant>,
    active: bool,
    stale: bool,
    /// The picture the wallpaper module just set, for a fast first sample.
    hint: Option<WallpaperHint>,
    /// Quick retries left while Windows writes a new picture.
    retries: u8,
}

fn wallpaper_cache() -> &'static Mutex<WallpaperCache> {
    static CACHE: OnceLock<Mutex<WallpaperCache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(WallpaperCache {
            key: String::new(),
            color: None,
            checked: false,
            loading: false,
            last_check: None,
            active: false,
            stale: false,
            hint: None,
            retries: 0,
        })
    })
}

/// The prominent color of the current wallpaper picture, when it is ready.
pub fn wallpaper_accent() -> Option<(u8, u8, u8)> {
    wallpaper_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .color
}

/// The wallpaper module put a picture or a solid color on the main screen.
/// Remember it, so the accent can be sampled from that picture itself without
/// waiting for Windows to write its transcoded copy.
pub fn wallpaper_applied(picture: Option<PathBuf>, color: Option<(u8, u8, u8)>) {
    let hint = match (picture, color) {
        (Some(picture), _) => Some(WallpaperHint::Picture(picture)),
        (None, Some(color)) => Some(WallpaperHint::Solid(color)),
        (None, None) => None,
    };
    let mut cache = wallpaper_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.stale = true;
    // Keep the hint also while another accent source is in use: the picture
    // stays on the desktop, and a switch to Wallpaper then samples it at once.
    if hint.is_some() {
        cache.hint = hint;
    }
}

/// Ask for a fresh sample of the current wallpaper picture when the accent
/// follows the wallpaper. The image decode runs on a worker thread, so the
/// main thread never waits for the picture. A picture the wallpaper module
/// just set is sampled from its own file; otherwise the path is looked at
/// every couple of seconds, which finds a wallpaper change made outside
/// Desktailor, such as a Windows slideshow.
pub fn refresh_wallpaper_accent() {
    let wallpaper_on = accent_source() == AccentSource::Wallpaper;
    let mut cache = wallpaper_cache().lock().unwrap_or_else(|e| e.into_inner());
    if !wallpaper_on {
        cache.active = false;
        cache.stale = false;
        return;
    }
    if cache.loading {
        return;
    }
    let activating = !cache.active;
    cache.active = true;
    let stale = cache.stale;
    let due = activating
        || stale
        || cache.hint.is_some()
        || cache
            .last_check
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(1500));
    if !due {
        return;
    }
    cache.stale = false;
    cache.last_check = Some(Instant::now());
    let hint = cache.hint.take();
    // A solid color is the accent itself: no picture to read.
    if let Some(WallpaperHint::Solid(rgb)) = hint {
        cache.color = Some(rgb);
        cache.checked = true;
        cache.key = format!("solid:{:02X}{:02X}{:02X}", rgb.0, rgb.1, rgb.2);
        cache.retries = 0;
        return;
    }
    let hint_path = match hint {
        Some(WallpaperHint::Picture(path)) => Some(path),
        _ => None,
    };
    cache.loading = true;
    cache.retries = 0;
    // The window handle is not Send, so keep it as a number for the thread.
    let hwnd = crate::bar_hwnd(0).0 as isize;
    drop(cache);
    std::thread::spawn(move || {
        // Sample the picture the wallpaper module just set, or ask Windows
        // which picture the main screen shows now. The lookup runs on this
        // worker: the shell's wallpaper object can wait while the desktop
        // changes. Decode while the old color stays in use, so the accent
        // changes once when the new picture is ready.
        let path = hint_path
            .filter(|path| path.is_file())
            .or_else(crate::modules::wallpaper::current_picture_path);
        let Some(path) = path else {
            // Windows gave no picture path (a solid color made outside the
            // program, or it is busy changing the desktop). Keep the color in
            // use; the timer looks again.
            let mut cache = wallpaper_cache().lock().unwrap_or_else(|e| e.into_inner());
            cache.loading = false;
            return;
        };
        let key = wallpaper_key(&path);
        {
            let mut cache = wallpaper_cache().lock().unwrap_or_else(|e| e.into_inner());
            let more = cache.active && (cache.stale || cache.hint.is_some());
            if more {
                // A newer wallpaper arrived: let its request run now.
                cache.checked = false;
                cache.key.clear();
                cache.loading = false;
                drop(cache);
                crate::post_theme_check(hwnd);
                return;
            }
            if cache.checked && cache.key == key && cache.color.is_some() {
                cache.loading = false;
                return;
            }
        }
        let decode = Instant::now();
        let color = dominant_accent(&path);
        let decode_ms = decode.elapsed().as_millis();
        if decode_ms >= 300 {
            crate::warn!("accent: sampled {} in {decode_ms} ms", path.display());
        }
        // A file that changes while it is read can give a mixed or failed
        // decode: do not use that color.
        let after = wallpaper_key(&path);
        let (changed, retry_ms) = {
            let mut cache = wallpaper_cache().lock().unwrap_or_else(|e| e.into_inner());
            cache.loading = false;
            let more = cache.active && (cache.stale || cache.hint.is_some());
            let mut changed = false;
            let mut retry_ms: Option<u64> = None;
            if !cache.active {
                // The accent no longer follows the wallpaper: keep the color
                // for when it does, and hide the new key from its check.
                if let Some(rgb) = color {
                    cache.color = Some(rgb);
                    cache.key = key;
                    cache.checked = true;
                }
                return;
            } else if more {
                // A newer wallpaper arrived while this one is decoding.
                cache.checked = false;
                retry_ms = Some(0);
            } else if after != key {
                // Windows replaced the file while it was being read.
                cache.checked = false;
                cache.retries = cache.retries.saturating_add(1);
                if cache.retries <= 4 {
                    retry_ms = Some(200);
                }
            } else if let Some(rgb) = color {
                // A resized or recompressed copy of the same picture can give
                // a slightly different sample: keep the color in use when the
                // difference would not be seen.
                let same = cache.color.is_some_and(|old| same_accent(old, rgb));
                if !same {
                    changed = cache.color != Some(rgb);
                    cache.color = Some(rgb);
                }
                cache.key = key;
                cache.checked = true;
                cache.retries = 0;
            } else {
                // The picture could not be read. Keep the color in use and
                // try a few times, in case the file is still being written.
                cache.checked = false;
                cache.retries = cache.retries.saturating_add(1);
                if cache.retries <= 3 {
                    retry_ms = Some(200);
                } else {
                    cache.checked = true;
                    cache.key = key;
                }
            }
            if retry_ms.is_some() {
                cache.stale = true;
            }
            (changed, retry_ms)
        };
        if retry_ms.is_some() || changed {
            if let Some(ms) = retry_ms {
                if ms > 0 {
                    std::thread::sleep(Duration::from_millis(ms));
                }
            }
            crate::post_theme_check(hwnd);
        }
    });
}

/// A cache key for the wallpaper file: the path plus its size and write time,
/// because Windows replaces the picture behind the same path when the
/// wallpaper changes. The path is compared without case, as Windows does.
fn wallpaper_key(path: &Path) -> String {
    let text = path.to_string_lossy().to_lowercase();
    let Ok(meta) = std::fs::metadata(path) else {
        return text;
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{text}|{}|{mtime}", meta.len())
}

/// The prominent color of a wallpaper picture file. The picture is shrunk to
/// a small copy first, which is all the color sampling needs.
fn dominant_accent(path: &Path) -> Option<(u8, u8, u8)> {
    // A transcoded or cached wallpaper can have no file extension, so ask
    // the reader to find the format from the file contents.
    let image = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .thumbnail(256, 256)
        .to_rgba8();
    Some(dominant_color(
        image.as_raw(),
        image.width(),
        image.height(),
    ))
}

/// The prominent color of RGBA pixels. Samples up to a 64-pixel grid and
/// picks the color bucket with the most weight. Vivid pixels count more than
/// gray ones, so a small bright area can win over a large plain one. Very dark
/// results are lifted so the color still reads as a highlight.
pub fn dominant_color(rgba: &[u8], width: u32, height: u32) -> (u8, u8, u8) {
    if width == 0 || height == 0 || rgba.len() < 4 {
        return FALLBACK_ACCENT;
    }
    let step = ((width.max(height) / 64).max(1)) as usize;
    let mut buckets: HashMap<u32, (u64, u64, u64, u64)> = HashMap::new();
    let mut sum_a = 0u64;
    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    for y in (0..height as usize).step_by(step) {
        for x in (0..width as usize).step_by(step) {
            let i = (y * width as usize + x) * 4;
            let a = rgba[i + 3] as u64;
            if a < 32 {
                continue;
            }
            let (r, g, b) = (rgba[i] as u64, rgba[i + 1] as u64, rgba[i + 2] as u64);
            sum_a += a;
            sum_r += r * a;
            sum_g += g * a;
            sum_b += b * a;
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let sat = max - min;
            let luma = (r * 3 + g * 6 + b) / 10;
            // Near-black and near-white gray pixels are left out, unless the
            // picture holds nothing else.
            if sat < 16 && !(28..=232).contains(&luma) {
                continue;
            }
            let weight = a * (40 + sat);
            let key = ((r >> 4) << 8) | ((g >> 4) << 4) | (b >> 4);
            let entry = buckets.entry(key as u32).or_insert((0, 0, 0, 0));
            entry.0 += weight;
            entry.1 += r * weight;
            entry.2 += g * weight;
            entry.3 += b * weight;
        }
    }
    // Equal weights pick the same bucket every time.
    if let Some((_, (w, r, g, b))) = buckets.into_iter().max_by_key(|(key, e)| (e.0, *key)) {
        if let (Some(r), Some(g), Some(b)) = (r.checked_div(w), g.checked_div(w), b.checked_div(w))
        {
            return usable_accent((r as u8, g as u8, b as u8));
        }
    }
    if let (Some(r), Some(g), Some(b)) = (
        sum_r.checked_div(sum_a),
        sum_g.checked_div(sum_a),
        sum_b.checked_div(sum_a),
    ) {
        return usable_accent((r as u8, g as u8, b as u8));
    }
    FALLBACK_ACCENT
}

/// Two accent colors are the same when every channel is this close. A small
/// difference comes from a resampled or recompressed copy of a picture, not
/// from a new color.
const SAME_ACCENT: u8 = 16;

fn same_accent(a: (u8, u8, u8), b: (u8, u8, u8)) -> bool {
    a.0.abs_diff(b.0) <= SAME_ACCENT
        && a.1.abs_diff(b.1) <= SAME_ACCENT
        && a.2.abs_diff(b.2) <= SAME_ACCENT
}

/// Lift a very dark color so it still reads as a highlight.
fn usable_accent((r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
    let luma = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
    if luma >= 0.16 {
        return (r, g, b);
    }
    let k = ((0.34 - luma) / (1.0 - luma)).clamp(0.0, 1.0);
    let lift = |c: u8| -> u8 {
        (c as f32 + (255.0 - c as f32) * k)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    (lift(r), lift(g), lift(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slightly_different_sample_keeps_the_color_in_use() {
        assert!(same_accent((0x44, 0x6C, 0x97), (0x3F, 0x64, 0x8C)));
        assert!(same_accent((0x65, 0x65, 0x65), (0x5D, 0x5D, 0x5D)));
        assert!(!same_accent((0x44, 0x6C, 0x97), (0x97, 0x6C, 0x44)));
    }

    #[test]
    fn the_accent_color_falls_back_when_windows_gives_none() {
        assert_eq!(accent_from_argb(0x00000000), None);
        assert_eq!(accent_from_argb(0xC43DAEE9), Some((0x3D, 0xAE, 0xE9)));
        assert_eq!(accent_from_argb(0xFFBFBFBF), Some((0xBF, 0xBF, 0xBF)));
    }

    #[test]
    fn the_prominent_wallpaper_color_picks_the_vivid_area() {
        // A mostly black picture with a bright orange block: the block wins.
        let mut pixels = vec![0u8, 0, 0, 255].repeat(32 * 32);
        for y in 0..4 {
            for x in 0..4 {
                let i = (y * 32 + x) * 4;
                pixels[i] = 0xFE;
                pixels[i + 1] = 0x80;
                pixels[i + 2] = 0x19;
            }
        }
        let (r, g, b) = dominant_color(&pixels, 32, 32);
        assert!(
            r > 200 && (g as i32) > 100 && g < 180 && b < 80,
            "{r} {g} {b}"
        );
        // Every pixel the same blue: the result is that blue.
        let blue = vec![0x3Du8, 0xAE, 0xE9, 255].repeat(16 * 16);
        assert_eq!(dominant_color(&blue, 16, 16), (0x3D, 0xAE, 0xE9));
        // A very dark color is lifted so it reads as a highlight.
        let dark = vec![1u8, 2, 3, 255].repeat(8 * 8);
        let (r, g, b) = dominant_color(&dark, 8, 8);
        assert!(r > 1 && g > 2 && b > 3);
    }
}
