//! Screenshot quick action: open the Windows snip overlay, then save the snip
//! that Windows puts on the clipboard to Pictures\Screenshots as a PNG. This
//! gives a file even when Snipping Tool's own automatic saving is off.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardOwner, GetClipboardSequenceNumber, OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// How long the watcher waits for a snip, in seconds.
const WAIT_SECS: u64 = 60;
/// The newest screenshot request. A newer request makes an older watcher
/// stop, so two quick clicks never save the same snip twice.
static REQUEST: AtomicU64 = AtomicU64::new(0);

/// Open the Windows snip overlay and save the result when it comes back on
/// the clipboard.
pub fn take() {
    let dir = screenshots_dir();
    let before = dir.as_ref().map(|d| list_files(d)).unwrap_or_default();
    let seq = unsafe { GetClipboardSequenceNumber() };
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-screenclip:"),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
    let request = REQUEST.fetch_add(1, Ordering::SeqCst) + 1;
    let spawned = std::thread::Builder::new()
        .name("desktailor-shot".into())
        .spawn(move || watch(seq, before, dir, request));
    if let Err(e) = spawned {
        crate::warn!("screenshot: could not start the watcher: {e}");
    }
}

/// The folder Snipping Tool and Explorer use for screenshots.
fn screenshots_dir() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")?;
    Some(PathBuf::from(home).join("Pictures").join("Screenshots"))
}

/// The PNG file names in a folder now.
fn list_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    name.ends_with(".png").then_some(name)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Wait for the next picture on the clipboard and save it, unless a newer
/// request has taken over.
fn watch(mut seq: u32, before: Vec<String>, dir: Option<PathBuf>, request: u64) {
    let start = Instant::now();
    let superseded = || REQUEST.load(Ordering::SeqCst) != request;
    while start.elapsed() < Duration::from_secs(WAIT_SECS) {
        if superseded() {
            return;
        }
        std::thread::sleep(Duration::from_millis(120));
        let now = unsafe { GetClipboardSequenceNumber() };
        if now == seq {
            continue;
        }
        seq = now;
        let Some((w, h, rgba)) = read_snip() else {
            continue;
        };
        // Snipping Tool may also save the snip itself. Wait a moment, and skip
        // our copy when a new file shows up in the folder.
        std::thread::sleep(Duration::from_millis(900));
        if superseded() {
            return;
        }
        if let Some(d) = &dir {
            if list_files(d).iter().any(|name| !before.contains(name)) {
                return;
            }
        }
        if let Err(e) = save_png(&rgba, w, h, dir.as_deref()) {
            crate::warn!("screenshot: could not save the picture: {e}");
        }
        return;
    }
}

/// The program that owns the clipboard, when it is a program we can name and
/// it is not the Windows snip tool. A cancel puts nothing on the clipboard,
/// and a later copy from another app gives its name here. No owner and an
/// owner we cannot name both give `None`: Windows can put a snip on the
/// clipboard without an owner window.
fn other_owner() -> Option<String> {
    let Ok(hwnd) = (unsafe { GetClipboardOwner() }) else {
        return None;
    };
    let path = crate::modules::icons::program_path(hwnd)?;
    (!is_snip_program(&path)).then_some(path)
}

/// True when an executable path belongs to the Windows snip tool.
fn is_snip_program(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit(['\\', '/']).next().unwrap_or(lower.as_str());
    let stem = name.strip_suffix(".exe").unwrap_or(name);
    matches!(
        stem,
        "snippingtool"
            | "snippingtoolapp"
            | "screenclippinghost"
            | "screensketch"
            | "capturepicker"
            // Newer Windows runs the snip overlay inside a service host, so
            // the clipboard owner is svchost.exe, not SnippingTool.exe.
            | "svchost"
    )
}

