//! Jump lists: read the list of recent files the shell keeps for an app.
//!
//! Windows has no public call that hands another process an app's jump list.
//! `IApplicationDocumentLists` (the documented read call) gives nothing on
//! Windows 11; see `examples/jumplist.rs` for the probe that showed this.
//!
//! The shell does write the list to disk:
//! `%APPDATA%\Microsoft\Windows\Recent\AutomaticDestinations\<app id>.automaticDestinations-ms`.
//! That file is an OLE compound file: one stream per entry, each stream a
//! Windows shortcut, plus a `DestList` stream. This module finds the file for a
//! window and reads the shortcuts in it.
//!
//! The app id in the file name is a CRC-64 of the app's AppUserModelID (or of
//! its normalized path) in uppercase UTF-16, with the polynomial
//! 0x92C64265D32139A4 and the CRC started at all ones. None of those names are
//! documented; they come from the work of the forensics community.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};

use windows::core::{Interface, HSTRING, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::StructuredStorage::{
    IStorage, PropVariantToStringAlloc, StgOpenStorage,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IBindCtx, IPersistFile, IPersistStream,
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, STATSTG, STGM_READ, STGM_SHARE_DENY_WRITE,
    STGM_SHARE_EXCLUSIVE,
};
use windows::Win32::UI::Shell::PropertiesSystem::{
    IPropertyStore, SHGetPropertyStoreForWindow, PROPERTYKEY,
};
use windows::Win32::UI::Shell::{
    IShellItem, IShellItem2, IShellLinkW, SHCreateItemFromParsingName, SHCreateMemStream, ShellLink,
};

/// The shell's CRC-64 polynomial, used in jump list file names.
const APPID_POLY: u64 = 0x92C6_4265_D321_39A4;

/// PKEY_Title: {F29F85E0-4FF9-1068-AB91-08002B27B3D9}, 2. Windows keeps the
/// name of a task here, not in the shortcut's comment field.
const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};

/// PKEY_AppUserModel_ID: {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5.
pub(crate) const PKEY_APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

/// One entry of an app's jump list.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub title: String,
    pub path: PathBuf,
    /// Command line arguments. Tasks use these; recent files usually do not.
    pub args: String,
}

static COM: Once = Once::new();

fn init_com() {
    COM.call_once(|| unsafe {
        // MTA: this runs on the UI thread, which has no OLE message filter.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    });
}

// --------------------------------------------------------------- ids -------

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

fn crc64_reflected(data: &[u8], poly: u64, init: u64) -> u64 {
    let mut crc = init;
    for b in data {
        crc ^= *b as u64;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ poly
            } else {
                crc >> 1
            };
        }
    }
    crc
}

/// The app id the shell uses in a jump list file name.
fn app_hash(text: &str) -> String {
    format!(
        "{:016x}",
        crc64_reflected(&utf16(&text.to_uppercase()), APPID_POLY, u64::MAX)
    )
}

/// Strings the shell might hash for a program: the path itself, then the path
/// with a known folder replaced by its GUID. The system folders have their
/// own GUIDs.
fn candidates(path: &str) -> Vec<String> {
    let mut out = vec![path.to_string()];
    // Explorer is a package, but it does not expose its app id on windows or
    // on the process. This is the id its jump list uses.
    if path
        .rsplit(['\\', '/'])
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
    {
        out.push("Microsoft.Windows.Explorer".to_string());
    }
    let dirs = [
        ("WINDIR", "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
        ("ProgramFiles", "{905E63B6-C1BF-494E-B29C-65B732D3D21A}"),
        (
            "ProgramFiles(x86)",
            "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}",
        ),
        ("ProgramW6432", "{6D809377-6AF0-444B-8957-A3773F02200E}"),
        ("LOCALAPPDATA", "{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}"),
        ("APPDATA", "{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}"),
        ("USERPROFILE", "{5E6C858F-0E22-4760-9AFE-EA3317B67173}"),
    ];
    let lower = path.to_lowercase();
    for (env, guid) in dirs {
        if let Ok(dir) = std::env::var(env) {
            let dir = dir.trim_end_matches('\\').to_lowercase();
            if dir.is_empty() {
                continue;
            }
            if let Some(rest) = lower.strip_prefix(&dir) {
                out.push(format!("{guid}{rest}"));
            }
        }
    }
    if let Ok(win) = std::env::var("WINDIR") {
        let win = win.trim_end_matches('\\').to_lowercase();
        for (dir, guid) in [
            (
                format!("{win}\\system32"),
                "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}",
            ),
            (
                format!("{win}\\syswow64"),
                "{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}",
            ),
        ] {
            if let Some(rest) = lower.strip_prefix(&dir) {
                out.push(format!("{guid}{rest}"));
            }
        }
    }
    out
}

/// App ids that the Start Menu shortcuts carry, keyed by the lowercase program
/// path. A classic program takes its app id from the shortcut that started it,
/// so this is the only general way to find that program's jump list.
fn shortcut_index() -> &'static Mutex<HashMap<String, String>> {
    static INDEX: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    INDEX.get_or_init(|| Mutex::new(HashMap::new()))
}

