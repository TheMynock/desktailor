//! Mouse cursors: the schemes Windows has, and a few built-in sets.
//!
//! Windows keeps cursor schemes in the registry: `HKCU\Control Panel\Cursors`
//! holds the cursors in use, and the `Schemes` keys under HKLM and HKCU hold
//! every installed scheme as a comma-separated list of 15 cursor files.
//! Applying a scheme writes its files into the current values and sends
//! `SPI_SETCURSORS`, so the change shows at once.
//!
//! The built-in sets are original drawings made by this program, not copies
//! of any operating system's cursors. They are written as 32x32 `.cur` files
//! into the config folder the first time the cursor page opens.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ,
    REG_VALUE_TYPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETCURSORS,
};

/// The 15 cursor roles, in the order Windows stores them in a scheme string
/// and in the values under `HKCU\Control Panel\Cursors`.
pub const ROLES: [&str; 15] = [
    "Arrow",
    "Help",
    "AppStarting",
    "Wait",
    "Crosshair",
    "IBeam",
    "NWPen",
    "No",
    "SizeNS",
    "SizeWE",
    "SizeNWSE",
    "SizeNESW",
    "SizeAll",
    "UpArrow",
    "Hand",
];

const CURSORS_KEY: PCWSTR = w!("Control Panel\\Cursors");
const HKCU_SCHEMES: PCWSTR = w!("Control Panel\\Cursors\\Schemes");
const HKLM_SCHEMES: PCWSTR =
    w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Control Panel\\Cursors\\Schemes");

/// One choice on the cursor page.
#[derive(Clone)]
pub struct Scheme {
    pub name: String,
    /// The 15 cursor files, in ROLES order. None means "Windows Default":
    /// remove the custom values and let Windows use its own cursors.
    paths: Option<Vec<String>>,
    /// A small PNG of the arrow cursor, shown beside the Apply button.
    pub preview: Option<PathBuf>,
}

/// The last read of the schemes. Shared, so a background job can fill it and
/// the settings window does not read the registry on its draw thread.
static SCHEMES: Mutex<Option<(Vec<Scheme>, Vec<Scheme>)>> = Mutex::new(None);

fn cached() -> (Vec<Scheme>, Vec<Scheme>) {
    let mut slot = SCHEMES.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(build_schemes());
    }
    slot.clone().unwrap_or_default()
}

/// The built-in choices: the Windows reset first, then the original sets.
pub fn builtins() -> Vec<Scheme> {
    cached().0
}

/// The schemes installed on this computer.
pub fn installed() -> Vec<Scheme> {
    cached().1
}

/// Read everything again: a new scheme may have been installed while the bar
/// runs.
pub fn refresh() {
    let fresh = build_schemes();
    *SCHEMES.lock().unwrap_or_else(|e| e.into_inner()) = Some(fresh);
}

/// Decoded pixels of a preview strip: the row image without a PNG decode on
/// the UI thread.
#[derive(Clone)]
pub struct PreviewPixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct CachedPreview {
    path: PathBuf,
    len: u64,
    modified: u128,
    pixels: Arc<PreviewPixels>,
}

static PREVIEW_PIXELS: Mutex<Vec<CachedPreview>> = Mutex::new(Vec::new());

/// Read a preview PNG from the cache, or decode it once. Keyed by path, file
/// size and changed time, so a new preview replaces the old one.
pub fn preview_pixels(path: &Path) -> Option<Arc<PreviewPixels>> {
    let meta = std::fs::metadata(path).ok()?;
    let len = meta.len();
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    {
        let cache = PREVIEW_PIXELS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache
            .iter()
            .find(|p| p.path == path && p.len == len && p.modified == modified)
        {
            return Some(entry.pixels.clone());
        }
    }
    let file = image::open(path).ok()?.to_rgba8();
    let (width, height) = file.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let pixels = Arc::new(PreviewPixels {
        width,
        height,
        rgba: file.into_raw(),
    });
    let mut cache = PREVIEW_PIXELS.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= 160 {
        cache.remove(0);
    }
    cache.push(CachedPreview {
        path: path.to_path_buf(),
        len,
        modified,
        pixels: pixels.clone(),
    });
    Some(pixels)
}

/// The name of the scheme in use, as Windows stores it in the default value.
pub fn current_name() -> String {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, CURSORS_KEY, 0, KEY_READ, &mut key).is_err() {
            return "Windows Default".to_string();
        }
        let name =
            read_string(key, PCWSTR::null()).unwrap_or_else(|| "Windows Default".to_string());
        let _ = RegCloseKey(key);
        name
    }
}

/// Apply the named scheme. An empty name, or a name that is no longer
/// installed, puts the Windows default cursors back.
pub fn apply_named(name: &str) -> Result<(), String> {
    let (builtin, installed) = cached();
    let key = name.trim();
    let chosen = if key.is_empty() {
        builtin.first()
    } else {
        builtin
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(key))
            .or_else(|| installed.iter().find(|s| s.name.eq_ignore_ascii_case(key)))
            .or_else(|| builtin.first())
    };
    let Some(scheme) = chosen else {
        return Err("no such cursor scheme".to_string());
    };
    apply(scheme)
}

