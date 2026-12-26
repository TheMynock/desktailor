//! Clipboard manager: keeps the last few items copied or cut (text, copied
//! files and pictures) and a short list of pinned items. A click on the bar
//! button opens a menu; a click on an item copies it back to the Windows
//! clipboard. Pinned items are always saved to clipboard.json in the config
//! folder. Recent items are saved there too when "Save recent items" is on in
//! the module settings; picture data is saved beside it in clipboard_images.
//! Text that a program marks as private, as password managers do, is left out.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use slint::ComponentHandle;

use windows::core::w;
use windows::Win32::Foundation::{
    GlobalFree, BOOL, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, EnumClipboardFormats,
    GetClipboardData, GetClipboardFormatNameW, GetClipboardOwner, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetForegroundWindow, LoadCursorW, RegisterClassExW, IDC_ARROW,
    WINDOW_EX_STYLE, WM_CLIPBOARDUPDATE, WNDCLASSEXW, WS_OVERLAPPED,
};

use super::Module;
use crate::ui::{ClipboardState, PanelWindow};

/// Clipboard formats: Unicode text, a list of files, and two bitmap forms.
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;

/// Texts larger than this are not kept. Copying a whole document must not fill
/// the bar's memory.
const MAX_TEXT_CHARS: usize = 100_000;
/// Pictures larger than this are not kept.
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// Copied file lists larger than this are not kept.
const MAX_FILES: usize = 64;

/// One item the clipboard manager keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Text(String),
    /// Copied files, as full paths.
    Files(Vec<String>),
    /// A picture in the clipboard's own bitmap form: its size, the bitmap
    /// bytes (`CF_DIB` or `CF_DIBV5`) and whether they are the V5 form.
    Image {
        width: u32,
        height: u32,
        dib: Vec<u8>,
        v5: bool,
    },
}

impl Item {
    /// True when the item fits the list's rules.
    fn usable(&self) -> bool {
        match self {
            Item::Text(text) => !text.trim().is_empty() && text.chars().count() <= MAX_TEXT_CHARS,
            Item::Files(files) => !files.is_empty() && files.len() <= MAX_FILES,
            Item::Image {
                width, height, dib, ..
            } => {
                *width > 0
                    && *height > 0
                    && !dib.is_empty()
                    && dib.len() <= MAX_IMAGE_BYTES
                    && dib.len() >= 40
            }
        }
    }
}

/// The recent and pinned list sizes the config gives now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limits {
    items: usize,
    pins: usize,
}

fn limits() -> Limits {
    let cfg = crate::config::file_config().clipboard;
    Limits {
        items: cfg.items.clamp(
            crate::config::CLIPBOARD_ITEMS_MIN,
            crate::config::CLIPBOARD_ITEMS_MAX,
        ) as usize,
        pins: cfg.pins.clamp(
            crate::config::CLIPBOARD_PINS_MIN,
            crate::config::CLIPBOARD_PINS_MAX,
        ) as usize,
    }
}

/// True when recent items are saved between restarts.
fn keep_recent() -> bool {
    crate::config::file_config().clipboard.save_recent
}

/// The lists, with the rules on their own so they can be tested without
/// Windows' clipboard.
#[derive(Debug, Default, PartialEq, Eq)]
struct History {
    recent: Vec<Item>,
    pinned: Vec<Item>,
}

impl History {
    /// An item that was just copied or cut goes to the top of the recent list.
    /// A pinned item stays in the pinned list only.
    fn record(&mut self, item: &Item, limits: Limits) {
        if self.pinned.contains(item) {
            return;
        }
        self.recent.retain(|r| r != item);
        self.recent.insert(0, item.clone());
        self.recent.truncate(limits.items);
    }

    /// Pin an item at the top of the pinned list. A new pin beyond the limit
    /// drops the oldest pin.
    fn pin(&mut self, item: &Item, limits: Limits) {
        self.recent.retain(|r| r != item);
        self.pinned.retain(|p| p != item);
        self.pinned.insert(0, item.clone());
        self.pinned.truncate(limits.pins);
    }

    /// Unpin an item. It goes back to the top of the recent list, so a click
    /// on Unpin does not lose it.
    fn unpin(&mut self, item: &Item, limits: Limits) {
        self.pinned.retain(|p| p != item);
        self.recent.retain(|r| r != item);
        self.recent.insert(0, item.clone());
        self.recent.truncate(limits.items);
    }

