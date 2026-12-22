//! Clipboard manager: keeps the last few text items copied or cut, and a short
//! list of pinned items. A click on the bar button opens a menu; a click on an
//! item copies it back to the Windows clipboard. Recent items stay in memory;
//! pinned items are saved to clipboard_pins.json in the config folder.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use slint::ComponentHandle;

use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, EnumClipboardFormats,
    GetClipboardData, GetClipboardFormatNameW, GetClipboardOwner, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetForegroundWindow, LoadCursorW, RegisterClassExW, IDC_ARROW,
    WINDOW_EX_STYLE, WM_CLIPBOARDUPDATE, WNDCLASSEXW, WS_OVERLAPPED,
};

use super::Module;
use crate::ui::{ClipboardState, PanelWindow};

/// `CF_UNICODETEXT`: the clipboard holds UTF-16 text with a final zero.
const CF_UNICODETEXT: u32 = 13;
/// Texts larger than this are not kept. Copying a whole document must not fill
/// the bar's memory.
const MAX_TEXT_CHARS: usize = 100_000;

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

/// The lists, with the rules on their own so they can be tested without
/// Windows' clipboard.
#[derive(Debug, Default, PartialEq, Eq)]
struct History {
    recent: Vec<String>,
    pinned: Vec<String>,
}

impl History {
    /// A text that was just copied or cut goes to the top of the recent list.
    /// A pinned text stays in the pinned list only.
    fn record(&mut self, text: &str, limits: Limits) {
        if self.pinned.iter().any(|p| p == text) {
            return;
        }
        self.recent.retain(|r| r != text);
        self.recent.insert(0, text.to_string());
        self.recent.truncate(limits.items);
    }

    /// Pin a text at the top of the pinned list. A new pin beyond the limit
    /// drops the oldest pin.
    fn pin(&mut self, text: &str, limits: Limits) {
        self.recent.retain(|r| r != text);
        self.pinned.retain(|p| p != text);
        self.pinned.insert(0, text.to_string());
        self.pinned.truncate(limits.pins);
    }

    /// Unpin a text. It goes back to the top of the recent list, so a click on
    /// Unpin does not lose it.
    fn unpin(&mut self, text: &str, limits: Limits) {
        self.pinned.retain(|p| p != text);
        self.recent.retain(|r| r != text);
        self.recent.insert(0, text.to_string());
        self.recent.truncate(limits.items);
    }

    /// Remove a text from both lists. True when a pinned text was removed.
    fn remove(&mut self, text: &str) -> bool {
        self.recent.retain(|r| r != text);
        let before = self.pinned.len();
        self.pinned.retain(|p| p != text);
        before != self.pinned.len()
    }

    /// Cut both lists to the limits the config gives now, and keep a pinned
    /// text out of the recent list.
    fn trim(&mut self, limits: Limits) {
        self.pinned.truncate(limits.pins);
        let pinned = self.pinned.clone();
        self.recent.truncate(limits.items);
        self.recent.retain(|r| !pinned.contains(r));
    }
}

struct Store {
    history: History,
    /// The text this program wrote to the clipboard. The update message for
    /// that write is skipped, so a click on a menu item is not a new copy.
    last_set: Option<String>,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::new(Store {
        history: History {
            recent: Vec::new(),
            pinned: load_pins(),
        },
        last_set: None,
    });
    static LISTENER: Cell<isize> = const { Cell::new(0) };
    /// True while new copies are not recorded.
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    /// The bar windows that show the clipboard button, to update its paused look.
    static PANELS: RefCell<Vec<slint::Weak<PanelWindow>>> = const { RefCell::new(Vec::new()) };
}

fn pins_path() -> std::path::PathBuf {
    crate::config::config_dir().join("clipboard_pins.json")
}

/// The pinned texts saved last time, without blanks or repeats.
fn load_pins() -> Vec<String> {
    let text = std::fs::read_to_string(pins_path()).unwrap_or_default();
    clean_pins(serde_json::from_str::<Vec<String>>(&text).unwrap_or_default())
}

fn clean_pins(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for text in list {
        if out.contains(&text) || text.trim().is_empty() || text.chars().count() > MAX_TEXT_CHARS {
            continue;
        }
        out.push(text);
    }
    out
}

fn write_pins(list: &[String]) {
    let dir = crate::config::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let text = match serde_json::to_string_pretty(list) {
        Ok(t) => t,
        Err(e) => {
            crate::warn!("clipboard: could not save the pins: {e}");
            return;
        }
    };
    if let Err(e) = std::fs::write(pins_path(), text) {
        crate::warn!("clipboard: could not save the pins: {e}");
    }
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

/// Read the clipboard text, or None when it holds no text now or the program
/// that copied it marked it private.
fn read_clipboard(owner: HWND) -> Option<String> {
    let private_source = password_manager_source();
    unsafe {
        if OpenClipboard(owner).is_err() {
            return None;
        }
        if private_source || private_clipboard() {
            let _ = CloseClipboard();
            return None;
        }
        let mut text = None;
        if let Ok(handle) = GetClipboardData(CF_UNICODETEXT) {
            let mem = HGLOBAL(handle.0);
            let ptr = GlobalLock(mem) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while len <= MAX_TEXT_CHARS && *ptr.add(len) != 0 {
                    len += 1;
                }
                text = Some(String::from_utf16_lossy(std::slice::from_raw_parts(
                    ptr, len,
                )));
                let _ = GlobalUnlock(mem);
            }
        }
        let _ = CloseClipboard();
        text
    }
}