fn apply(scheme: &Scheme) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let open = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            CURSORS_KEY,
            0,
            KEY_READ | KEY_SET_VALUE,
            &mut key,
        );
        if open != ERROR_SUCCESS {
            return Err(format!("could not open the cursor settings: {open:?}"));
        }
        match &scheme.paths {
            None => {
                // Windows Default: remove the values, so Windows uses its own
                // cursors again.
                for role in ROLES {
                    let name = wide(role);
                    let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
                }
            }
            Some(paths) => {
                for (i, role) in ROLES.iter().enumerate() {
                    let name = wide(role);
                    let path = paths.get(i).map(|s| s.trim()).unwrap_or("");
                    if path.is_empty() {
                        let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
                    } else if !write_string(key, PCWSTR(name.as_ptr()), path, REG_EXPAND_SZ) {
                        let _ = RegCloseKey(key);
                        return Err(format!("could not set the cursor {role}"));
                    }
                }
            }
        }
        let _ = write_string(key, PCWSTR::null(), &scheme.name, REG_SZ);
        let _ = RegCloseKey(key);
    }
    unsafe {
        // Windows sometimes returns FALSE after it has changed the cursors.
        // A zero error code or ERROR_ALREADY_EXISTS means the new cursors are
        // in place, so only a real error stops the change.
        let result = SystemParametersInfoW(
            SPI_SETCURSORS,
            0,
            None,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        );
        if let Err(e) = result {
            if !benign_cursor_error(e.code().0) {
                return Err(format!("Windows could not change the cursors: {e}"));
            }
        }
    }
    Ok(())
}

/// True for the error codes that `SPI_SETCURSORS` reports after it has
/// already changed the cursors: 0 and `ERROR_ALREADY_EXISTS` (0x800700B7).
fn benign_cursor_error(code: i32) -> bool {
    code == 0 || code == 0x8007_00B7u32 as i32
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn write_string(key: HKEY, name: PCWSTR, text: &str, kind: REG_VALUE_TYPE) -> bool {
    let data: Vec<u8> = text
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(|u| u.to_le_bytes())
        .collect();
    unsafe { RegSetValueExW(key, name, 0, kind, Some(&data)) }.is_ok()
}

fn decode_utf16(data: &[u8]) -> Option<String> {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let units: Vec<u16> = units.into_iter().take_while(|u| *u != 0).collect();
    if units.is_empty() {
        None
    } else {
        Some(String::from_utf16_lossy(&units))
    }
}

fn read_string(key: HKEY, name: PCWSTR) -> Option<String> {
    unsafe {
        let mut len = 0u32;
        let mut kind = REG_SZ;
        if RegQueryValueExW(key, name, None, Some(&mut kind), None, Some(&mut len)).is_err()
            || len == 0
        {
            return None;
        }
        let mut data = vec![0u8; len as usize];
        let mut read = len;
        if RegQueryValueExW(
            key,
            name,
            None,
            Some(&mut kind),
            Some(data.as_mut_ptr()),
            Some(&mut read),
        )
        .is_err()
        {
            return None;
        }
        data.truncate(read as usize);
        decode_utf16(&data)
    }
}

/// The scheme values of one `Schemes` key: each name and its 15 files.
fn read_schemes(root: HKEY, path: PCWSTR) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(root, path, 0, KEY_READ, &mut key).is_err() {
            return out;
        }
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 256];
            let mut name_len = name.len() as u32;
            let status: WIN32_ERROR = RegEnumValueW(
                key,
                index,
                PWSTR(name.as_mut_ptr()),
                &mut name_len,
                None,
                None,
                None,
                None,
            );
            index += 1;
            if status != ERROR_SUCCESS {
                break;
            }
            let name = String::from_utf16_lossy(&name[..name_len as usize]);
            if name.is_empty() {
                continue;
            }
            let name_w = wide(&name);
            let Some(value) = read_string(key, PCWSTR(name_w.as_ptr())) else {
                continue;
            };
            let paths: Vec<String> = value.split(',').map(|p| p.trim().to_string()).collect();
            if paths.iter().any(|p| !p.is_empty()) {
                out.push((name, paths));
            }
        }
        let _ = RegCloseKey(key);
    }
    out
}

fn build_schemes() -> (Vec<Scheme>, Vec<Scheme>) {
    let mut builtin = Vec::new();
    builtin.push(Scheme {
        name: "Windows Default (reset)".to_string(),
        paths: None,
        preview: write_default_preview(),
    });
    for set in builtin_sets() {
        let Some(paths) = write_builtin_set(&set) else {
            continue;
        };
        builtin.push(Scheme {
            name: set.name.to_string(),
            paths: Some(paths),
            preview: write_builtin_preview(&set),
        });
    }
    let mut seen: Vec<String> = builtin.iter().map(|s| s.name.to_lowercase()).collect();
    let mut installed = Vec::new();
    for (root, path) in [
        (HKEY_LOCAL_MACHINE, HKLM_SCHEMES),
        (HKEY_CURRENT_USER, HKCU_SCHEMES),
    ] {
        for (name, paths) in read_schemes(root, path) {
            if !seen.contains(&name.to_lowercase()) {
                seen.push(name.to_lowercase());
                let preview = installed_preview(&name, &paths);
                installed.push(Scheme {
                    name,
                    paths: Some(paths),
                    preview,
                });
            }
        }
    }
    installed.sort_by_key(|s| s.name.to_lowercase());
    (builtin, installed)
}