/// Read the picture on the clipboard, retrying while another program holds
/// the clipboard open or the snip tool is still writing it.
fn read_snip() -> Option<(u32, u32, Vec<u8>)> {
    for _ in 0..40 {
        if let Some(other) = other_owner() {
            crate::warn!("screenshot: ignored a picture copied by {other}");
            return None;
        }
        if let Some(dib) = unsafe { read_dib() } {
            match parse_dib(&dib) {
                Some(pic) => return Some(pic),
                None => {
                    crate::warn!("screenshot: the clipboard picture has an unknown format");
                    return None;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    None
}

/// The bitmap bytes on the clipboard. The clipboard must not be open.
unsafe fn read_dib() -> Option<Vec<u8>> {
    if OpenClipboard(None).is_err() {
        return None;
    }
    let mut found = None;
    for format in [CF_DIB, CF_DIBV5] {
        let Ok(handle) = GetClipboardData(format) else {
            continue;
        };
        let mem = HGLOBAL(handle.0);
        let size = GlobalSize(mem);
        if !(40..=MAX_BYTES).contains(&size) {
            continue;
        }
        let ptr = GlobalLock(mem) as *const u8;
        if ptr.is_null() {
            continue;
        }
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        let _ = GlobalUnlock(mem);
        found = Some(bytes);
        break;
    }
    let _ = CloseClipboard();
    found
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(o)?, *b.get(o + 1)?]))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *b.get(o)?,
        *b.get(o + 1)?,
        *b.get(o + 2)?,
        *b.get(o + 3)?,
    ]))
}

fn i32_at(b: &[u8], o: usize) -> Option<i32> {
    u32_at(b, o).map(|v| v as i32)
}

/// One channel of a masked pixel, scaled to 0 ... 255.
fn channel(value: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    let part = (value & mask) >> shift;
    ((part as u64 * 255) / max as u64) as u8
}

/// Turn a clipboard DIB (`CF_DIB` or `CF_DIBV5`) into top-down RGBA pixels.
fn parse_dib(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if dib.len() < 40 {
        return None;
    }
    let header = u32_at(dib, 0)? as usize;
    if header < 40 || header > dib.len() {
        return None;
    }
    let width = i32_at(dib, 4)?;
    let height = i32_at(dib, 8)?;
    if width <= 0 || height == 0 || width > 32768 || height.unsigned_abs() > 32768 {
        return None;
    }
    if u16_at(dib, 12)? != 1 {
        return None;
    }
    let bpp = u16_at(dib, 14)?;
    let compression = u32_at(dib, 16)?;
    let w = width as u32;
    let h = height.unsigned_abs();

    let (masks, data_off) = match compression {
        0 => (None, header),
        3 | 6 => {
            let base = if header >= 52 { 40 } else { header };
            let r = u32_at(dib, base)?;
            let g = u32_at(dib, base + 4)?;
            let b = u32_at(dib, base + 8)?;
            let extra = if header == 40 && compression == 6 { 16 } else { 12 };
            let off = if header == 40 {
                40 + extra
            } else {
                header
            };
            (Some((r, g, b)), off)
        }
        _ => return None,
    };
    if !matches!(bpp, 16 | 24 | 32) {
        return None;
    }
    if masks.is_none() && !matches!(bpp, 24 | 32) {
        return None;
    }

    let stride = (w as usize * bpp as usize).div_ceil(32) * 4;
    let total = stride.checked_mul(h as usize)?;
    if data_off.checked_add(total)? > dib.len() {
        return None;
    }
    let src = &dib[data_off..data_off + total];
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    let row_bytes = w as usize * 4;
    for row in 0..h as usize {
        let sy = if height > 0 { h as usize - 1 - row } else { row };
        let line = &src[sy * stride..sy * stride + stride];
        let drow = &mut out[row * row_bytes..(row + 1) * row_bytes];
        for x in 0..w as usize {
            let (r, g, b) = match (bpp, masks) {
                (32, None) => {
                    let p = &line[x * 4..x * 4 + 4];
                    (p[2], p[1], p[0])
                }
                (24, None) => {
                    let p = &line[x * 3..x * 3 + 3];
                    (p[2], p[1], p[0])
                }
                (32, Some((mr, mg, mb))) => {
                    let v = u32_at(line, x * 4)?;
                    (channel(v, mr), channel(v, mg), channel(v, mb))
                }
                (16, Some((mr, mg, mb))) => {
                    let v = u16_at(line, x * 2)? as u32;
                    (channel(v, mr), channel(v, mg), channel(v, mb))
                }
                _ => return None,
            };
            drow[x * 4] = r;
            drow[x * 4 + 1] = g;
            drow[x * 4 + 2] = b;
            drow[x * 4 + 3] = 255;
        }
    }
    Some((w, h, out))
}

/// The name Windows gives an automatic screenshot.
fn file_stem() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "Screenshot {:04}-{:02}-{:02} {:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