static WARM: Once = Once::new();

/// Read the Start Menu shortcuts in the background, once. This takes about a
/// second, so it must not run in the menu path.
pub fn warm() {
    WARM.call_once(|| {
        std::thread::spawn(|| {
            custom_ids();
            let map = link_index();
            if let Ok(mut guard) = shortcut_index().lock() {
                *guard = map;
            }
        });
    });
}

/// Program paths of the shortcuts in one custom destinations file.
fn custom_targets(file: &Path) -> Vec<PathBuf> {
    let Ok(data) = std::fs::read(file) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for chunk in custom_chunks(&data) {
        let Some(link) = custom_link(chunk) else {
            continue;
        };
        let mut path = [0u16; 1024];
        if unsafe { link.GetPath(&mut path, std::ptr::null_mut(), 0) }.is_ok() {
            let text = wide(&path);
            if !text.is_empty() {
                out.push(PathBuf::from(text));
            }
        }
    }
    out
}

/// Jump list hashes of apps whose app id lives only on the process. A window
/// property store and `GetApplicationUserModelId` do not give that id to
/// another program, but the app's own tasks link back to its program, so the
/// hash is found from the CustomDestinations files. Keyed by program path.
fn custom_ids() -> &'static HashMap<String, String> {
    static IDS: OnceLock<HashMap<String, String>> = OnceLock::new();
    IDS.get_or_init(|| {
        let mut out = HashMap::new();
        let Some(dir) = store_dir("CustomDestinations") else {
            return out;
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return out;
        };
        init_com();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let Some(stem) = name.strip_suffix(".customdestinations-ms") else {
                continue;
            };
            for target in custom_targets(&path) {
                if target
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                {
                    out.entry(target.to_string_lossy().to_lowercase())
                        .or_insert_with(|| stem.to_string());
                }
            }
        }
        out
    })
}

fn custom_id(exe: &Path) -> Option<String> {
    let key = exe.to_string_lossy().to_lowercase();
    custom_ids().get(&key).cloned()
}

/// The app id of the shortcut that starts this program, if one has it.
fn shortcut_aumid(exe: &Path) -> Option<String> {
    let key = exe.to_string_lossy().to_lowercase();
    let guard = shortcut_index().lock().ok()?;
    guard.get(&key).cloned()
}

fn walk_lnks(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_lnks(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
}

/// Startup programs of the Start Menu, user and system.
fn link_index() -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut links: Vec<PathBuf> = Vec::new();
    let roots = [
        std::env::var_os("APPDATA")
            .map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs")),
        std::env::var_os("ProgramData")
            .map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs")),
        std::env::var_os("USERPROFILE").map(|d| PathBuf::from(d).join("Desktop")),
        std::env::var_os("PUBLIC").map(|d| PathBuf::from(d).join("Desktop")),
    ];
    for root in roots.into_iter().flatten() {
        walk_lnks(&root, &mut links);
    }
    if links.is_empty() {
        return out;
    }
    // This runs on its own thread, so it needs its own COM apartment.
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    for link in &links {
        if let Some((exe, id)) = link_ids(link) {
            out.entry(exe.to_string_lossy().to_lowercase())
                .or_insert(id);
        }
    }
    if initialized {
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
    out
}

/// The AppUserModelID a shortcut carries, if it has one. Some shortcuts have
/// no program path at all (Explorer's, the Store apps'); for those this id is
/// the only way to find the app's jump list.
pub fn link_id(link: &Path) -> Option<String> {
    // A right-click menu asks for this on every open. The shell call is slow
    // the first time, so keep the answer for each shortcut.
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let key = link.to_string_lossy().to_lowercase();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some(found) = map.get(&key) {
            return found.clone();
        }
    }
    init_com();
    let text = HSTRING::from(link.to_string_lossy().as_ref());
    let id = (|| {
        let item: IShellItem =
            unsafe { SHCreateItemFromParsingName(&text, None::<&IBindCtx>) }.ok()?;
        let item: IShellItem2 = item.cast().ok()?;
        let id = take_string(unsafe { item.GetString(&PKEY_APP_ID) }.ok()?);
        (!id.is_empty()).then_some(id)
    })();
    if let Ok(mut map) = cache.lock() {
        map.insert(key, id.clone());
    }
    id
}