// ------------------------------------------------------------ built-in ---- //

/// The colours and shadow of one built-in cursor set.
struct CursorStyle {
    name: &'static str,
    slug: &'static str,
    /// Fill colour, RGBA.
    fill: [u8; 4],
    /// Outline colour, RGBA.
    outline: [u8; 4],
    /// Drop shadow colour, RGBA. None means no shadow.
    shadow: Option<[u8; 4]>,
    /// Shadow offset in pixels.
    shadow_offset: i32,
    /// Arrow shape: classic wide arrow or the slimmer Mac-like one.
    slim_arrow: bool,
}

fn builtin_sets() -> Vec<CursorStyle> {
    vec![
        CursorStyle {
            name: "Windows 3.1 style",
            slug: "win31",
            fill: [255, 255, 255, 255],
            outline: [0, 0, 0, 255],
            shadow: None,
            shadow_offset: 0,
            slim_arrow: false,
        },
        CursorStyle {
            name: "System 7 style",
            slug: "sys7",
            fill: [0, 0, 0, 255],
            outline: [255, 255, 255, 255],
            shadow: None,
            shadow_offset: 0,
            slim_arrow: true,
        },
        CursorStyle {
            name: "BeOS style",
            slug: "beos",
            fill: [20, 20, 20, 255],
            outline: [255, 255, 255, 255],
            shadow: None,
            shadow_offset: 0,
            slim_arrow: false,
        },
        CursorStyle {
            name: "Aqua style",
            slug: "aqua",
            fill: [0, 0, 0, 255],
            outline: [255, 255, 255, 255],
            shadow: Some([0, 0, 0, 110]),
            shadow_offset: 2,
            slim_arrow: true,
        },
        CursorStyle {
            name: "Windows XP style",
            slug: "winxp",
            fill: [255, 255, 255, 255],
            outline: [0, 0, 0, 255],
            shadow: Some([0, 0, 0, 80]),
            shadow_offset: 2,
            slim_arrow: false,
        },
        CursorStyle {
            name: "GNOME style",
            slug: "gnome",
            fill: [46, 52, 54, 255],
            outline: [255, 255, 255, 255],
            shadow: Some([0, 0, 0, 70]),
            shadow_offset: 1,
            slim_arrow: false,
        },
    ]
}

/// Write all 15 cursors of one set into `cursors/<slug>/`. Returns their full
/// paths in ROLES order when every file could be written.
fn write_builtin_set(set: &CursorStyle) -> Option<Vec<String>> {
    let dir = crate::config::config_dir().join("cursors").join(set.slug);
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = dir.join("version");
    let current = std::fs::read_to_string(&stamp).unwrap_or_default();
    let fresh = current.trim() == CURSOR_VERSION;
    let mut paths = Vec::new();
    for (i, role) in ROLES.iter().enumerate() {
        let path = dir.join(format!("{}.cur", role.to_lowercase()));
        if !fresh || !path.is_file() {
            let bytes = cursor_bytes(set, i);
            std::fs::write(&path, bytes).ok()?;
        }
        paths.push(path.to_string_lossy().into_owned());
    }
    if !fresh {
        let _ = std::fs::write(&stamp, CURSOR_VERSION);
    }
    Some(paths)
}

const CURSOR_VERSION: &str = "officiumsera-cursors-v2";

/// The pointers shown in one preview strip: arrow, busy, wait, move left and
/// right, and the link hand.
const PREVIEW_ROLES: [usize; 5] = [0, 2, 3, 9, 14];

fn default_style() -> CursorStyle {
    CursorStyle {
        name: "Windows Default",
        slug: "default",
        fill: [255, 255, 255, 255],
        outline: [0, 0, 0, 255],
        shadow: Some([0, 0, 0, 80]),
        shadow_offset: 2,
        slim_arrow: false,
    }
}

/// The strip of pointers of one built-in set.
fn builtin_sheet(set: &CursorStyle) -> image::RgbaImage {
    let cells = std::array::from_fn(|slot: usize| {
        Some(canvas_image(&render_canvas(set, PREVIEW_ROLES[slot])))
    });
    sheet_image(&cells)
}

/// Render the preview strip of a built-in set for the page.
fn write_builtin_preview(set: &CursorStyle) -> Option<PathBuf> {
    let dir = crate::config::config_dir().join("cursors").join(set.slug);
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("preview.png");
    builtin_sheet(set)
        .save_with_format(&path, image::ImageFormat::Png)
        .ok()?;
    Some(path)
}

/// A plain white set for the Windows Default choice.
fn write_default_preview() -> Option<PathBuf> {
    let dir = crate::config::config_dir().join("cursors").join("default");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("preview.png");
    builtin_sheet(&default_style())
        .save_with_format(&path, image::ImageFormat::Png)
        .ok()?;
    Some(path)
}