    /// Remove an item from both lists. True when a pinned item was removed.
    fn remove(&mut self, item: &Item) -> bool {
        self.recent.retain(|r| r != item);
        let before = self.pinned.len();
        self.pinned.retain(|p| p != item);
        before != self.pinned.len()
    }

    /// Cut both lists to the limits the config gives now, keep a pinned item
    /// out of the recent list, and drop repeats.
    fn trim(&mut self, limits: Limits) {
        let mut pins: Vec<Item> = Vec::new();
        for item in self.pinned.drain(..) {
            if !pins.contains(&item) {
                pins.push(item);
            }
        }
        pins.truncate(limits.pins);
        let mut recent: Vec<Item> = Vec::new();
        for item in self.recent.drain(..) {
            if !recent.contains(&item) && !pins.contains(&item) {
                recent.push(item);
            }
        }
        recent.truncate(limits.items);
        self.pinned = pins;
        self.recent = recent;
    }

    /// Empty both lists.
    fn clear(&mut self) {
        self.recent.clear();
        self.pinned.clear();
    }
}

struct Store {
    history: History,
    /// The item this program wrote to the clipboard. The update message for
    /// that write is skipped, so a click on a menu item is not a new copy.
    last_set: Option<Item>,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::new(Store {
        history: load_history(),
        last_set: None,
    });
    static LISTENER: Cell<isize> = const { Cell::new(0) };
    /// True while new copies are not recorded.
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    /// The bar windows that show the clipboard button, to update its paused look.
    static PANELS: RefCell<Vec<slint::Weak<PanelWindow>>> = const { RefCell::new(Vec::new()) };
}

fn history_path() -> PathBuf {
    crate::config::config_dir().join("clipboard.json")
}

/// The old pins-only file, read once when clipboard.json does not exist yet.
fn old_pins_path() -> PathBuf {
    crate::config::config_dir().join("clipboard_pins.json")
}

fn images_dir() -> PathBuf {
    crate::config::config_dir().join("clipboard_images")
}

/// One item as it is saved in clipboard.json. A picture is saved as a file in
/// clipboard_images, so the text file stays small.
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Saved {
    Text {
        text: String,
    },
    Files {
        files: Vec<String>,
    },
    Image {
        width: u32,
        height: u32,
        file: String,
        #[serde(default)]
        v5: bool,
    },
}

#[derive(Serialize, Deserialize, Default)]
struct SavedFile {
    #[serde(default)]
    pins: Vec<Saved>,
    #[serde(default)]
    recent: Vec<Saved>,
}