fn save_png(rgba: &[u8], w: u32, h: u32, dir: Option<&Path>) -> Result<PathBuf, String> {
    let dir = dir.ok_or_else(|| "the Pictures folder is not known".to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let stem = file_stem();
    let mut path = dir.join(format!("{stem}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}).png"));
        n += 1;
    }
    let img = image::RgbaImage::from_raw(w, h, rgba.to_vec())
        .ok_or_else(|| "the picture size does not match its pixels".to_string())?;
    image::DynamicImage::ImageRgba8(img)
        .save(&path)
        .map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_pixels(header: &[u8], pixels: &[u8]) -> Vec<u8> {
        let mut out = header.to_vec();
        out.extend_from_slice(pixels);
        out
    }

    fn info_header(width: i32, height: i32, bpp: u16, comp: u32) -> Vec<u8> {
        let mut h = vec![0u8; 40];
        h[0..4].copy_from_slice(&40u32.to_le_bytes());
        h[4..8].copy_from_slice(&(width as u32).to_le_bytes());
        h[8..12].copy_from_slice(&(height as u32).to_le_bytes());
        h[12..14].copy_from_slice(&1u16.to_le_bytes());
        h[14..16].copy_from_slice(&bpp.to_le_bytes());
        h[16..20].copy_from_slice(&comp.to_le_bytes());
        h
    }

    #[test]
    fn a_24_bit_bottom_up_dib_is_turned_over() {
        let mut pixels = Vec::new();
        // Bottom row: blue, green. Top row: red, white.
        pixels.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0]);
        pixels.extend_from_slice(&[0, 0, 255, 255, 255, 255, 0, 0]);
        let d = with_pixels(&info_header(2, 2, 24, 0), &pixels);
        let (w, h, rgba) = parse_dib(&d).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[255, 255, 255, 255]);
        assert_eq!(&rgba[8..12], &[0, 0, 255, 255]);
        assert_eq!(&rgba[12..16], &[0, 255, 0, 255]);
    }

    #[test]
    fn a_32_bit_top_down_dib_keeps_its_row_order() {
        let mut pixels = Vec::new();
        pixels.extend_from_slice(&[10, 20, 30, 0]);
        pixels.extend_from_slice(&[1, 2, 3, 0]);
        let d = with_pixels(&info_header(1, -2, 32, 0), &pixels);
        let (w, h, rgba) = parse_dib(&d).unwrap();
        assert_eq!((w, h), (1, 2));
        assert_eq!(&rgba[0..4], &[30, 20, 10, 255]);
        assert_eq!(&rgba[4..8], &[3, 2, 1, 255]);
    }

    #[test]
    fn a_16_bit_565_dib_uses_its_masks() {
        let mut header = info_header(1, 1, 16, 3);
        header.extend_from_slice(&0xF800u32.to_le_bytes());
        header.extend_from_slice(&0x07E0u32.to_le_bytes());
        header.extend_from_slice(&0x001Fu32.to_le_bytes());
        // Red 31, green 63, blue 0, then two padding bytes for the 32-bit row.
        let mut pixels = 0xF800u16.to_le_bytes().to_vec();
        pixels.extend_from_slice(&[0, 0]);
        let d = with_pixels(&header, &pixels);
        let (_, _, rgba) = parse_dib(&d).unwrap();
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn a_short_dib_is_refused() {
        assert!(parse_dib(&[0u8; 12]).is_none());
        let d = with_pixels(&info_header(10, 10, 24, 0), &[0u8; 4]);
        assert!(parse_dib(&d).is_none());
    }

    #[test]
    fn only_snip_tool_programs_own_a_snip() {
        assert!(is_snip_program(r"C:\Program Files\Snipping Tool\SnippingTool.exe"));
        assert!(is_snip_program(r"C:\Windows\SystemApps\ScreenClippingHost.exe"));
        assert!(is_snip_program(
            r"C:\Windows\SystemApps\Microsoft.Windows.CapturePicker_cw5n1h2txyewy\CapturePicker.exe"
        ));
        assert!(is_snip_program("screensketch.EXE"));
        assert!(is_snip_program(r"C:\Windows\System32\svchost.exe"));
        assert!(!is_snip_program(r"C:\Program Files\Mozilla Firefox\firefox.exe"));
        assert!(!is_snip_program(r"C:\Windows\explorer.exe"));
        assert!(!is_snip_program("snippingtool.exe.bak"));
    }
}