/// Put up to five 32x32 pointers side by side into one strip.
fn sheet_image(cells: &[Option<image::RgbaImage>; PREVIEW_ROLES.len()]) -> image::RgbaImage {
    let cell = SIZE as u32;
    let mut out = image::RgbaImage::new(cell * PREVIEW_ROLES.len() as u32, cell);
    for (slot, image) in cells.iter().enumerate() {
        let Some(image) = image else {
            continue;
        };
        let fitted = if image.dimensions() == (cell, cell) {
            image.clone()
        } else {
            image::imageops::resize(image, cell, cell, image::imageops::FilterType::Triangle)
        };
        let x0 = slot as u32 * cell;
        for (x, y, p) in fitted.enumerate_pixels() {
            if p[3] > 0 {
                out.put_pixel(x0 + x, y, *p);
            }
        }
    }
    out
}

fn canvas_image(canvas: &Canvas) -> image::RgbaImage {
    let mut raw = Vec::with_capacity(SIZE * SIZE * 4);
    for px in canvas.px {
        raw.extend_from_slice(&px);
    }
    image::RgbaImage::from_raw(SIZE as u32, SIZE as u32, raw).expect("a full 32x32 cursor canvas")
}

/// A cached PNG preview strip of an installed scheme: the arrow, busy, wait,
/// move left and right, and link pointers. When none of those files can be
/// read, a generic strip shows instead, so the preview is never empty.
fn installed_preview(name: &str, paths: &[String]) -> Option<PathBuf> {
    let mut hasher = DefaultHasher::new();
    "cursor-sheet-v2".hash(&mut hasher);
    name.to_lowercase().hash(&mut hasher);
    for entry in paths {
        entry.to_lowercase().hash(&mut hasher);
        let expanded = expand_env(entry);
        if let Ok(meta) = std::fs::metadata(&expanded) {
            meta.len().hash(&mut hasher);
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            modified.hash(&mut hasher);
        }
    }
    let key = hasher.finish();
    let dir = crate::config::config_dir().join("cursors").join("previews");
    std::fs::create_dir_all(&dir).ok()?;
    let file = dir.join(format!("{key:016x}.png"));
    if !file.is_file() {
        // A missing or unreadable pointer gets the plain generic drawing of
        // that pointer, so no place in the preview strip is blank.
        let generic = default_style();
        let mut cells: [Option<image::RgbaImage>; PREVIEW_ROLES.len()] =
            std::array::from_fn(|_| None);
        for (slot, role) in PREVIEW_ROLES.iter().enumerate() {
            let entry = paths.get(*role).map(|s| s.trim()).filter(|s| !s.is_empty());
            let image = entry.and_then(|raw| {
                // Scheme values are REG_EXPAND_SZ and often hold `%SystemRoot%`.
                let path = PathBuf::from(expand_env(raw));
                parse_cursor_file(&path)
            });
            cells[slot] = Some(match image {
                Some(image) => image,
                None => canvas_image(&render_canvas(&generic, *role)),
            });
        }
        sheet_image(&cells)
            .save_with_format(&file, image::ImageFormat::Png)
            .ok()?;
    }
    Some(file)
}

/// Read a `.cur` or animated `.ani` file as RGBA pixels.
fn parse_cursor_file(path: &Path) -> Option<image::RgbaImage> {
    let bytes = std::fs::read(path).ok()?;
    parse_cursor_bytes(&bytes)
}

fn parse_cursor_bytes(bytes: &[u8]) -> Option<image::RgbaImage> {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"ACON" {
        return parse_ani(bytes);
    }
    parse_cur(bytes)
}

/// An animated cursor holds full `.cur` files in `icon` chunks, inside a
/// `LIST` of frames. The first frame shows in the preview.
fn parse_ani(bytes: &[u8]) -> Option<image::RgbaImage> {
    fn scan(chunks: &[u8]) -> Option<image::RgbaImage> {
        let mut pos = 0usize;
        while pos + 8 <= chunks.len() {
            let id = &chunks[pos..pos + 4];
            let size = u32::from_le_bytes(chunks[pos + 4..pos + 8].try_into().ok()?) as usize;
            let start = pos + 8;
            let end = start.checked_add(size)?.min(chunks.len());
            if id == b"icon" || id == b"cur " {
                if let Some(image) = parse_cur(&chunks[start..end]) {
                    return Some(image);
                }
            } else if id == b"LIST" && end > start + 4 {
                // A list starts with its four-letter type, such as `fram`.
                if let Some(image) = scan(&chunks[start + 4..end]) {
                    return Some(image);
                }
            }
            pos = start.checked_add(size + (size & 1))?;
        }
        None
    }
    scan(&bytes[12..])
}