/// A short stable hash for a picture's file name.
fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Save the pinned list, and the recent list when that option is on. The
/// picture files that are no longer used are removed.
fn save_history(history: &History) {
    let keep_recent = keep_recent();
    let mut written: Vec<String> = Vec::new();
    let mut saved = SavedFile::default();
    for item in &history.pinned {
        if let Some(entry) = save_item(item, &mut written) {
            saved.pins.push(entry);
        }
    }
    if keep_recent {
        for item in &history.recent {
            if let Some(entry) = save_item(item, &mut written) {
                saved.recent.push(entry);
            }
        }
    }
    let dir = crate::config::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    match serde_json::to_string_pretty(&saved) {
        Ok(text) => {
            if let Err(e) = std::fs::write(history_path(), text) {
                crate::warn!("clipboard: could not save the list: {e}");
            }
        }
        Err(e) => crate::warn!("clipboard: could not save the list: {e}"),
    }
    if let Ok(entries) = std::fs::read_dir(images_dir()) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !written.contains(&name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// One item as a saved entry. A picture's bytes go into clipboard_images;
/// None when that file cannot be written.
fn save_item(item: &Item, written: &mut Vec<String>) -> Option<Saved> {
    Some(match item {
        Item::Text(text) => Saved::Text { text: text.clone() },
        Item::Files(files) => Saved::Files {
            files: files.clone(),
        },
        Item::Image {
            width,
            height,
            dib,
            v5,
        } => {
            let dir = images_dir();
            if let Err(e) = std::fs::create_dir_all(&dir) {
                crate::warn!("clipboard: could not save the picture: {e}");
                return None;
            }
            let file = format!("img_{:016x}.dib", hash_bytes(dib));
            let path = dir.join(&file);
            let same = std::fs::metadata(&path)
                .map(|m| m.len() as usize == dib.len())
                .unwrap_or(false);
            if !same {
                if let Err(e) = std::fs::write(&path, dib) {
                    crate::warn!("clipboard: could not save the picture: {e}");
                    return None;
                }
            }
            written.push(file.clone());
            Saved::Image {
                width: *width,
                height: *height,
                file,
                v5: *v5,
            }
        }
    })
}

/// Turn a saved entry back into an item. None when its data is missing.
fn load_item(saved: Saved) -> Option<Item> {
    let item = match saved {
        Saved::Text { text } => Item::Text(text),
        Saved::Files { files } => Item::Files(files),
        Saved::Image {
            width,
            height,
            file,
            v5,
        } => {
            // Only a plain file name is read, so a bad entry cannot point
            // outside the clipboard_images folder.
            if file.is_empty()
                || file.contains(['/', '\\', ':'])
                || file.contains("..")
                || !file.ends_with(".dib")
            {
                return None;
            }
            let dib = std::fs::read(images_dir().join(file)).ok()?;
            Item::Image {
                width,
                height,
                dib,
                v5,
            }
        }
    };
    item.usable().then_some(item)
}

fn load_history() -> History {
    if let Ok(text) = std::fs::read_to_string(history_path()) {
        if let Ok(saved) = serde_json::from_str::<SavedFile>(&text) {
            let mut history = History::default();
            for entry in saved.pins {
                if let Some(item) = load_item(entry) {
                    if !history.pinned.contains(&item) {
                        history.pinned.push(item);
                    }
                }
            }
            for entry in saved.recent {
                if let Some(item) = load_item(entry) {
                    if !history.recent.contains(&item) && !history.pinned.contains(&item) {
                        history.recent.push(item);
                    }
                }
            }
            return history;
        }
        crate::warn!("clipboard: could not read clipboard.json");
    }
    // The old pins file: a plain list of texts.
    let text = std::fs::read_to_string(old_pins_path()).unwrap_or_default();
    let texts: Vec<String> = serde_json::from_str::<Vec<String>>(&text).unwrap_or_default();
    let mut history = History::default();
    for text in texts {
        let item = Item::Text(text);
        if item.usable() && !history.pinned.contains(&item) {
            history.pinned.push(item);
        }
    }
    history
}

/// Clipboard format names that ask clipboard tools to leave the content alone.
/// The first two are the Windows markers; the others are formats some password
/// managers use in their place.
const PRIVATE_FORMAT_NAMES: &[&str] = &[
    "Clipboard Viewer Ignore",
    "ClipboardViewerIgnore",
    "ExcludeClipboardContentFromMonitorProcessing",
    "com.bitwarden.concealed",
    "application/x-bitwarden",
    "application/x-1password",
    "com.agilebits.onepassword",
    "KeePassClipFormat",
    "org.nspasteboard.ConcealedType",
    "application/x-nspasteboard-concealed-type",
];

/// DWORD clipboard formats that say no when their value is zero.
const PERMISSION_FORMAT_NAMES: &[&str] = &[
    "CanIncludeInClipboardHistory",
    "CanUploadToCloudClipboard",
    "CanUploadToClipboardHistory",
];

/// True when a permission format is zero. Some programs write the text "0".
unsafe fn format_is_zero(format: u32) -> bool {
    let Ok(handle) = GetClipboardData(format) else {
        return false;
    };
    let mem = HGLOBAL(handle.0);
    let size = GlobalSize(mem);
    let ptr = GlobalLock(mem) as *const u8;
    if ptr.is_null() {
        return false;
    }
    let mut no = false;
    if size >= std::mem::size_of::<u32>() {
        no = std::ptr::read_unaligned(ptr as *const u32) == 0;
    } else if (1..=2).contains(&size) {
        no = *ptr == b'0';
    }
    let _ = GlobalUnlock(mem);
    no
}

/// True when the program that put this data on the clipboard asked clipboard
/// tools to leave it alone. Password managers set these formats for copied
/// passwords and one-time codes; Windows' own clipboard history reads them.
unsafe fn private_clipboard() -> bool {
    let mut format = 0u32;
    loop {
        format = EnumClipboardFormats(format);
        if format == 0 {
            return false;
        }
        let mut buf = [0u16; 128];
        let len = GetClipboardFormatNameW(format, &mut buf);
        if len <= 0 {
            continue;
        }
        let name = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        if PRIVATE_FORMAT_NAMES
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
        {
            return true;
        }
        if PERMISSION_FORMAT_NAMES
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
            && format_is_zero(format)
        {
            return true;
        }
    }
}

/// Programs that copy passwords. Copies from these are skipped when the
/// clipboard has no privacy marker, for example when text was copied from a
/// field or by selecting it.
const PASSWORD_MANAGER_PROGRAMS: &[&str] = &[
    "bitwarden",
    "1password",
    "1password-browsersupport",
    "agilebits.onepassword.desktop",
    "agile1pagent",
    "keepass",
    "keepassx",
    "keepassxc",
    "lastpass",
    "lastapp",
    "lastapp_x64",
    "nplastpass",
    "enpass",
    "enpasshelper",
    "dashlane",
    "dashlaneplugin",
    "nordpass",
    "nordpass-background-app",
    "protonpass",
    "keeperpasswordmanager",
    "bdapppassmgr",
    "bdwtxag",
    "pmbxag",
    "icloudpasswords",
    "robotaskbaricon",
    "robotaskbaricon-x64",
    "rf-chrome-nm-host",
    "stpass",
    "pwsafe",
    "pwmtower",
    "pwmconsole",
    "safeincloud",
    "samsungpass",
    "splashid desktop",
    "truekey",
    "msecure",
    "passbolt",
    "passwordboss",
    "passworddepot",
    "pwdmanager",
    "pass-winmenu",
    "padloc",
    "psono",
    "buttercup",
    "authpass",
    "keeweb",
    "keyguard",
    "remembear",
    "remembear.app",
    "proton authenticator",
    "proton-authenticator",
    "authy desktop",
    "winauth",
    "yubioath-desktop",
];

/// True when an executable path or name belongs to a password manager.
fn is_password_manager_program(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit(['\\', '/']).next().unwrap_or(lower.as_str());
    let stem = name.strip_suffix(".exe").unwrap_or(name);
    PASSWORD_MANAGER_PROGRAMS.contains(&stem)
}

/// True when the window that owns the clipboard belongs to a password manager.
/// Some tools set no owner window, so the window in front is used instead.
fn password_manager_source() -> bool {
    let hwnd = unsafe {
        let owner = GetClipboardOwner().unwrap_or_default();
        if !owner.0.is_null() {
            owner
        } else {
            GetForegroundWindow()
        }
    };
    if hwnd.0.is_null() {
        return false;
    }
    super::icons::program_path(hwnd).is_some_and(|path| is_password_manager_program(&path))
}

/// Read the clipboard as a text, a file list or a picture. None when it holds
/// none of these now or the program that copied it marked it private.
fn read_clipboard(owner: HWND) -> Option<Item> {
    let private_source = password_manager_source();
    unsafe {
        if OpenClipboard(owner).is_err() {
            return None;
        }
        if private_source || private_clipboard() {
            let _ = CloseClipboard();
            return None;
        }
        let item = read_text()
            .or_else(|| read_files())
            .or_else(|| read_image());
        let _ = CloseClipboard();
        item
    }
}

/// The clipboard text, when it has some. The clipboard must be open.
unsafe fn read_text() -> Option<Item> {
    let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
    let mem = HGLOBAL(handle.0);
    let ptr = GlobalLock(mem) as *const u16;
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while len <= MAX_TEXT_CHARS && *ptr.add(len) != 0 {
        len += 1;
    }
    let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
    let _ = GlobalUnlock(mem);
    let item = Item::Text(text);
    item.usable().then_some(item)
}

/// The copied file list, when the clipboard has one. The clipboard must be open.
unsafe fn read_files() -> Option<Item> {
    let handle = GetClipboardData(CF_HDROP).ok()?;
    let hdrop = HDROP(handle.0);
    let count = DragQueryFileW(hdrop, u32::MAX, None) as usize;
    let mut files: Vec<String> = Vec::new();
    for index in 0..count.min(MAX_FILES) {
        let len = DragQueryFileW(hdrop, index as u32, None) as usize;
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; len + 1];
        let got = DragQueryFileW(hdrop, index as u32, Some(&mut buf)) as usize;
        if got == 0 {
            continue;
        }
        buf.truncate(got);
        let path = String::from_utf16_lossy(&buf);
        if !path.is_empty() && !files.contains(&path) {
            files.push(path);
        }
    }
    let item = Item::Files(files);
    item.usable().then_some(item)
}

/// The copied picture, when the clipboard has one. The clipboard must be open.
unsafe fn read_image() -> Option<Item> {
    for format in [CF_DIB, CF_DIBV5] {
        let Ok(handle) = GetClipboardData(format) else {
            continue;
        };
        let mem = HGLOBAL(handle.0);
        let size = GlobalSize(mem);
        if !(40..=MAX_IMAGE_BYTES).contains(&size) {
            continue;
        }
        let ptr = GlobalLock(mem) as *const u8;
        if ptr.is_null() {
            continue;
        }
        let dib = std::slice::from_raw_parts(ptr, size).to_vec();
        let _ = GlobalUnlock(mem);
        // A bitmap header starts with its size, then the width and the
        // height as signed numbers. A negative height means a top-down bitmap.
        let width = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]);
        let height = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]);
        if width <= 0 || height == 0 {
            continue;
        }
        let item = Item::Image {
            width: width as u32,
            height: height.unsigned_abs(),
            dib,
            v5: format == CF_DIBV5,
        };
        if item.usable() {
            return Some(item);
        }
    }
    None
}