/// Put a text on the Windows clipboard.
fn write_clipboard(owner: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(owner).is_err() {
            return false;
        }
        if EmptyClipboard().is_err() {
            let _ = CloseClipboard();
            return false;
        }
        let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(mem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(mem);
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(mem);
        if SetClipboardData(CF_UNICODETEXT, HANDLE(mem.0)).is_err() {
            let _ = GlobalFree(mem);
            let _ = CloseClipboard();
            return false;
        }
        let _ = CloseClipboard();
        true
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

/// The clipboard changed. Keep the text when it is new, and skip the update
/// for a text this program wrote itself.
fn on_update() {
    if paused() {
        STORE.with(|store| store.borrow_mut().last_set = None);
        return;
    }
    let raw = LISTENER.with(|l| l.get());
    let Some(text) = read_clipboard(HWND(raw as *mut c_void)) else {
        return;
    };
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        if store.last_set.as_deref() == Some(text.as_str()) {
            store.last_set = None;
            return;
        }
        store.last_set = None;
        if text.trim().is_empty() || text.chars().count() > MAX_TEXT_CHARS {
            return;
        }
        store.history.record(&text, limits);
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
pub fn items() -> (Vec<String>, Vec<String>) {
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.history.trim(limits);
        (store.history.pinned.clone(), store.history.recent.clone())
    })
}

/// A menu label for one text: one line, at most 56 characters.
pub fn snippet(text: &str) -> String {
    const MAX: usize = 56;
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MAX {
        return line;
    }
    let mut out: String = line.chars().take(MAX).collect();
    out.push_str("...");
    out
}

/// Copy a menu item back to the Windows clipboard. A recent item moves back to
/// the top; a pinned item stays where it is.
pub fn copy_text(text: &str) {
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        if !store.history.pinned.iter().any(|p| p == text) {
            store.history.record(text, limits);
        }
        store.last_set = Some(text.to_string());
    });
    let raw = LISTENER.with(|l| l.get());
    if !write_clipboard(HWND(raw as *mut c_void), text) {
        STORE.with(|store| store.borrow_mut().last_set = None);
    }
}

/// Remove a menu item from both lists.
pub fn remove(text: &str) {
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        if store.history.remove(text) {
            write_pins(&store.history.pinned);
        }
    });
}

/// Pin a menu item. It leaves the recent list and sits at the top of the
/// pinned list.
pub fn pin(text: &str) {
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.history.pin(text, limits);
        write_pins(&store.history.pinned);
    });
}

/// Unpin a menu item. It returns to the top of the recent list.
pub fn unpin(text: &str) {
    let limits = limits();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.history.unpin(text, limits);
        write_pins(&store.history.pinned);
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
                "Clipboard\nNo copied text yet".to_string()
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

    #[test]
    fn a_new_copy_goes_to_the_top_and_drops_the_oldest() {
        let mut h = History::default();
        let l = lim(3, 2);
        for t in ["one", "two", "three"] {
            h.record(t, l);
        }
        assert_eq!(h.recent, ["three", "two", "one"]);
        h.record("two", l);
        assert_eq!(h.recent, ["two", "three", "one"]);
        h.record("four", l);
        assert_eq!(h.recent, ["four", "two", "three"]);
    }

    #[test]
    fn pinned_texts_stay_out_of_recent_and_new_pins_drop_the_oldest() {
        let mut h = History::default();
        let l = lim(3, 2);
        h.record("one", l);
        h.record("two", l);
        h.pin("two", l);
        assert_eq!(h.pinned, ["two"]);
        assert_eq!(h.recent, ["one"]);
        h.record("two", l);
        assert_eq!(h.recent, ["one"]);
        h.pin("three", l);
        h.pin("four", l);
        assert_eq!(h.pinned, ["four", "three"]);
    }

    #[test]
    fn unpin_returns_a_text_to_recent() {
        let mut h = History::default();
        let l = lim(2, 2);
        h.pin("keep", l);
        h.record("a", l);
        h.record("b", l);
        h.unpin("keep", l);
        assert!(h.pinned.is_empty());
        assert_eq!(h.recent, ["keep", "b"]);
    }

    #[test]
    fn trim_cuts_lists_to_the_limits_and_removes_duplicates() {
        let mut h = History::default();
        h.record("a", lim(5, 5));
        h.record("b", lim(5, 5));
        h.record("c", lim(5, 5));
        h.pin("c", lim(5, 5));
        h.pin("d", lim(5, 5));
        h.trim(lim(1, 1));
        assert_eq!(h.pinned, ["d"]);
        assert_eq!(h.recent, ["b"]);
        assert_eq!(h.recent.len(), 1);
    }

    #[test]
    fn clean_pins_skips_blanks_and_repeats() {
        let pins = clean_pins(vec![
            "one".to_string(),
            "".to_string(),
            "  ".to_string(),
            "one".to_string(),
            "two".to_string(),
        ]);
        assert_eq!(pins, ["one", "two"]);
    }

    #[test]
    fn remove_clears_an_entry_from_either_list() {
        let mut h = History::default();
        let l = lim(3, 2);
        h.record("a", l);
        h.pin("b", l);
        h.record("c", l);
        assert!(h.remove("b"));
        assert!(!h.remove("b"));
        assert!(!h.remove("a"));
        assert!(h.pinned.is_empty());
        assert_eq!(h.recent, ["c"]);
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
        assert_eq!(snippet("  hello\n\tworld  "), "hello world");
        let long = "x".repeat(80);
        let short = snippet(&long);
        assert_eq!(short.chars().count(), 59);
        assert!(short.ends_with("..."));
    }
}