fn expand_env(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push('%');
            rest = after;
            break;
        };
        let name = &after[..end];
        match std::env::var(name) {
            Ok(value) if !value.is_empty() => out.push_str(&value),
            _ => {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Read the first usable image of a Windows `.cur` file as RGBA pixels.
fn parse_cur(bytes: &[u8]) -> Option<image::RgbaImage> {
    if bytes.len() < 22 {
        return None;
    }
    // Most are cursor files (2). Some cursor sets hold icon files (1).
    let kind = u16::from_le_bytes([bytes[2], bytes[3]]);
    if kind != 1 && kind != 2 {
        return None;
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let mut best: Option<(usize, usize)> = None;
    let mut best_w = 0u32;
    let score = |w: u32| -> u32 {
        if w == 32 {
            100
        } else if w <= 48 {
            w
        } else {
            0
        }
    };
    for i in 0..count {
        let entry = 6 + i * 16;
        if entry + 16 > bytes.len() {
            break;
        }
        let w = bytes[entry] as u32;
        let h = bytes[entry + 1] as u32;
        if w == 0 || h == 0 {
            continue;
        }
        let size = u32::from_le_bytes(bytes[entry + 8..entry + 12].try_into().ok()?) as usize;
        let offset = u32::from_le_bytes(bytes[entry + 12..entry + 16].try_into().ok()?) as usize;
        if size < 40 || offset.checked_add(size)? > bytes.len() {
            continue;
        }
        if best.is_none() || score(w) > score(best_w) {
            best = Some((offset, size));
            best_w = w;
        }
    }
    let (offset, size) = best?;
    let data = &bytes[offset..offset + size];
    // Newer cursors can hold a PNG image in place of the bitmap header.
    if data.len() >= 8 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        return image::load_from_memory(data).ok().map(|i| i.to_rgba8());
    }
    let header_size = u32::from_le_bytes(data[0..4].try_into().ok()?) as usize;
    if header_size < 40 || header_size > data.len() {
        return None;
    }
    let width_i = i32::from_le_bytes(data[4..8].try_into().ok()?);
    let height_i = i32::from_le_bytes(data[8..12].try_into().ok()?);
    let bpp = u16::from_le_bytes(data[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(data[16..20].try_into().ok()?);
    let clr_used = u32::from_le_bytes(data[32..36].try_into().ok()?) as usize;
    if width_i <= 0 || height_i <= 0 || compression != 0 {
        return None;
    }
    let w = width_i as usize;
    let h = (height_i as usize) / 2;
    if w == 0 || h == 0 || w > 256 || h > 256 {
        return None;
    }
    let xor_stride = match bpp {
        32 => w * 4,
        24 => (w * 3).div_ceil(4) * 4,
        8 => w.div_ceil(4) * 4,
        4 => w.div_ceil(2).div_ceil(4) * 4,
        1 => w.div_ceil(32) * 4,
        _ => return None,
    };
    let palette_len = if bpp <= 8 {
        if clr_used > 0 {
            clr_used
        } else {
            1usize << bpp
        }
    } else {
        0
    };
    let palette_off = header_size;
    let xor_off = palette_off.checked_add(palette_len * 4)?;
    let mask_off = xor_off.checked_add(xor_stride * h)?;
    let mask_stride = w.div_ceil(32) * 4;
    if mask_off.checked_add(mask_stride * h)? > data.len() {
        return None;
    }
    let palette = |index: usize| -> Option<(u8, u8, u8)> {
        let p = palette_off + index * 4;
        if p + 3 > data.len() {
            return None;
        }
        Some((data[p + 2], data[p + 1], data[p]))
    };
    let mut rgba = vec![0u8; w * h * 4];
    let mut any_alpha = false;
    for y in 0..h {
        // Both bitmaps are stored bottom-up.
        let src_row = h - 1 - y;
        let xrow = xor_off + src_row * xor_stride;
        let mrow = mask_off + src_row * mask_stride;
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let (r, g, b, a) = match bpp {
                32 => {
                    let p = xrow + x * 4;
                    (data[p + 2], data[p + 1], data[p], data[p + 3])
                }
                24 => {
                    let p = xrow + x * 3;
                    let transparent = (data[mrow + x / 8] >> (7 - (x % 8))) & 1 == 1;
                    (
                        data[p + 2],
                        data[p + 1],
                        data[p],
                        if transparent { 0 } else { 255 },
                    )
                }
                _ => {
                    let index = match bpp {
                        8 => data[xrow + x] as usize,
                        4 => {
                            let byte = data[xrow + x / 2];
                            if x % 2 == 0 {
                                (byte >> 4) as usize
                            } else {
                                (byte & 0x0F) as usize
                            }
                        }
                        _ => {
                            let byte = data[xrow + x / 8];
                            ((byte >> (7 - (x % 8))) & 1) as usize
                        }
                    };
                    let transparent = (data[mrow + x / 8] >> (7 - (x % 8))) & 1 == 1;
                    let (r, g, b) = palette(index)?;
                    (r, g, b, if transparent { 0 } else { 255 })
                }
            };
            if a > 0 {
                any_alpha = true;
            }
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = a;
        }
    }
    // Old 32-bit cursors leave the alpha byte at zero and use the AND mask.
    if bpp == 32 && !any_alpha {
        for y in 0..h {
            let src_row = h - 1 - y;
            let mrow = mask_off + src_row * mask_stride;
            for x in 0..w {
                let transparent = (data[mrow + x / 8] >> (7 - (x % 8))) & 1 == 1;
                rgba[(y * w + x) * 4 + 3] = if transparent { 0 } else { 255 };
            }
        }
    }
    image::RgbaImage::from_raw(w as u32, h as u32, rgba)
}

// ----------------------------------------------------------- pixel art ---- //

const SIZE: usize = 32;

#[derive(Clone, Copy)]
struct Mask {
    on: [[bool; SIZE]; SIZE],
}

impl Mask {
    fn new() -> Mask {
        Mask {
            on: [[false; SIZE]; SIZE],
        }
    }

    fn set(&mut self, x: i32, y: i32) {
        if x >= 0 && y >= 0 && (x as usize) < SIZE && (y as usize) < SIZE {
            self.on[y as usize][x as usize] = true;
        }
    }

    fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.set(x, y);
            }
        }
    }

    /// A square brush line from one point to another.
    fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, thick: i32) {
        let (dx, dy) = ((x1 - x0).abs(), (y1 - y0).abs());
        let steps = dx.max(dy).max(1);
        let r = (thick.max(1) - 1) / 2;
        let extra = if thick % 2 == 0 { 1 } else { 0 };
        let high = r + extra;
        for step in 0..=steps {
            let x = x0 + (x1 - x0) * step / steps;
            let y = y0 + (y1 - y0) * step / steps;
            for oy in -r..=high {
                for ox in -r..=high {
                    self.set(x + ox, y + oy);
                }
            }
        }
    }

    fn disc(&mut self, cx: i32, cy: i32, r: i32) {
        let rr = r * r + r;
        for y in cy - r..=cy + r {
            for x in cx - r..=cx + r {
                let dx = x - cx;
                let dy = y - cy;
                if dx * dx + dy * dy <= rr {
                    self.set(x, y);
                }
            }
        }
    }

    fn ring(&mut self, cx: i32, cy: i32, outer: i32, inner: i32) {
        let mut disk = Mask::new();
        disk.disc(cx, cy, outer);
        let mut hole = Mask::new();
        hole.disc(cx, cy, inner);
        for y in 0..SIZE {
            for x in 0..SIZE {
                if disk.on[y][x] && !hole.on[y][x] {
                    self.on[y][x] = true;
                }
            }
        }
    }

    fn poly(&mut self, points: &[(i32, i32)]) {
        if points.len() < 3 {
            return;
        }
        for y in 0..SIZE as i32 {
            for x in 0..SIZE as i32 {
                if point_in_poly(x as f32 + 0.5, y as f32 + 0.5, points) {
                    self.set(x, y);
                }
            }
        }
    }
}