/// Put bytes on the clipboard in one format.
unsafe fn write_raw(owner: HWND, format: u32, bytes: &[u8]) -> bool {
    if OpenClipboard(owner).is_err() {
        return false;
    }
    if EmptyClipboard().is_err() {
        let _ = CloseClipboard();
        return false;
    }
    let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else {
        let _ = CloseClipboard();
        return false;
    };
    let ptr = GlobalLock(mem) as *mut u8;
    if ptr.is_null() {
        let _ = GlobalFree(mem);
        let _ = CloseClipboard();
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    let _ = GlobalUnlock(mem);
    if SetClipboardData(format, HANDLE(mem.0)).is_err() {
        let _ = GlobalFree(mem);
        let _ = CloseClipboard();
        return false;
    }
    let _ = CloseClipboard();
    true
}

/// The bytes of a `CF_HDROP` list: a `DROPFILES` header, then each path as
/// UTF-16 with a zero after it, and a second zero after the last path.
fn files_bytes(files: &[String]) -> Vec<u8> {
    let header = std::mem::size_of::<DROPFILES>();
    let mut bytes = vec![0u8; header];
    let drop = DROPFILES {
        pFiles: header as u32,
        pt: POINT::default(),
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    unsafe {
        std::ptr::write_unaligned(bytes.as_mut_ptr() as *mut DROPFILES, drop);
    }
    for file in files {
        for unit in file.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// Put an item on the Windows clipboard.
fn write_item(owner: HWND, item: &Item) -> bool {
    match item {
        Item::Text(text) => {
            let bytes: Vec<u8> = text
                .encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            unsafe { write_raw(owner, CF_UNICODETEXT, &bytes) }
        }
        Item::Files(files) => unsafe { write_raw(owner, CF_HDROP, &files_bytes(files)) },
        Item::Image { dib, v5, .. } => unsafe {
            write_raw(owner, if *v5 { CF_DIBV5 } else { CF_DIB }, dib)
        },
    }
}

/// Create the hidden window that hears `WM_CLIPBOARDUPDATE` once, and return
/// its handle (0 when Windows refused). It lives as long as the program.
fn listener() -> isize {
    LISTENER.with(|slot| {
        if slot.get() != 0 {
            return slot.get();
        }
        let hwnd = unsafe {
            let Ok(hinstance) = GetModuleHandleW(None) else {
                return 0;
            };
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(clip_proc),
                hInstance: hinstance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: w!("OfficiumseraClipboard"),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
            match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("OfficiumseraClipboard"),
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                hinstance,
                None,
            ) {
                Ok(w) => w,
                Err(e) => {
                    crate::warn!("clipboard: could not create the listener window: {e}");
                    return 0;
                }
            }
        };
        if unsafe { AddClipboardFormatListener(hwnd) }.is_err() {
            crate::warn!("clipboard: could not watch the clipboard");
        }
        let raw = hwnd.0 as isize;
        slot.set(raw);
        raw
    })
}

/// The clipboard changed. Keep the item when it is new, and skip the update
/// for an item this program wrote itself.
fn on_update() {
    if paused() {
        STORE.with(|store| store.borrow_mut().last_set = None);
        return;
    }
    let raw = LISTENER.with(|l| l.get());
    let Some(item) = read_clipboard(HWND(raw as *mut c_void)) else {
        return;
    };
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        if store.last_set.as_ref() == Some(&item) {
            store.last_set = None;
            return;
        }
        store.last_set = None;
        if !item.usable() {
            return;
        }
        store.history.record(&item, limits);
        if keep_recent() {
            save_history(&store.history);
        }
    });
}

unsafe extern "system" fn clip_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        on_update();
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// True while new copies are not recorded.
pub fn paused() -> bool {
    PAUSED.with(|p| p.get())
}

/// Turn recording on or off, and update the clipboard button.
pub fn toggle_paused() -> bool {
    let now = PAUSED.with(|p| {
        let now = !p.get();
        p.set(now);
        now
    });
    PANELS.with(|panels| {
        panels.borrow_mut().retain(|weak| {
            let Some(ui) = weak.upgrade() else {
                return false;
            };
            ui.global::<ClipboardState>().set_paused(now);
            true
        });
    });
    now
}

/// The pinned and recent lists the menu shows, within the limits now.
pub fn items() -> (Vec<Item>, Vec<Item>) {
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.history.trim(limits);
        (store.history.pinned.clone(), store.history.recent.clone())
    })
}