/// Target program and app id of one shortcut.
fn link_ids(link: &Path) -> Option<(PathBuf, String)> {
    let id = link_id(link)?;
    let text = HSTRING::from(link.to_string_lossy().as_ref());
    let shell_link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let file: IPersistFile = shell_link.cast().ok()?;
    unsafe { file.Load(&text, STGM_READ) }.ok()?;
    let mut buf = [0u16; 1024];
    unsafe { shell_link.GetPath(&mut buf, std::ptr::null_mut(), 0) }.ok()?;
    let exe = wide(&buf).trim().to_string();
    if exe.is_empty() {
        return None;
    }
    Some((PathBuf::from(exe), id))
}

/// Copy a string the shell gave us, then free it.
pub(crate) fn take_string(raw: PWSTR) -> String {
    if raw.is_null() {
        return String::new();
    }
    let text = unsafe { raw.to_string() }.unwrap_or_default();
    unsafe {
        CoTaskMemFree(Some(raw.0 as *const _));
    }
    text
}

/// The AppUserModelID on a window, if it has one. Packaged apps set this, and
/// it is what the shell uses to name their jump list file.
pub(crate) fn window_aumid(hwnd: isize) -> Option<String> {
    if hwnd == 0 {
        return None;
    }
    let store: IPropertyStore =
        unsafe { SHGetPropertyStoreForWindow(HWND(hwnd as *mut c_void)) }.ok()?;
    let value = unsafe { store.GetValue(&PKEY_APP_ID) }.ok()?;
    let text = take_string(unsafe { PropVariantToStringAlloc(&value) }.ok()?);
    (!text.is_empty()).then_some(text)
}

// -------------------------------------------------------------- files -------

fn store_dir(kind: &str) -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Recent")
            .join(kind),
    )
}

/// The file for an app id hash. Windows drops the leading zeros of a hash in
/// the file name, so try the trimmed form too.
fn list_file_hash(hash: &str, custom: bool) -> Option<PathBuf> {
    let (dir, ext) = if custom {
        ("CustomDestinations", "customDestinations-ms")
    } else {
        ("AutomaticDestinations", "automaticDestinations-ms")
    };
    let dir = store_dir(dir)?;
    let trimmed = hash.trim_start_matches('0').to_ascii_lowercase();
    let padded = format!("{trimmed:0>16}");
    [padded, trimmed]
        .into_iter()
        .map(|name| dir.join(format!("{name}.{ext}")))
        .find(|file| file.exists())
}

/// One parsed file, kept until the shell rewrites it. Reading a list costs a
/// few milliseconds, so the menu reuses what it read last time.
fn cached(file: &Path) -> Vec<Item> {
    type Saved = std::time::SystemTime;
    static CACHE: Mutex<Vec<(PathBuf, Saved, Vec<Item>)>> = Mutex::new(Vec::new());

    let stamp = std::fs::metadata(file)
        .and_then(|m| m.modified())
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    if let Ok(cache) = CACHE.lock() {
        if let Some((_, saved, items)) = cache.iter().find(|(p, _, _)| p == file) {
            if *saved == stamp {
                return items.clone();
            }
        }
    }

    let items = if is_custom(file) {
        read_custom(file)
    } else {
        read_links(file)
    };

    if let Ok(mut cache) = CACHE.lock() {
        cache.retain(|(p, _, _)| p != file);
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.push((file.to_path_buf(), stamp, items.clone()));
    }
    items
}

fn is_custom(file: &Path) -> bool {
    file.file_name()
        .map(|n| {
            n.to_string_lossy()
                .to_lowercase()
                .contains("customdestinations")
        })
        .unwrap_or(false)
}