fn point_in_poly(x: f32, y: f32, points: &[(i32, i32)]) -> bool {
    let mut inside = false;
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let (xi, yi) = (points[i].0 as f32, points[i].1 as f32);
        let (xj, yj) = (points[j].0 as f32, points[j].1 as f32);
        if ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

struct Canvas {
    px: [[u8; 4]; SIZE * SIZE],
}

impl Canvas {
    fn new() -> Canvas {
        Canvas {
            px: [[0; 4]; SIZE * SIZE],
        }
    }

    fn blend(&mut self, x: i32, y: i32, c: [u8; 4]) {
        if x < 0 || y < 0 || x as usize >= SIZE || y as usize >= SIZE || c[3] == 0 {
            return;
        }
        let i = y as usize * SIZE + x as usize;
        let d = self.px[i];
        if d[3] == 0 {
            self.px[i] = c;
            return;
        }
        let sa = c[3] as u32;
        let da = d[3] as u32;
        let out_a = sa + da * (255 - sa) / 255;
        if out_a == 0 {
            return;
        }
        let mut out = [0u8; 4];
        for k in 0..3 {
            let sc = c[k] as u32;
            let dc = d[k] as u32;
            let num = sc * sa + dc * da * (255 - sa) / 255;
            out[k] = (num / out_a).min(255) as u8;
        }
        out[3] = out_a.min(255) as u8;
        self.px[i] = out;
    }

    /// Draw one mask with its shadow, outline and fill. The outline is one
    /// pixel wide and sits just outside the shape.
    fn render(&mut self, mask: &Mask, set: &CursorStyle) {
        if let Some(shadow) = set.shadow {
            let off = set.shadow_offset.max(1);
            for (y, row) in mask.on.iter().enumerate() {
                for (x, &on) in row.iter().enumerate() {
                    if on {
                        self.blend(x as i32 + off, y as i32 + off, shadow);
                    }
                }
            }
        }
        let mut edge = Mask::new();
        for (y, row) in mask.on.iter().enumerate() {
            for (x, &on) in row.iter().enumerate() {
                if on {
                    continue;
                }
                let mut near = false;
                for (ox, oy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let nx = x as i32 + ox;
                    let ny = y as i32 + oy;
                    if nx >= 0
                        && ny >= 0
                        && (nx as usize) < SIZE
                        && (ny as usize) < SIZE
                        && mask.on[ny as usize][nx as usize]
                    {
                        near = true;
                        break;
                    }
                }
                if near {
                    edge.on[y][x] = true;
                }
            }
        }
        for (y, row) in edge.on.iter().enumerate() {
            for (x, &on) in row.iter().enumerate() {
                if on {
                    self.blend(x as i32, y as i32, set.outline);
                }
            }
        }
        for (y, row) in mask.on.iter().enumerate() {
            for (x, &on) in row.iter().enumerate() {
                if on {
                    self.blend(x as i32, y as i32, set.fill);
                }
            }
        }
    }

    fn point(&mut self, x: i32, y: i32, c: [u8; 4]) {
        self.blend(x, y, c);
    }
}

fn arrow_mask(slim: bool) -> Mask {
    let mut m = Mask::new();
    if slim {
        m.poly(&[
            (2, 1),
            (2, 22),
            (7, 17),
            (11, 26),
            (14, 25),
            (10, 16),
            (17, 16),
        ]);
    } else {
        m.poly(&[
            (1, 1),
            (1, 23),
            (6, 18),
            (10, 27),
            (13, 26),
            (9, 17),
            (16, 17),
        ]);
    }
    m
}

fn role_mask(index: usize, set: &CursorStyle) -> Vec<(Mask, i32, i32)> {
    let mut out = Vec::new();
    match ROLES[index] {
        "Arrow" => out.push((arrow_mask(set.slim_arrow), 1, 1)),
        "Help" => {
            out.push((arrow_mask(set.slim_arrow), 1, 1));
            let mut bubble = Mask::new();
            bubble.disc(23, 24, 6);
            out.push((bubble, 1, 1));
        }
        "AppStarting" => {
            out.push((arrow_mask(set.slim_arrow), 1, 1));
            let mut ring = Mask::new();
            ring.ring(23, 23, 6, 3);
            out.push((ring, 1, 1));
        }
        "Wait" => {
            let mut m = Mask::new();
            m.rect(9, 5, 22, 7);
            m.poly(&[(10, 7), (21, 7), (16, 15)]);
            m.rect(15, 14, 16, 17);
            m.poly(&[(16, 16), (21, 24), (10, 24)]);
            m.rect(9, 23, 22, 26);
            out.push((m, 16, 16));
        }
        "Crosshair" => {
            let mut m = Mask::new();
            m.line(16, 4, 16, 27, 2);
            m.line(4, 16, 27, 16, 2);
            out.push((m, 16, 16));
        }
        "IBeam" => {
            let mut m = Mask::new();
            m.line(15, 8, 15, 23, 2);
            m.rect(11, 6, 20, 7);
            m.rect(11, 24, 20, 25);
            m.rect(11, 8, 12, 11);
            m.rect(19, 8, 20, 11);
            m.rect(11, 20, 12, 23);
            m.rect(19, 20, 20, 23);
            out.push((m, 16, 16));
        }
        "NWPen" => {
            let mut m = Mask::new();
            m.line(23, 6, 11, 24, 4);
            m.poly(&[(11, 20), (13, 26), (6, 26)]);
            out.push((m, 7, 25));
        }
        "No" => {
            let mut m = Mask::new();
            m.ring(16, 16, 10, 6);
            m.line(10, 10, 22, 22, 3);
            out.push((m, 16, 16));
        }
        "SizeNS" => {
            let mut m = Mask::new();
            m.line(16, 6, 16, 25, 2);
            m.poly(&[(16, 3), (10, 11), (22, 11)]);
            m.poly(&[(16, 28), (10, 20), (22, 20)]);
            out.push((m, 16, 16));
        }
        "SizeWE" => {
            let mut m = Mask::new();
            m.line(6, 16, 25, 16, 2);
            m.poly(&[(3, 16), (11, 10), (11, 22)]);
            m.poly(&[(28, 16), (20, 10), (20, 22)]);
            out.push((m, 16, 16));
        }
        "SizeNWSE" => {
            let mut m = Mask::new();
            m.line(8, 8, 24, 24, 2);
            m.line(4, 4, 4, 12, 2);
            m.line(4, 4, 12, 4, 2);
            m.line(27, 27, 27, 19, 2);
            m.line(27, 27, 19, 27, 2);
            out.push((m, 16, 16));
        }
        "SizeNESW" => {
            let mut m = Mask::new();
            m.line(24, 8, 8, 24, 2);
            m.line(27, 4, 27, 12, 2);
            m.line(27, 4, 19, 4, 2);
            m.line(4, 27, 12, 27, 2);
            m.line(4, 27, 4, 19, 2);
            out.push((m, 16, 16));
        }
        "SizeAll" => {
            let mut m = Mask::new();
            m.line(16, 7, 16, 24, 2);
            m.line(7, 16, 24, 16, 2);
            m.poly(&[(16, 3), (10, 10), (22, 10)]);
            m.poly(&[(16, 28), (10, 21), (22, 21)]);
            m.poly(&[(3, 16), (10, 10), (10, 22)]);
            m.poly(&[(28, 16), (21, 10), (21, 22)]);
            out.push((m, 16, 16));
        }
        "UpArrow" => {
            let mut m = Mask::new();
            m.line(16, 11, 16, 27, 2);
            m.poly(&[(16, 4), (9, 13), (23, 13)]);
            out.push((m, 16, 4));
        }
        "Hand" => {
            let mut m = Mask::new();
            // Index finger, clearly taller than the folded fingers.
            m.rect(12, 4, 13, 4);
            m.rect(11, 5, 14, 17);
            // The folded fingers, each a step lower than the one before.
            m.rect(16, 9, 18, 17);
            m.rect(20, 11, 22, 17);
            m.rect(23, 13, 23, 18);
            // The palm, with rounded bottom corners.
            m.rect(10, 16, 23, 23);
            m.rect(11, 24, 22, 24);
            m.rect(13, 25, 20, 25);
            // The thumb, out to the left.
            m.line(9, 21, 5, 15, 3);
            out.push((m, 13, 4));
        }
        _ => out.push((arrow_mask(set.slim_arrow), 1, 1)),
    }
    out
}

/// Draw one role of a built-in set on a 32x32 canvas.
fn render_canvas(set: &CursorStyle, index: usize) -> Canvas {
    let mut canvas = Canvas::new();
    let parts = role_mask(index, set);
    for (mask, _, _) in &parts {
        canvas.render(mask, set);
    }
    // The help mark: a small question mark on the bubble, in the outline
    // colour.
    if ROLES[index] == "Help" {
        let c = set.outline;
        for (x, y) in [
            (21, 21),
            (22, 21),
            (23, 21),
            (24, 21),
            (25, 21),
            (25, 22),
            (25, 23),
            (24, 24),
            (23, 25),
            (23, 26),
            (23, 28),
        ] {
            canvas.point(x, y, c);
        }
    }
    canvas
}

/// One 32x32 `.cur` file for a role in a built-in set.
fn cursor_bytes(set: &CursorStyle, index: usize) -> Vec<u8> {
    let canvas = render_canvas(set, index);
    let parts = role_mask(index, set);
    let (hot_x, hot_y) = parts.first().map(|(_, x, y)| (*x, *y)).unwrap_or((0, 0));
    let width = SIZE as u32;
    let height = SIZE as u32;
    let xor_size = width * height * 4;
    let and_size = width.div_ceil(8) * height;
    let image_size = 40 + xor_size + and_size;
    let mut out = Vec::with_capacity(22 + image_size as usize);
    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    // ICONDIRENTRY
    out.push(SIZE as u8);
    out.push(SIZE as u8);
    out.push(0);
    out.push(0);
    out.extend_from_slice(&(hot_x.max(0) as u16).to_le_bytes());
    out.extend_from_slice(&(hot_y.max(0) as u16).to_le_bytes());
    out.extend_from_slice(&image_size.to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER: height is twice the image height (XOR and AND masks).
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&((height * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(xor_size + and_size).to_le_bytes());
    for _ in 0..4 {
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    // XOR bitmap, bottom-up, BGRA.
    for y in (0..SIZE).rev() {
        for x in 0..SIZE {
            let p = canvas.px[y * SIZE + x];
            let a = p[3];
            if a == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                // Undo premultiplication for the straight alpha Windows expects.
                let straight =
                    |c: u8| -> u8 { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
                out.extend_from_slice(&[straight(p[2]), straight(p[1]), straight(p[0]), a]);
            }
        }
    }
    // AND mask, bottom-up. 1 = keep the screen (transparent), 0 = use XOR.
    let row_bytes = width.div_ceil(8) as usize;
    for y in (0..SIZE).rev() {
        let mut row = vec![0u8; row_bytes];
        for x in 0..SIZE {
            if canvas.px[y * SIZE + x][3] == 0 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_builtin_cursor_is_a_valid_cur_file() {
        let set = &builtin_sets()[0];
        let bytes = cursor_bytes(set, 0);
        assert_eq!(&bytes[0..4], &[0, 0, 2, 0]);
        let offset = u32::from_le_bytes(bytes[18..22].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(bytes[14..18].try_into().unwrap()) as usize;
        assert_eq!(offset, 22);
        assert_eq!(bytes.len(), offset + size);
        let width = i32::from_le_bytes(bytes[26..30].try_into().unwrap());
        let height = i32::from_le_bytes(bytes[30..34].try_into().unwrap());
        assert_eq!((width, height), (32, 64));
        assert!(bytes[offset + 40..].iter().any(|b| *b != 0));
    }

    #[test]
    fn already_exists_counts_as_a_cursor_change() {
        assert!(benign_cursor_error(0));
        assert!(benign_cursor_error(0x8007_00B7u32 as i32));
        assert!(!benign_cursor_error(0x8007_0002u32 as i32));
    }

    #[test]
    fn every_role_has_a_hotspot_inside_the_cursor() {
        let set = &builtin_sets()[0];
        for (i, role) in ROLES.iter().enumerate() {
            let bytes = cursor_bytes(set, i);
            let hx = u16::from_le_bytes(bytes[10..12].try_into().unwrap()) as i32;
            let hy = u16::from_le_bytes(bytes[12..14].try_into().unwrap()) as i32;
            assert!((0..32).contains(&hx), "{role} x hotspot {hx}");
            assert!((0..32).contains(&hy), "{role} y hotspot {hy}");
        }
    }
}