/// A menu label for one item: one line, at most 56 characters.
pub fn snippet(item: &Item) -> String {
    match item {
        Item::Text(text) => short_line(text),
        Item::Files(files) => {
            let names: Vec<String> = files
                .iter()
                .map(|file| {
                    Path::new(file)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| file.clone())
                })
                .collect();
            let text = if names.len() == 1 {
                names[0].clone()
            } else {
                format!("{} files: {}", names.len(), names.join(", "))
            };
            short_line(&text)
        }
        Item::Image { width, height, .. } => format!("Image {width} x {height}"),
    }
}

/// One line, at most 56 characters, with "..." at the end when it was cut.
fn short_line(text: &str) -> String {
    const MAX: usize = 56;
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MAX {
        return line;
    }
    let mut out: String = line.chars().take(MAX).collect();
    out.push_str("...");
    out
}

/// Copy an item back to the Windows clipboard. A recent item moves back to the
/// top; a pinned item stays where it is.
pub fn copy_item(item: &Item) {
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        if !store.history.pinned.contains(item) {
            store.history.record(item, limits);
            if keep_recent() {
                save_history(&store.history);
            }
        }
        store.last_set = Some(item.clone());
    });
    let raw = LISTENER.with(|l| l.get());
    if !write_item(HWND(raw as *mut c_void), item) {
        STORE.with(|store| store.borrow_mut().last_set = None);
    }
}