fn wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Read the shortcuts in an automatic destinations file, in file order.
fn read_links(file: &Path) -> Vec<Item> {
    let storage: IStorage = match unsafe {
        StgOpenStorage(
            &HSTRING::from(file.to_string_lossy().as_ref()),
            None::<&IStorage>,
            STGM_READ | STGM_SHARE_DENY_WRITE,
            None,
            0,
        )
    } {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let mut names: Vec<String> = Vec::new();
    let Ok(iter) = (unsafe { storage.EnumElements(0, None, 0) }) else {
        return Vec::new();
    };
    loop {
        let mut stat = [STATSTG::default()];
        if unsafe { iter.Next(&mut stat, None) }.is_err() || stat[0].pwcsName.is_null() {
            break;
        }
        let name = unsafe { stat[0].pwcsName.to_string() }.unwrap_or_default();
        unsafe {
            windows::Win32::System::Com::CoTaskMemFree(Some(stat[0].pwcsName.0 as *const _));
        }
        // 2 = stream. The DestList stream holds the order, not an entry.
        if stat[0].r#type == 2 && name != "DestList" {
            names.push(name);
        }
    }

    let mut items: Vec<Item> = Vec::new();
    for name in &names {
        let Ok(stream) = (unsafe {
            storage.OpenStream(
                &HSTRING::from(name.as_str()),
                None,
                STGM_READ | STGM_SHARE_EXCLUSIVE,
                0,
            )
        }) else {
            continue;
        };
        let Ok(link) = (unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) })
            as Result<IShellLinkW, _>
        else {
            break;
        };
        let Ok(persist) = link.cast::<IPersistStream>() else {
            break;
        };
        if unsafe { persist.Load(&stream) }.is_err() {
            continue;
        }
        let mut path = [0u16; 1024];
        if unsafe { link.GetPath(&mut path, std::ptr::null_mut(), 0) }.is_err() {
            continue;
        }
        let path = PathBuf::from(wide(&path));
        if path.as_os_str().is_empty() {
            continue;
        }
        let mut desc = [0u16; 512];
        let mut title = match unsafe { link.GetDescription(&mut desc) } {
            Ok(()) => wide(&desc),
            Err(_) => String::new(),
        };
        if title.is_empty() {
            title = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
        }
        let mut args = [0u16; 512];
        let args = match unsafe { link.GetArguments(&mut args) } {
            Ok(()) => wide(&args),
            Err(_) => String::new(),
        };
        if items.iter().any(|i| i.path == path && i.args == args) {
            continue;
        }
        items.push(Item { title, path, args });
    }
    items
}

/// A Windows shortcut starts with this: its header size (0x4C) and the
/// shortcut class id.
const LNK_START: [u8; 20] = [
    0x4c, 0x00, 0x00, 0x00, // header size
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, // {00021401-0000-...
    0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46, // ...-C000-000000000046}
];

/// Split a custom destinations file at each shortcut header. Each task is
/// stored as a shortcut, after a 16-byte class id, with no length field.
fn custom_chunks(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<usize> = Vec::new();
    let mut i = 0;
    while i + LNK_START.len() <= data.len() {
        if data[i..i + LNK_START.len()] == LNK_START {
            starts.push(i);
            i += LNK_START.len();
        } else {
            i += 1;
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(n, start)| {
            let end = starts.get(n + 1).copied().unwrap_or(data.len());
            &data[*start..end]
        })
        .collect()
}

/// The shortcut in one chunk of a custom destinations file.
fn custom_link(chunk: &[u8]) -> Option<IShellLinkW> {
    let stream = unsafe { SHCreateMemStream(Some(chunk)) }?;
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let persist: IPersistStream = link.cast().ok()?;
    unsafe { persist.Load(&stream) }.ok()?;
    Some(link)
}

/// Read a custom destinations file: the app's own tasks ("New window" and the
/// like).
fn read_custom(file: &Path) -> Vec<Item> {
    let Ok(data) = std::fs::read(file) else {
        return Vec::new();
    };
    let mut items: Vec<Item> = Vec::new();
    for chunk in custom_chunks(&data) {
        let Some(link) = custom_link(chunk) else {
            continue;
        };
        let mut path = [0u16; 1024];
        let mut desc = [0u16; 512];
        let mut args = [0u16; 512];
        let titled = unsafe { link.GetDescription(&mut desc) }.is_ok();
        let pathed = unsafe { link.GetPath(&mut path, std::ptr::null_mut(), 0) }.is_ok();
        let arged = unsafe { link.GetArguments(&mut args) }.is_ok();
        let path = PathBuf::from(if pathed { wide(&path) } else { String::new() });
        if path.as_os_str().is_empty() {
            continue;
        }
        // Most tasks keep their name only in the property store.
        let mut title = if titled { wide(&desc) } else { String::new() };
        if title.is_empty() {
            title = stored_title(chunk);
        }
        if title.is_empty() {
            continue;
        }
        let args = if arged { wide(&args) } else { String::new() };
        if items.iter().any(|i| i.path == path && i.args == args) {
            continue;
        }
        items.push(Item { title, path, args });
    }
    items
}

/// The stored title of a task: the name Windows shows in the jump list. The
/// shell keeps it in the link's property store. The only way in is a file
/// item, and a task lives in memory, so we write it to a temporary file.
/// (The link's item id list cannot see that store; a probe showed this.)
fn stored_title(data: &[u8]) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNT: AtomicU32 = AtomicU32::new(0);

    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let temp =
        std::env::temp_dir().join(format!("officiumsera-task-{}-{n}.lnk", std::process::id()));
    if std::fs::write(&temp, data).is_err() {
        return String::new();
    }
    let path = HSTRING::from(temp.to_string_lossy().as_ref());
    let title = unsafe { SHCreateItemFromParsingName(&path, None::<&IBindCtx>) }
        .ok()
        .and_then(|item: IShellItem| item.cast::<IShellItem2>().ok())
        .and_then(|item| unsafe { item.GetString(&PKEY_TITLE) }.ok())
        .map(take_string)
        .unwrap_or_default();
    let _ = std::fs::remove_file(&temp);
    title
}

/// The app id of a packaged (Store) process. Terminal, Settings and the like
/// carry one; a classic process does not.
fn process_aumid(hwnd: isize) -> Option<String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let mut pid = 0u32;
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
            HWND(hwnd as *mut c_void),
            Some(&mut pid),
        );
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let result =
            GetApplicationUserModelId(HANDLE(process.0), &mut len, PWSTR(buf.as_mut_ptr()));
        let _ = CloseHandle(process);
        if result.0 != 0 || len == 0 {
            return None;
        }
        let text = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        let text = text.trim_end_matches('\0').to_string();
        (!text.is_empty()).then_some(text)
    }
}

/// App ids to try for a window, most specific first.
fn app_ids(hwnd: isize, exe: Option<&Path>) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    if let Some(id) = window_aumid(hwnd) {
        ids.push(id);
    }
    if let Some(id) = process_aumid(hwnd) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if let Some(exe) = exe {
        // The shortcut's id is exact, so try it before the path guesses.
        if let Some(id) = shortcut_aumid(exe) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        for id in candidates(&exe.to_string_lossy()) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

/// Recent entries of a window's jump list, as the shell stores them.
pub fn recent(hwnd: isize, exe: Option<&Path>, max: usize) -> Vec<Item> {
    entries(hwnd, exe, false, max)
}

/// The app's own tasks ("New window" and the like).
pub fn tasks(hwnd: isize, exe: Option<&Path>, max: usize) -> Vec<Item> {
    entries(hwnd, exe, true, max)
}

/// Recent entries of an app's jump list, for an app id the caller already has
/// (a shortcut's AppUserModelID).
pub fn recent_for(id: &str, max: usize) -> Vec<Item> {
    for_id(id, false, max)
}

/// The app's own tasks, for an app id the caller already has.
pub fn tasks_for(id: &str, max: usize) -> Vec<Item> {
    for_id(id, true, max)
}

fn for_id(id: &str, custom: bool, max: usize) -> Vec<Item> {
    init_com();
    match list_file_hash(&app_hash(id), custom) {
        Some(file) => cached(&file).into_iter().take(max).collect(),
        None => Vec::new(),
    }
}

fn entries(hwnd: isize, exe: Option<&Path>, custom: bool, max: usize) -> Vec<Item> {
    init_com();
    let mut hashes: Vec<String> = app_ids(hwnd, exe)
        .into_iter()
        .map(|id| app_hash(&id))
        .collect();
    // An app id set only on the process is invisible to other programs. Its
    // jump list is still on disk, named by the hash of that id; the tasks in
    // the custom destinations file point at the program itself.
    if let Some(hash) = exe.and_then(custom_id) {
        hashes.push(hash);
    }
    for hash in hashes {
        if let Some(file) = list_file_hash(&hash, custom) {
            let items = cached(&file);
            if !items.is_empty() {
                return items.into_iter().take(max).collect();
            }
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_app_ids_match() {
        // Published values for the shell's app id hash.
        assert_eq!(app_hash("MICROSOFT.WINDOWS.EXPLORER"), "f01b4d95cf55d32a");
        assert_eq!(app_hash("Microsoft.Windows.Explorer"), "f01b4d95cf55d32a");
    }

    #[test]
    fn candidates_start_with_the_plain_path() {
        let list = candidates(r"C:\Some App\app.exe");
        assert_eq!(list[0], r"C:\Some App\app.exe");
    }

    #[test]
    fn empty_window_has_no_app_id() {
        assert_eq!(window_aumid(0), None);
    }

    #[test]
    fn unknown_program_has_no_shortcut_id() {
        assert_eq!(shortcut_aumid(Path::new(r"C:\No Such App\none.exe")), None);
    }
}