/// Copy a text back to the Windows clipboard.
pub fn copy_text(text: &str) {
    copy_item(&Item::Text(text.to_string()));
}

/// Remove a menu item from both lists.
pub fn remove(item: &Item) {
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        if store.history.remove(item) || keep_recent() {
            save_history(&store.history);
        }
    });
}

/// Pin a menu item. It leaves the recent list and sits at the top of the
/// pinned list.
pub fn pin(item: &Item) {
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.history.pin(item, limits);
        save_history(&store.history);
    });
}

/// Unpin a menu item. It returns to the top of the recent list.
pub fn unpin(item: &Item) {
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.history.unpin(item, limits);
        save_history(&store.history);
    });
}

/// Empty the recent and pinned lists.
pub fn clear_all() {
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.history.clear();
        save_history(&store.history);
    });
}

pub struct ClipboardModule {
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl ClipboardModule {
    pub fn new() -> Self {
        ClipboardModule {
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(0)),
        }
    }
}

impl Module for ClipboardModule {
    fn kind(&self) -> &'static str {
        "clipboard"
    }

    fn preferred_size(&self, dpi: i32) -> Option<crate::layout::Size> {
        Some(crate::layout::Size::Fixed(40 * dpi / 96))
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        let _ = listener();
        crate::menu::wire();
        let state = ui.global::<ClipboardState>();
        state.set_paused(paused());
        state.on_open(crate::menu::show_clipboard);
        state.on_context(|| crate::menu::show_module("clipboard"));
        PANELS.with(|panels| panels.borrow_mut().push(ui.as_weak()));
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            if paused() {
                return "Clipboard (paused)\nClick to open".to_string();
            }
            let (pinned, recent) = items();
            if pinned.is_empty() && recent.is_empty() {
                "Clipboard\nNo copied items yet".to_string()
            } else {
                format!(
                    "Clipboard\n{} pinned · {} recent",
                    pinned.len(),
                    recent.len()
                )
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lim(items: usize, pins: usize) -> Limits {
        Limits { items, pins }
    }

    fn text(value: &str) -> Item {
        Item::Text(value.to_string())
    }

    fn texts(list: &[Item]) -> Vec<&str> {
        list.iter()
            .map(|item| match item {
                Item::Text(text) => text.as_str(),
                _ => "",
            })
            .collect()
    }

    fn dib_bytes(width: i32, height: i32) -> Vec<u8> {
        let mut dib = vec![0u8; 44];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&width.to_le_bytes());
        dib[8..12].copy_from_slice(&height.to_le_bytes());
        dib
    }

    #[test]
    fn a_new_copy_goes_to_the_top_and_drops_the_oldest() {
        let mut h = History::default();
        let l = lim(3, 2);
        for t in ["one", "two", "three"] {
            h.record(&text(t), l);
        }
        assert_eq!(texts(&h.recent), ["three", "two", "one"]);
        h.record(&text("two"), l);
        assert_eq!(texts(&h.recent), ["two", "three", "one"]);
        h.record(&text("four"), l);
        assert_eq!(texts(&h.recent), ["four", "two", "three"]);
    }

    #[test]
    fn pinned_texts_stay_out_of_recent_and_new_pins_drop_the_oldest() {
        let mut h = History::default();
        let l = lim(3, 2);
        h.record(&text("one"), l);
        h.record(&text("two"), l);
        h.pin(&text("two"), l);
        assert_eq!(texts(&h.pinned), ["two"]);
        assert_eq!(texts(&h.recent), ["one"]);
        h.record(&text("two"), l);
        assert_eq!(texts(&h.recent), ["one"]);
        h.pin(&text("three"), l);
        h.pin(&text("four"), l);
        assert_eq!(texts(&h.pinned), ["four", "three"]);
    }

    #[test]
    fn unpin_returns_a_text_to_recent() {
        let mut h = History::default();
        let l = lim(2, 2);
        h.pin(&text("keep"), l);
        h.record(&text("a"), l);
        h.record(&text("b"), l);
        h.unpin(&text("keep"), l);
        assert!(h.pinned.is_empty());
        assert_eq!(texts(&h.recent), ["keep", "b"]);
    }

    #[test]
    fn trim_cuts_lists_to_the_limits_and_removes_duplicates() {
        let mut h = History::default();
        h.record(&text("a"), lim(5, 5));
        h.record(&text("b"), lim(5, 5));
        h.record(&text("c"), lim(5, 5));
        h.pin(&text("c"), lim(5, 5));
        h.pin(&text("d"), lim(5, 5));
        h.trim(lim(1, 1));
        assert_eq!(texts(&h.pinned), ["d"]);
        assert_eq!(texts(&h.recent), ["b"]);
        assert_eq!(h.recent.len(), 1);
    }

    #[test]
    fn files_and_pictures_are_kept_and_deduplicated() {
        let mut h = History::default();
        let l = lim(3, 2);
        let files = Item::Files(vec![r"C:\a\one.txt".into(), r"C:\a\two.txt".into()]);
        let picture = Item::Image {
            width: 2,
            height: 3,
            dib: dib_bytes(2, 3),
            v5: false,
        };
        h.record(&text("words"), l);
        h.record(&files, l);
        h.record(&picture, l);
        h.record(&files, l);
        assert_eq!(h.recent.len(), 3);
        assert_eq!(h.recent[0], files);
        assert_eq!(h.recent[1], picture);
        h.pin(&picture, l);
        assert_eq!(h.pinned, vec![picture.clone()]);
        assert!(!h.recent.contains(&picture));
        assert!(h.remove(&picture));
        assert!(h.pinned.is_empty());
    }

    #[test]
    fn removing_and_clearing_works_on_any_item() {
        let mut h = History::default();
        let l = lim(3, 2);
        h.record(&text("a"), l);
        h.pin(&text("b"), l);
        h.record(&text("c"), l);
        assert!(h.remove(&text("b")));
        assert!(!h.remove(&text("b")));
        assert!(!h.remove(&text("a")));
        assert!(h.pinned.is_empty());
        assert_eq!(texts(&h.recent), ["c"]);
        h.clear();
        assert!(h.recent.is_empty() && h.pinned.is_empty());
    }

    #[test]
    fn item_rules_reject_blanks_and_oversized_pictures() {
        let ok = Item::Image {
            width: 2,
            height: 4,
            dib: dib_bytes(2, 4),
            v5: false,
        };
        assert!(ok.usable());
        assert!(!Item::Text("  \n ".to_string()).usable());
        assert!(!Item::Text("x".repeat(MAX_TEXT_CHARS + 1)).usable());
        assert!(!Item::Files(Vec::new()).usable());
        let huge = Item::Image {
            width: 2,
            height: 4,
            dib: vec![0u8; MAX_IMAGE_BYTES + 1],
            v5: false,
        };
        assert!(!huge.usable());
        let empty = Item::Image {
            width: 0,
            height: 4,
            dib: dib_bytes(0, 4),
            v5: false,
        };
        assert!(!empty.usable());
    }

    #[test]
    fn a_file_list_has_a_drop_header_and_wide_paths() {
        let bytes = files_bytes(&[r"C:\one.txt".to_string(), r"C:\two.txt".to_string()]);
        let header = std::mem::size_of::<DROPFILES>();
        assert!(bytes.len() > header);
        assert_eq!(bytes[header], b'C');
        assert_eq!(bytes[header + 1], 0);
        // Two paths with a zero after each, then one more zero at the end.
        let wide: Vec<u16> = bytes[header..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(wide.iter().filter(|&&u| u == 0).count(), 3);
    }

    #[test]
    fn a_picture_header_gives_its_size() {
        let dib = dib_bytes(800, -600);
        let width = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]);
        let height = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]);
        assert_eq!((width, height.unsigned_abs()), (800, 600));
    }

    #[test]
    fn pause_starts_off_and_toggles() {
        assert!(!paused());
        assert!(toggle_paused());
        assert!(paused());
        assert!(!toggle_paused());
    }

    #[test]
    fn password_manager_program_names_match() {
        assert!(is_password_manager_program(
            r"C:\Program Files\Bitwarden\Bitwarden.exe"
        ));
        assert!(is_password_manager_program(
            "C:/Program Files/KeePassXC/KeePassXC.EXE"
        ));
        assert!(is_password_manager_program("1Password.exe"));
        assert!(!is_password_manager_program(r"C:\Windows\explorer.exe"));
        assert!(!is_password_manager_program("chrome.exe"));
        assert!(!is_password_manager_program("bitwarden-helper.exe"));
    }

    #[test]
    fn a_snippet_is_one_short_line() {
        assert_eq!(snippet(&text("  hello\n\tworld  ")), "hello world");
        let long = "x".repeat(80);
        let short = snippet(&text(&long));
        assert_eq!(short.chars().count(), 59);
        assert!(short.ends_with("..."));
        assert_eq!(
            snippet(&Item::Files(vec![r"C:\docs\report.pdf".to_string()])),
            "report.pdf"
        );
        assert_eq!(
            snippet(&Item::Files(vec![
                r"C:\docs\a.txt".to_string(),
                r"C:\docs\b.txt".to_string()
            ])),
            "2 files: a.txt, b.txt"
        );
        assert_eq!(
            snippet(&Item::Image {
                width: 640,
                height: 480,
                dib: dib_bytes(640, 480),
                v5: false,
            }),
            "Image 640 x 480"
        );
    }
}
