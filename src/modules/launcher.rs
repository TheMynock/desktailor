//! Launcher: a grid button that opens the app list, and the pinned apps shown
//! in that list.
//!
//! The list lives in its own small window (src/popup.rs). The Start menu is
//! read and its icons are loaded while the bar is idle, so opening the list
//! does not wait for the shell.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use windows::Win32::UI::HiDpi::GetDpiForSystem;

use super::{icons, Module};
use crate::apps::{self, App};
use crate::config::{BarCfg, IconLook};
use crate::layout::Size;
use crate::ui::{AppItem, LauncherState, PanelWindow};

/// Icon size (logical px): big tiles in the popup, small rows in the list,
/// and the compact shortcut icons.
const PINNED_ICON_LOGICAL: i32 = 36;
const LIST_ICON_LOGICAL: i32 = 20;
const SHORTCUT_ICON_LOGICAL: i32 = 32;

#[link(name = "secur32")]
extern "system" {
    /// The account's display name (format 3, NameDisplay), as Windows shows it.
    fn GetUserNameExW(name_format: u32, name_buffer: *mut u16, size: *mut u32) -> u8;
}

/// One entry of the pinned list: an app, a folder of apps, or a separator.
#[derive(Clone)]
enum PinEntry {
    App(App),
    Folder { name: String, apps: Vec<App> },
    Separator,
}

/// One row of the list: a letter, a Start menu folder, or an app.
#[derive(Clone)]
enum Row {
    /// A letter of the alphabet: a title, not a button.
    Letter(String),
    /// An app at the top of the list: an index into `shown`.
    App(usize),
    /// A Start menu folder: an index into `folders`.
    Folder(usize),
    /// An item of a folder: its folder, then its place in that folder.
    Item(usize, usize),
    /// A launcher command row: an index into `actions`.
    Action(usize),
}

/// What a launcher command row does.
#[derive(Clone)]
enum Action {
    /// Put the calculator result on the clipboard.
    Copy(String),
    /// Open a web search in the browser.
    Web { url: String },
    /// Run a command line.
    Run(String),
    /// A hint row that does nothing when clicked.
    Hint,
}

/// One row a launcher command shows: the heading above it, its text, and what
/// a click does.
#[derive(Clone)]
struct ActionRow {
    heading: &'static str,
    title: String,
    action: Action,
}

/// A command typed in the launcher search box.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Command {
    /// `= sum`: a calculator sum.
    Calc(String),
    /// `g words`: a web search.
    Web {
        name: &'static str,
        base: &'static str,
        terms: String,
    },
    /// `> command`: a command line to run.
    Run(String),
}

/// Web search prefixes: the prefix word, the site name and its search address.
const WEB_PREFIXES: &[(&str, &str, &str)] = &[
    ("g", "Google", "https://www.google.com/search?q="),
    ("ddg", "DuckDuckGo", "https://duckduckgo.com/?q="),
    ("bing", "Bing", "https://www.bing.com/search?q="),
    (
        "w",
        "Wikipedia",
        "https://en.wikipedia.org/w/index.php?search=",
    ),
    (
        "yt",
        "YouTube",
        "https://www.youtube.com/results?search_query=",
    ),
];

/// Read the search text as a command. None when it is a normal search.
fn parse_command(text: &str) -> Option<Command> {
    let text = text.trim();
    if let Some(expr) = text.strip_prefix('=') {
        return Some(Command::Calc(expr.trim().to_string()));
    }
    if let Some(command) = text.strip_prefix('>') {
        return Some(Command::Run(command.trim().to_string()));
    }
    let mut parts = text.splitn(2, char::is_whitespace);
    let head = parts.next()?;
    let rest = parts.next().unwrap_or("").trim();
    if rest.is_empty() {
        return None;
    }
    let lower = head.to_ascii_lowercase();
    for (prefix, name, base) in WEB_PREFIXES {
        if lower == *prefix {
            return Some(Command::Web {
                name,
                base,
                terms: rest.to_string(),
            });
        }
    }
    None
}

/// The text of a web search in a form that fits in an address.
fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The row a command shows in the list.
fn command_row(command: Command) -> ActionRow {
    match command {
        Command::Calc(expr) => match crate::calc::evaluate(&expr) {
            Some(result) => ActionRow {
                heading: "Calculator",
                title: format!("= {result}"),
                action: Action::Copy(result),
            },
            None => ActionRow {
                heading: "Calculator",
                title: "Type a sum, for example = 2+2".to_string(),
                action: Action::Hint,
            },
        },
        Command::Web { name, base, terms } => ActionRow {
            heading: "Web search",
            title: format!("Search {name} for \"{terms}\""),
            action: Action::Web {
                url: format!("{base}{}", percent_encode(&terms)),
            },
        },
        Command::Run(command) if command.is_empty() => ActionRow {
            heading: "Run",
            title: "Type a command, for example > notepad".to_string(),
            action: Action::Hint,
        },
        Command::Run(command) => ActionRow {
            heading: "Run",
            title: format!("Run: {command}"),
            action: Action::Run(command),
        },
    }
}

/// One tile of the shortcuts section: a folder or a Windows place.
#[derive(Clone)]
struct Shortcut {
    title: String,
    /// The shell item whose picture the tile shows.
    icon: String,
    /// What a click does.
    action: ShortcutAction,
}

#[derive(Clone)]
enum ShortcutAction {
    /// Open a shell address or a program with the shell.
    Open(PathBuf),
    /// Send Win+R for the Windows Run dialog.
    Run,
}

/// The letters of the list, in order: A to Z, then the names that start with
/// a digit or a symbol.
const ALPHABET: [char; 27] = [
    'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S',
    'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '#',
];

/// The letter a name sits under.
fn initial(name: &str) -> char {
    let first = name.chars().next().unwrap_or('#').to_ascii_uppercase();
    if first.is_ascii_alphabetic() {
        first
    } else {
        '#'
    }
}

/// The path whose icon a row shows, if it has one.
fn icon_path(state: &State, row: &Row) -> Option<PathBuf> {
    match row {
        Row::Letter(_) => None,
        Row::Action(_) => None,
        Row::App(i) => state.shown.get(*i).map(|a| a.path.clone()),
        Row::Folder(f) => state.folders.get(*f).map(|f| f.path.clone()),
        Row::Item(f, i) => state
            .folders
            .get(*f)
            .and_then(|folder| folder.items.get(*i))
            .map(|a| a.path.clone()),
    }
}

#[derive(Default)]
struct State {
    /// Pinned entries from the config, resolved when the config is applied.
    pinned: Vec<PinEntry>,
    pinned_items: Vec<AppItem>,
    /// The folder open in the pinned column, if any: its name and apps.
    folder: Option<(String, Vec<App>)>,
    /// Recent apps and documents shown in their own section.
    recent: Vec<App>,
    recent_items: Vec<AppItem>,
    /// Shortcut tiles of the shortcuts section.
    shortcuts: Vec<Shortcut>,
    shortcut_items: Vec<AppItem>,
    /// The user header: the account name, its first letter and picture.
    user_name: String,
    user_initial: String,
    user_avatar: Option<Image>,
    /// The apps at the top of the list, hidden ones left out.
    apps: Vec<App>,
    /// The Start menu folders, each with its items.
    folders: Vec<apps::Folder>,
    /// The apps the list shows now: `apps`, kept to the search text.
    shown: Vec<App>,
    /// The list model, kept so rows can be filled without resetting the
    /// scroll position.
    apps_model: Option<Rc<VecModel<AppItem>>>,
    app_items: Vec<AppItem>,
    /// The rows of the list: letters, folders and apps, in the order shown.
    rows: Vec<Row>,
    /// The Start menu scan has arrived.
    scan_ready: bool,
    /// True for each row of `rows` that has its icon already.
    row_icons: Vec<bool>,
    /// Icons the worker still has to deliver.
    requested_icons: HashSet<(PathBuf, i32)>,
    /// The icon version this launcher last looked at.
    icon_version: u64,
    /// Search text from the list's search box.
    query: String,
    /// The folders that are open, by lower-case name.
    expanded: HashSet<String>,
    /// The letters down the right edge of the list, and the row of each.
    letters: Vec<String>,
    letter_rows: Vec<i32>,
    /// Results of the Windows search for settings, files and folders.
    hits: Vec<crate::search::Hit>,
    /// The rows of a launcher command: calculator, web search or run.
    actions: Vec<ActionRow>,
    /// Goes up with every search, so an old answer is dropped.
    search_seq: u64,
    icons: HashMap<(PathBuf, i32), Image>,
    /// The look the panel icons are drawn in now.
    look: IconLook,
    open: bool,
    max_rows: i32,
    /// True after the first config: later reloads change only what moved.
    configured: bool,
    /// The config, for the right-click menu (pin labels, jump lists).
    cfg: BarCfg,
    /// Where the bar put this module, in device pixels along its main axis.
    /// The popup opens next to it.
    slot_offset: i32,
    slot_length: i32,
}

pub struct LauncherModule {
    state: Rc<RefCell<State>>,
}

impl LauncherModule {
    pub fn new() -> Self {
        LauncherModule {
            state: Rc::new(RefCell::new(State {
                max_rows: 14,
                ..Default::default()
            })),
        }
    }
}

fn dpi() -> i32 {
    (unsafe { GetDpiForSystem() } as i32).max(96)
}

fn icon_px(logical: i32) -> i32 {
    logical * dpi() / 96
}

/// The icon for a path: the loaded one, or a blank while it loads on the
/// worker thread (see `icons::shell_image_async`).
fn icon_for(state: &mut State, path: &Path, px: i32) -> Image {
    let key = (path.to_path_buf(), px);
    if let Some(img) = state.icons.get(&key) {
        return img.clone();
    }
    let name = path.to_string_lossy();
    if let Some(img) = icons::shell_image_async(&name, px, state.look) {
        state.icons.insert(key, img.clone());
        return img;
    }
    // The shell had no picture for it: keep the blank and do not ask again.
    if let Some(None) = icons::shell_image_result(&name, px, state.look) {
        return Image::default();
    }
    state.requested_icons.insert(key);
    Image::default()
}

fn make_items(state: &mut State, apps: &[App], px: i32) -> Vec<AppItem> {
    apps.iter()
        .map(|app| AppItem {
            title: app.title.clone().into(),
            icon: icon_for(state, &app.path, px),
            header: false,
            folder: false,
            expanded: false,
            indented: false,
        })
        .collect()
}

/// The pinned tiles: apps, folders and separators. A separator is drawn as a
/// full-width line (`header`), a folder as one tile with the first app's icon.
fn make_pinned_items(state: &mut State, px: i32) -> Vec<AppItem> {
    let entries = state.pinned.clone();
    entries
        .iter()
        .map(|entry| match entry {
            PinEntry::App(app) => AppItem {
                title: app.title.clone().into(),
                icon: icon_for(state, &app.path, px),
                header: false,
                folder: false,
                expanded: false,
                indented: false,
            },
            PinEntry::Folder { name, apps } => {
                let icon = apps
                    .first()
                    .map(|a| icon_for(state, &a.path, px))
                    .unwrap_or_default();
                AppItem {
                    title: name.clone().into(),
                    icon,
                    header: false,
                    folder: true,
                    expanded: false,
                    indented: false,
                }
            }
            PinEntry::Separator => AppItem {
                title: "".into(),
                icon: Image::default(),
                header: true,
                folder: false,
                expanded: false,
                indented: false,
            },
        })
        .collect()
}

/// Build the shortcut tiles from the config list, or the default set.
fn read_shortcuts(cfg: &BarCfg) -> Vec<Shortcut> {
    cfg.launcher
        .shortcut_defs()
        .into_iter()
        .map(|def| {
            let icon = match def.word {
                "settings" => settings_exe().to_string_lossy().into_owned(),
                _ => def.target.to_string(),
            };
            let action = match def.word {
                "run" => ShortcutAction::Run,
                _ => ShortcutAction::Open(PathBuf::from(def.target)),
            };
            Shortcut {
                title: def.title.to_string(),
                icon,
                action,
            }
        })
        .collect()
}

/// The shortcut tiles as list items: their icons load on the icon worker.
fn make_shortcut_items(state: &mut State, shortcuts: &[Shortcut], px: i32) -> Vec<AppItem> {
    shortcuts
        .iter()
        .map(|shortcut| AppItem {
            title: shortcut.title.clone().into(),
            icon: icon_for(state, Path::new(&shortcut.icon), px),
            header: false,
            folder: false,
            expanded: false,
            indented: false,
        })
        .collect()
}

/// The account's display name, as the Windows Start menu shows it (for
/// example "Ada Lovelace"). A local account that has no full name falls back
/// to its user name.
fn user_name() -> String {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let ok = unsafe { GetUserNameExW(3, buf.as_mut_ptr(), &mut len) } != 0;
    if ok && len > 0 {
        let name = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        let name = name.trim_matches(char::from(0)).trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    std::env::var("USERNAME")
        .ok()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "User".to_string())
}

/// The first letter of the name, for the header when there is no picture.
fn user_initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string())
}

/// The pictures in a folder and its first subfolders, newest first.
fn newest_pictures(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                dirs.push(entry.path());
            }
        }
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let picture = path.extension().is_some_and(|e| {
                matches!(
                    e.to_ascii_lowercase().to_str(),
                    Some("png" | "jpg" | "jpeg" | "bmp")
                )
            });
            if !picture {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            found.push((modified, path));
        }
    }
    found.sort_by_key(|p| std::cmp::Reverse(p.0));
    found.into_iter().map(|(_, p)| p).collect()
}

/// The security ID of the account the bar runs as, as a string.
fn current_user_sid() -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        // `usize` words keep the buffer aligned for TOKEN_USER.
        let mut buf = vec![0usize; (len as usize).div_ceil(std::mem::size_of::<usize>())];
        let ok = len > 0
            && GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr() as *mut _),
                len,
                &mut len,
            )
            .is_ok();
        if !ok {
            let _ = CloseHandle(token);
            return None;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut raw = PWSTR::null();
        let sid = ConvertSidToStringSidW(user.User.Sid, &mut raw).is_ok();
        let out = if sid && !raw.0.is_null() {
            let text = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0 as *const _));
            text
        } else {
            None
        };
        let _ = CloseHandle(token);
        out
    }
}

/// The account picture Windows stores for the Start menu: the account's
/// security ID names a registry key with the picture files it made.
fn account_picture_from_registry() -> Option<PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };
    let sid = current_user_sid()?;
    let sub = format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users\\{sid}");
    let sub: Vec<u16> = sub.encode_utf16().chain(std::iter::once(0)).collect();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for value in [
            "Image192", "Image96", "Image448", "Image240", "Image64", "Image48", "Image40",
            "Image32",
        ] {
            let name: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
            let mut buf = [0u16; 512];
            let mut size = (buf.len() * 2) as u32;
            let r = unsafe {
                RegGetValueW(
                    root,
                    PCWSTR(sub.as_ptr()),
                    PCWSTR(name.as_ptr()),
                    RRF_RT_REG_SZ,
                    None,
                    Some(buf.as_mut_ptr() as *mut _),
                    Some(&mut size),
                )
            };
            if r.is_ok() && size > 2 {
                let len = ((size as usize) / 2).saturating_sub(1).min(buf.len());
                let path = String::from_utf16_lossy(&buf[..len]);
                let path = PathBuf::from(path.trim_matches(char::from(0)));
                if !path.as_os_str().is_empty() && path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// The account picture: the one Windows shows in the Start menu, then the
/// newest picture in the account's picture folder, then the account's own
/// picture or the Windows default.
fn user_picture() -> Option<PathBuf> {
    if let Some(path) = account_picture_from_registry() {
        return Some(path);
    }
    if let Some(roaming) = std::env::var_os("APPDATA") {
        let dir = Path::new(&roaming)
            .join("Microsoft")
            .join("Windows")
            .join("AccountPictures");
        if let Some(path) = newest_pictures(&dir).into_iter().next() {
            return Some(path);
        }
    }
    if let Some(program_data) = std::env::var_os("ProgramData") {
        let dir = Path::new(&program_data)
            .join("Microsoft")
            .join("User Account Pictures");
        let name = user_name();
        for file in [format!("{name}.png"), "user.png".to_string()] {
            let path = dir.join(file);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// A square account picture, small enough for the header.
fn avatar_image(path: &Path) -> Option<Image> {
    let rgba = image::open(path).ok()?.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let side = w.min(h);
    let square =
        image::imageops::crop_imm(&rgba, (w - side) / 2, (h - side) / 2, side, side).to_image();
    let small = image::imageops::resize(&square, 96, 96, image::imageops::FilterType::Triangle);
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(96, 96);
    buffer.make_mut_bytes().copy_from_slice(small.as_raw());
    Some(Image::from_rgba8(buffer))
}

/// Read the recent apps and documents when the setting is on.
fn read_recent(cfg: &BarCfg) -> Vec<App> {
    if !cfg.launcher.recent {
        return Vec::new();
    }
    let mut out: Vec<App> = Vec::new();
    let store = crate::config::config_dir().join("launcher_recent.txt");
    if let Ok(text) = std::fs::read_to_string(&store) {
        for line in text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()) {
            let path = PathBuf::from(line);
            if !out
                .iter()
                .any(|a| a.path.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
            {
                out.push(App::from_path(path));
            }
            if out.len() >= 5 {
                break;
            }
        }
    }
    // The newest shortcuts in Windows' Recent folder are the latest documents.
    if let Some(roaming) = std::env::var_os("APPDATA") {
        let dir = Path::new(&roaming)
            .join("Microsoft")
            .join("Windows")
            .join("Recent");
        let mut docs: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let is_link = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
                if !is_link {
                    continue;
                }
                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                docs.push((modified, path));
            }
        }
        docs.sort_by_key(|d| std::cmp::Reverse(d.0));
        for (_, path) in docs.into_iter().take(5) {
            if out.len() >= 10 {
                break;
            }
            let title = path
                .file_stem()
                .map(|s| {
                    s.to_string_lossy()
                        .trim_end_matches(" - Shortcut")
                        .to_string()
                })
                .unwrap_or_default();
            if title.is_empty() {
                continue;
            }
            if out
                .iter()
                .any(|a| a.path.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
            {
                continue;
            }
            out.push(App {
                title,
                path,
                hidden: false,
            });
        }
    }
    out
}

/// Remember an app that was started from the launcher, for the Recent list.
fn remember_launch(path: &Path) {
    let store = crate::config::config_dir().join("launcher_recent.txt");
    let text = std::fs::read_to_string(&store).unwrap_or_default();
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| {
            !l.is_empty()
                && !Path::new(l)
                    .as_os_str()
                    .eq_ignore_ascii_case(path.as_os_str())
        })
        .collect();
    lines.insert(0, path.to_string_lossy().into_owned());
    lines.truncate(8);
    let _ = std::fs::create_dir_all(crate::config::config_dir());
    let _ = std::fs::write(store, lines.join("\n") + "\n");
}

/// Size of the popup window in device pixels: the grid area the visible
/// sections cover. Must match the cell size in panel.slint.
fn popup_size(state: &State) -> (i32, i32) {
    let scale = dpi() as f32 / 96.0;
    let layout = state.cfg.launcher.section_layout();
    let mut cols = 0;
    let mut rows = 0;
    for (i, rect) in layout.rects.iter().enumerate() {
        if layout.visible[i] {
            cols = cols.max(rect.x + rect.w);
            rows = rows.max(rect.y + rect.h);
        }
    }
    // No section is on: a small empty panel, so the window still has a size.
    if cols == 0 || rows == 0 {
        cols = 10;
        rows = 1;
    }
    let cell = crate::config::LAUNCHER_CELL;
    let mon = crate::monitor_rect();
    let mut width = ((cols * cell) as f32 * scale) as i32;
    let mut height = ((rows * cell) as f32 * scale) as i32;
    width = width.min(mon.right - mon.left - 16);
    height = height.min(mon.bottom - mon.top - 96);
    (width, height)
}

thread_local! {
    /// The apps the launcher has read, so the settings window can list them
    /// without reading the Start menu a second time.
    static LIVE_APPS: RefCell<Option<Vec<App>>> = const { RefCell::new(None) };
}

/// The apps the launcher has read, for the settings window.
pub fn apps_for_settings() -> Option<Vec<App>> {
    LIVE_APPS.with(|apps| apps.borrow().clone())
}

/// Where the Start menu scan result waits until a launcher takes a copy.
static SCAN: Mutex<Option<(Vec<App>, Vec<apps::Folder>)>> = Mutex::new(None);
static SCAN_STARTED: AtomicBool = AtomicBool::new(false);

/// Read the Start menu on a worker thread, once. Reading it takes a moment
/// and calls into the shell, so the bar must not wait for it.
fn start_scan() {
    if SCAN_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("desktailor-apps".into())
        .spawn(|| {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                );
            }
            let list = apps::list();
            if let Ok(mut slot) = SCAN.lock() {
                *slot = Some((list.apps, list.folders));
            }
            crate::host::request_pump();
        });
    if spawned.is_err() {
        SCAN_STARTED.store(false, Ordering::SeqCst);
    }
}

/// A copy of the finished Start menu scan, if it has arrived.
fn scan_result() -> Option<(Vec<App>, Vec<apps::Folder>)> {
    SCAN.lock().ok().and_then(|slot| slot.as_ref().cloned())
}

/// Put the finished Start menu scan into the state, once. Returns true when
/// it just arrived.
fn install_scan(state: &Rc<RefCell<State>>) -> bool {
    if state.borrow().scan_ready {
        return false;
    }
    let Some((apps, folders)) = scan_result() else {
        start_scan();
        return false;
    };
    let mut all = apps.clone();
    for folder in &folders {
        all.extend(folder.items.iter().cloned());
    }
    all.sort_by_key(|a| a.title.to_lowercase());
    LIVE_APPS.with(|slot| *slot.borrow_mut() = Some(all));
    let mut st = state.borrow_mut();
    st.apps = apps;
    st.folders = folders;
    st.scan_ready = true;
    true
}

/// Install the Start menu scan if it is ready, then build the rows.
fn prepare(state: &Rc<RefCell<State>>) {
    install_scan(state);
    filter_apps(state);
}

/// The Settings app, whose icon the launcher shows for settings pages.
fn settings_exe() -> PathBuf {
    std::env::var_os("windir")
        .map(|w| {
            Path::new(&w)
                .join("ImmersiveControlPanel")
                .join("SystemSettings.exe")
        })
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe"))
}

/// Build the rows from the search text. With no search text the rows are the
/// letters A–Z, the apps, and the Start menu folders, which open to show
/// their items. A search shows one flat list of the apps that match.
fn filter_apps(state: &Rc<RefCell<State>>) {
    let mut st = state.borrow_mut();
    let raw = st.query.trim().to_string();
    let query = raw.to_lowercase();
    let mut rows: Vec<Row> = Vec::new();
    st.actions.clear();

    if query.is_empty() {
        let apps = st.apps.clone();
        let folders = st.folders.clone();
        st.shown = apps.clone();
        for letter in ALPHABET {
            let mut entries: Vec<(String, Row)> = Vec::new();
            for (i, app) in apps.iter().enumerate() {
                if initial(&app.title) == letter {
                    entries.push((app.title.to_lowercase(), Row::App(i)));
                }
            }
            for (fi, folder) in folders.iter().enumerate() {
                if initial(&folder.name) == letter {
                    entries.push((folder.name.to_lowercase(), Row::Folder(fi)));
                }
            }
            if entries.is_empty() {
                continue;
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            rows.push(Row::Letter(letter.to_string()));
            for (_, row) in entries {
                if let Row::Folder(fi) = row {
                    rows.push(Row::Folder(fi));
                    if st.expanded.contains(&folders[fi].name.to_lowercase()) {
                        rows.extend((0..folders[fi].items.len()).map(|ii| Row::Item(fi, ii)));
                    }
                } else {
                    rows.push(row);
                }
            }
        }
    } else if let Some(command) = parse_command(&raw) {
        // A launcher command (= sum, g words, > command) shows its own row,
        // not the apps or the Windows search results.
        st.shown.clear();
        let row = command_row(command);
        rows.push(Row::Letter(row.heading.to_string()));
        st.actions.push(row);
        rows.push(Row::Action(0));
    } else {
        let mut found: Vec<App> = st
            .apps
            .iter()
            .filter(|a| a.title.to_lowercase().contains(&query))
            .cloned()
            .collect();
        for folder in &st.folders {
            found.extend(
                folder
                    .items
                    .iter()
                    .filter(|a| a.title.to_lowercase().contains(&query))
                    .cloned(),
            );
        }
        found.sort_by_key(|a| a.title.to_lowercase());
        found.dedup_by_key(|a| a.title.to_lowercase());

        // The Windows search results: settings first, then files and folders.
        let hits = st.hits.clone();
        let to_app = |hit: &crate::search::Hit| App {
            title: hit.title.clone(),
            path: hit.target.clone(),
            hidden: false,
        };
        let settings: Vec<App> = hits
            .iter()
            .filter(|h| h.kind == crate::search::Kind::Setting)
            .map(&to_app)
            .collect();
        let files: Vec<App> = hits
            .iter()
            .filter(|h| h.kind == crate::search::Kind::File)
            .map(&to_app)
            .collect();

        // One flat list in sections: apps, settings, files and folders.
        st.shown = found.clone();
        st.shown.extend(settings.iter().cloned());
        st.shown.extend(files.iter().cloned());
        if !found.is_empty() {
            rows.push(Row::Letter("Apps".to_string()));
            rows.extend((0..found.len()).map(Row::App));
        }
        if !settings.is_empty() {
            let start = found.len();
            rows.push(Row::Letter("Settings".to_string()));
            rows.extend((0..settings.len()).map(|i| Row::App(start + i)));
        }
        if !files.is_empty() {
            let start = found.len() + settings.len();
            rows.push(Row::Letter("Files and folders".to_string()));
            rows.extend((0..files.len()).map(|i| Row::App(start + i)));
        }
    }

    // The alphabet index only sits beside the full A–Z list.
    let (letters, letter_rows) = if query.is_empty() {
        rows.iter()
            .enumerate()
            .filter_map(|(i, row)| match row {
                Row::Letter(text) => Some((text.clone(), i as i32)),
                _ => None,
            })
            .unzip()
    } else {
        (Vec::new(), Vec::new())
    };

    let px = icon_px(LIST_ICON_LOGICAL);
    let mut items: Vec<AppItem> = Vec::with_capacity(rows.len());
    for row in &rows {
        let item = match row {
            Row::Letter(text) => AppItem {
                title: text.as_str().into(),
                icon: Image::default(),
                header: true,
                folder: false,
                expanded: false,
                indented: false,
            },
            Row::Action(i) => {
                let title = st.actions[*i].title.clone();
                AppItem {
                    title: title.into(),
                    icon: Image::default(),
                    header: false,
                    folder: false,
                    expanded: false,
                    indented: false,
                }
            }
            Row::App(i) => {
                let (title, path) = {
                    let app = &st.shown[*i];
                    (app.title.clone(), app.path.clone())
                };
                AppItem {
                    title: title.into(),
                    icon: icon_for(&mut st, &path, px),
                    header: false,
                    folder: false,
                    expanded: false,
                    indented: false,
                }
            }
            Row::Folder(fi) => {
                let (name, path) = {
                    let folder = &st.folders[*fi];
                    (folder.name.clone(), folder.path.clone())
                };
                AppItem {
                    title: name.clone().into(),
                    icon: icon_for(&mut st, &path, px),
                    header: false,
                    folder: true,
                    expanded: st.expanded.contains(&name.to_lowercase()),
                    indented: false,
                }
            }
            Row::Item(fi, ii) => {
                let (title, path) = {
                    let app = &st.folders[*fi].items[*ii];
                    (app.title.clone(), app.path.clone())
                };
                AppItem {
                    title: title.into(),
                    icon: icon_for(&mut st, &path, px),
                    header: false,
                    folder: false,
                    expanded: false,
                    indented: true,
                }
            }
        };
        items.push(item);
    }
    let list_px = icon_px(LIST_ICON_LOGICAL);
    let row_icons: Vec<bool> = rows
        .iter()
        .map(|row| match icon_path(&st, row) {
            Some(path) => st.icons.contains_key(&(path, list_px)),
            None => true,
        })
        .collect();

    st.letters = letters;
    st.letter_rows = letter_rows;
    st.app_items = items;
    st.rows = rows;
    st.row_icons = row_icons;
    st.apps_model = Some(Rc::new(VecModel::from(st.app_items.clone())));
}

/// Move the icons the worker thread has finished into the cache and into the
/// rows that show them. Only the rows whose icon is new change, so the app
/// list keeps its scroll position.
fn fill_icons(state: &Rc<RefCell<State>>) {
    let mut st = state.borrow_mut();
    let seen = icons::shell_image_version();
    if st.icon_version == seen {
        return;
    }
    st.icon_version = seen;
    let look = st.look;
    let mut changed = false;
    let asked: Vec<(PathBuf, i32)> = st.requested_icons.iter().cloned().collect();
    for (path, px) in asked {
        let name = path.to_string_lossy();
        if let Some(done) = icons::shell_image_result(&name, px, look) {
            if let Some(img) = done {
                st.icons.insert((path.clone(), px), img);
                changed = true;
            }
            st.requested_icons.remove(&(path, px));
        }
    }
    let list_px = icon_px(LIST_ICON_LOGICAL);
    // A settings hit shows the Settings app's own icon. It sits in the cache
    // under the hit's own address.
    let exe = settings_exe();
    if let Some(exe_icon) = st.icons.get(&(exe, list_px)).cloned() {
        let targets: Vec<PathBuf> = st
            .hits
            .iter()
            .filter(|h| h.kind == crate::search::Kind::Setting)
            .map(|h| h.target.clone())
            .collect();
        for target in targets {
            if let std::collections::hash_map::Entry::Vacant(slot) =
                st.icons.entry((target, list_px))
            {
                slot.insert(exe_icon.clone());
                changed = true;
            }
        }
    }
    if !changed {
        return;
    }
    let model = st.apps_model.clone();
    for row in 0..st.rows.len() {
        if st.row_icons.get(row).copied().unwrap_or(true) {
            continue;
        }
        let path = match st.rows.get(row).and_then(|r| icon_path(&st, r)) {
            Some(path) => path,
            None => continue,
        };
        let mut icon = st.icons.get(&(path.clone(), list_px)).cloned();
        if icon.is_none() {
            if let Some(new_icon) = icons::shell_image_async(&path.to_string_lossy(), list_px, look)
            {
                st.icons.insert((path.clone(), list_px), new_icon.clone());
                icon = Some(new_icon);
            }
        }
        let Some(icon) = icon else {
            continue;
        };
        let Some(item) = st.app_items.get_mut(row) else {
            continue;
        };
        item.icon = icon;
        let item = item.clone();
        if let Some(model) = &model {
            model.set_row_data(row, item);
        }
        if let Some(flag) = st.row_icons.get_mut(row) {
            *flag = true;
        }
    }
    // The pinned tiles, recent items, shortcut tiles and open folder may have
    // new icons too. Those lists are small, so they are built again with the
    // cache as it is.
    let recent = st.recent.clone();
    let recent_items = make_items(&mut st, &recent, icon_px(LIST_ICON_LOGICAL));
    let pinned_items = make_pinned_items(&mut st, icon_px(PINNED_ICON_LOGICAL));
    let shortcuts = st.shortcuts.clone();
    let shortcut_items = make_shortcut_items(&mut st, &shortcuts, icon_px(SHORTCUT_ICON_LOGICAL));
    st.recent_items = recent_items;
    st.pinned_items = pinned_items;
    st.shortcut_items = shortcut_items;
    let pinned = st.pinned_items.clone();
    let recent = st.recent_items.clone();
    let shortcuts = st.shortcut_items.clone();
    let open = st.open;
    drop(st);
    if open {
        crate::popup::set_pinned(pinned, recent);
        crate::popup::set_shortcuts(shortcuts);
        push_folder(state);
        crate::popup::refresh();
    }
}

/// The app on a list row: an app at the top, or an item of a folder.
fn app_at(state: &Rc<RefCell<State>>, row: i32) -> Option<App> {
    let st = state.borrow();
    match st.rows.get(row as usize)? {
        Row::App(i) => st.shown.get(*i).cloned(),
        Row::Item(f, i) => st
            .folders
            .get(*f)
            .and_then(|folder| folder.items.get(*i))
            .cloned(),
        _ => None,
    }
}

/// Put the alphabet index into the popup: the letters present in the list,
/// and the row of each.
fn push_letters(state: &Rc<RefCell<State>>) {
    let (letters, rows) = {
        let st = state.borrow();
        (st.letters.clone(), st.letter_rows.clone())
    };
    crate::popup::with_ui(|popup| {
        let labels: Vec<slint::SharedString> = letters.iter().map(|l| l.as_str().into()).collect();
        popup.set_letters(ModelRc::new(VecModel::from(labels)));
        popup.set_letter_rows(ModelRc::new(VecModel::from(rows)));
    });
}

/// Build the list again and put it in the popup. The window keeps its size;
/// the list shrinks and scrolls inside it.
fn update_list(state: &Rc<RefCell<State>>) {
    filter_apps(state);
    push_letters(state);
    let (model, pinned, recent) = {
        let st = state.borrow();
        (
            st.apps_model.clone(),
            st.pinned_items.clone(),
            st.recent_items.clone(),
        )
    };
    if let Some(model) = model {
        crate::popup::set_items(pinned, recent, ModelRc::from(model));
        push_folder(state);
        crate::popup::refresh();
    }
}

/// Put the open folder into the popup, or clear it.
fn push_folder(state: &Rc<RefCell<State>>) {
    let (title, apps) = {
        let mut st = state.borrow_mut();
        match st.folder.clone() {
            Some((name, apps)) => {
                let items = make_items(&mut st, &apps, icon_px(LIST_ICON_LOGICAL));
                (Some(name), items)
            }
            None => (None, Vec::new()),
        }
    };
    match title {
        Some(name) => crate::popup::set_folder(name, apps),
        None => crate::popup::set_folder(String::new(), Vec::new()),
    }
}

fn open_list(state: &Rc<RefCell<State>>, ui: &PanelWindow) {
    // Cheap, and it covers a popup UI that appeared after `start()` ran.
    wire_popup(state, ui);
    // Every open starts from the full list, not the last search, and with no
    // half-typed category name.
    {
        let mut st = state.borrow_mut();
        // Every open starts fresh: no search text, and no folder left open.
        let reset = !st.query.is_empty() || !st.expanded.is_empty();
        st.query.clear();
        st.expanded.clear();
        st.hits.clear();
        st.folder = None;
        st.search_seq = st.search_seq.wrapping_add(1);
        drop(st);
        crate::popup::set_folder(String::new(), Vec::new());
        if reset {
            crate::popup::with_ui(|popup| popup.set_query("".into()));
        }
    }
    prepare(state);

    {
        let mut st = state.borrow_mut();
        // A pin that could not be found earlier gets its place back here.
        read_pinned(&mut st);
        let cfg = st.cfg.clone();
        st.recent = read_recent(&cfg);
        let recent = st.recent.clone();
        st.recent_items = make_items(&mut st, &recent, icon_px(LIST_ICON_LOGICAL));
        st.pinned_items = make_pinned_items(&mut st, icon_px(PINNED_ICON_LOGICAL));
    }

    state.borrow_mut().open = true;
    ui.global::<LauncherState>().set_open(true);
    show_list(state);
}

/// Put the list model in the popup and place the window, so its height fits
/// the rows it now shows.
fn show_list(state: &Rc<RefCell<State>>) {
    let (
        width,
        height,
        model,
        anchor,
        pinned_items,
        recent_items,
        shortcut_items,
        layout,
        outline,
        background,
        user_name,
        user_initial,
        user_avatar,
    ) = {
        let st = state.borrow();
        let (w, h) = popup_size(&st);
        (
            w,
            h,
            st.apps_model.clone(),
            st.slot_offset,
            st.pinned_items.clone(),
            st.recent_items.clone(),
            st.shortcut_items.clone(),
            st.cfg.launcher.section_layout(),
            st.cfg.launcher.outline,
            st.cfg.panel.background.clone(),
            st.user_name.clone(),
            st.user_initial.clone(),
            st.user_avatar.clone(),
        )
    };
    let Some(model) = model else {
        return;
    };
    crate::popup::set_layout(layout);
    crate::popup::set_outline(outline, &background);
    crate::popup::set_user(user_name, user_initial, user_avatar);
    crate::popup::set_shortcuts(shortcut_items);
    crate::popup::set_items(pinned_items, recent_items, ModelRc::from(model));
    crate::popup::reset_app_scroll();
    push_letters(state);
    push_folder(state);
    crate::popup::show(anchor, width, height);
}

fn close_list(state: &Rc<RefCell<State>>, ui: &PanelWindow) {
    state.borrow_mut().open = false;
    ui.global::<LauncherState>().set_open(false);
    crate::popup::hide();
}

/// Hook the popup's click callbacks up to this module. The popup is a separate
/// window with its own callbacks, so they are set here and nowhere else.
fn wire_popup(state: &Rc<RefCell<State>>, ui: &PanelWindow) {
    let panel = ui.as_weak();

    let local = state.clone();
    let weak = panel.clone();
    crate::popup::with_ui(|popup| {
        popup.on_launch_pinned(move |index| {
            let path = match local.borrow().pinned.get(index.max(0) as usize) {
                Some(PinEntry::App(app)) => Some(app.path.clone()),
                _ => None,
            };
            if let Some(path) = path {
                remember_launch(&path);
                apps::launch(&path);
            }
            finish(&weak);
        });
    });

    let local = state.clone();
    let weak = panel.clone();
    crate::popup::with_ui(|popup| {
        popup.on_launch_app(move |row| {
            launch_row(&local, &weak, row);
        });
    });

    // Enter in the search box uses the top row of the list: a program, a
    // launcher command (web search, Run, calculator) or a folder.
    let local = state.clone();
    let weak = panel.clone();
    crate::popup::with_ui(|popup| {
        popup.on_enter_pressed(move || {
            let row = {
                let st = local.borrow();
                st.rows.iter().position(launchable_row).map(|i| i as i32)
            };
            if let Some(row) = row {
                launch_row(&local, &weak, row);
            }
        });
    });

    // Right click on a pinned app or on a row of the app list: the same menu
    // the task buttons show, so jump lists and pins work here too.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_context_pinned(move |index| {
            let app = match local.borrow().pinned.get(index.max(0) as usize) {
                Some(PinEntry::App(app)) => Some(app.clone()),
                _ => None,
            };
            if let Some(app) = app {
                show_context(&local, &app);
            }
        });
    });

    // A folder tile opens the folder in the pinned column.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_open_folder(move |index| {
            let folder = match local.borrow().pinned.get(index.max(0) as usize) {
                Some(PinEntry::Folder { name, apps }) => Some((name.clone(), apps.clone())),
                _ => None,
            };
            if let Some(folder) = folder {
                local.borrow_mut().folder = Some(folder);
                push_folder(&local);
                crate::popup::refresh();
            }
        });
    });
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_close_folder(move || {
            local.borrow_mut().folder = None;
            push_folder(&local);
            crate::popup::refresh();
        });
    });
    let local = state.clone();
    let weak = panel.clone();
    crate::popup::with_ui(|popup| {
        popup.on_launch_folder_app(move |row| {
            let app = local
                .borrow()
                .folder
                .as_ref()
                .and_then(|(_, apps)| apps.get(row.max(0) as usize).cloned());
            if let Some(app) = app {
                remember_launch(&app.path);
                apps::launch(&app.path);
            }
            finish(&weak);
        });
    });
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_context_folder_app(move |row| {
            let app = local
                .borrow()
                .folder
                .as_ref()
                .and_then(|(_, apps)| apps.get(row.max(0) as usize).cloned());
            if let Some(app) = app {
                show_context(&local, &app);
            }
        });
    });

    // Drag a pinned tile to a new place.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_move_pinned(move |from, to| {
            move_pinned(&local, from, to);
        });
    });

    // A recent app or document.
    let local = state.clone();
    let weak = panel.clone();
    crate::popup::with_ui(|popup| {
        popup.on_launch_recent(move |row| {
            let app = local.borrow().recent.get(row.max(0) as usize).cloned();
            if let Some(app) = app {
                remember_launch(&app.path);
                apps::launch(&app.path);
            }
            finish(&weak);
        });
    });
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_context_recent(move |row| {
            let app = local.borrow().recent.get(row.max(0) as usize).cloned();
            if let Some(app) = app {
                show_context(&local, &app);
            }
        });
    });
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_context_app(move |row| {
            if let Some(app) = app_at(&local, row) {
                show_context(&local, &app);
            }
        });
    });

    // Search: keep the apps whose name matches, and ask the Windows search
    // for settings, files and folders. The window does not resize.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_search_changed(move |text| {
            let command = parse_command(text.as_str()).is_some();
            let seq = {
                let mut st = local.borrow_mut();
                st.query = text.to_string();
                if !command {
                    st.hits.clear();
                }
                st.search_seq = st.search_seq.wrapping_add(1);
                st.search_seq
            };
            // A launcher command shows its own row, so the Windows search is
            // not asked. The newer sequence number drops an answer already on
            // its way.
            if !command {
                crate::search::submit(seq, text.to_string());
            }
            update_list(&local);
            crate::popup::reset_app_scroll();
            crate::host::request_pump();
        });
    });

    // A folder row opens or closes its items.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_toggle_folder(move |row| {
            let folder = {
                let st = local.borrow();
                match st.rows.get(row as usize) {
                    Some(Row::Folder(fi)) => st.folders.get(*fi).map(|f| f.name.clone()),
                    _ => None,
                }
            };
            let Some(name) = folder else {
                return;
            };
            let key = name.to_lowercase();
            let mut st = local.borrow_mut();
            if !st.expanded.remove(&key) {
                st.expanded.insert(key);
            }
            drop(st);
            update_list(&local);
            crate::host::request_pump();
        });
    });

    // A shortcut tile: a folder or Windows place, or the Run dialog.
    let local = state.clone();
    let weak = panel.clone();
    crate::popup::with_ui(|popup| {
        popup.on_launch_shortcut(move |index| {
            let shortcut = local.borrow().shortcuts.get(index.max(0) as usize).cloned();
            if let Some(shortcut) = shortcut {
                match shortcut.action {
                    ShortcutAction::Open(path) => apps::launch(&path),
                    ShortcutAction::Run => crate::keys::show_run_dialog(),
                }
            }
            finish(&weak);
        });
    });

    // A shortcut icon hover: its name in a tooltip.
    crate::popup::with_ui(|popup| {
        popup.on_hover_shortcut(|title, x, y, w, h| {
            crate::popup::show_launcher_tip(&title, x, y, w, h);
        });
        popup.on_unhover_shortcut(crate::popup::hide_launcher_tip);
    });

    // The user header opens the user's own folder.
    let weak = panel.clone();
    crate::popup::with_ui(|popup| {
        popup.on_open_user(move || {
            apps::launch(Path::new("shell:::{5E6C858F-0E22-4760-9AFE-EA3317B67173}"));
            finish(&weak);
        });
    });

    // Power at the bottom: a menu with the actions and lock. The list stays
    // open under it, as the Start menu does; the list's own close rule waits
    // while a menu is up, and the menu's close rule then checks the pointer.
    crate::popup::with_ui(|popup| {
        popup.on_power_menu(crate::menu::show_power);
    });
}

/// Show the right-click menu for one launcher app.
fn show_context(state: &Rc<RefCell<State>>, app: &App) {
    let cfg = state.borrow().cfg.clone();
    crate::menu::show(
        crate::menu::Target::app(app.title.clone(), app.path.clone()),
        &cfg,
    );
}

/// True for a row that Enter in the search box can use.
fn launchable_row(row: &Row) -> bool {
    matches!(
        row,
        Row::Action(_) | Row::App(_) | Row::Item(_, _) | Row::Folder(_)
    )
}

/// Run one row of the list: a launcher command, an app, a folder or a folder
/// item. A hint row stays open.
fn launch_row(state: &Rc<RefCell<State>>, panel: &slint::Weak<PanelWindow>, row: i32) {
    let (action, folder) = {
        let st = state.borrow();
        match st.rows.get(row.max(0) as usize) {
            Some(Row::Action(i)) => (st.actions.get(*i).map(|a| a.action.clone()), None),
            Some(Row::Folder(fi)) => (None, st.folders.get(*fi).map(|f| f.path.clone())),
            _ => (None, None),
        }
    };
    if let Some(action) = action {
        match action {
            Action::Copy(text) => crate::modules::clipboard::copy_text(&text),
            Action::Web { url } => apps::open_url(&url),
            Action::Run(command) => apps::run_command(&command),
            Action::Hint => return,
        }
        finish(panel);
        return;
    }
    if let Some(path) = folder {
        apps::launch(&path);
        finish(panel);
        return;
    }
    if let Some(app) = app_at(state, row) {
        remember_launch(&app.path);
        apps::launch(&app.path);
    }
    finish(panel);
}

/// Close the list after launching an app.
fn finish(panel: &slint::Weak<PanelWindow>) {
    crate::popup::hide();
    if let Some(ui) = panel.upgrade() {
        ui.global::<LauncherState>().set_open(false);
    }
}

/// Read the pinned apps from their config entries. `apps::resolve` needs the
/// Start menu index, which may not be ready yet when the config is applied at
/// startup. So the list is built again whenever it is needed: a pin is never
/// lost just because it could not be found that early.
fn parse_app_entry(entry: &str) -> Option<App> {
    let entry = entry.trim();
    // "Name|command" gives the button a friendly name.
    let (title, command) = match entry.split_once('|') {
        Some((t, c)) => (Some(t.trim()), c.trim()),
        None => (None, entry),
    };
    match apps::resolve(command) {
        Some(path) => {
            let mut app = App::from_path(path);
            if let Some(t) = title {
                if !t.is_empty() {
                    app.title = t.to_string();
                }
            }
            Some(app)
        }
        None => {
            crate::warn!("launcher: cannot find pinned app \"{command}\"");
            None
        }
    }
}

fn parse_pin_entry(entry: &str) -> Option<PinEntry> {
    let entry = entry.trim();
    if entry == "-" || entry == "---" {
        return Some(PinEntry::Separator);
    }
    if let Some(rest) = entry.strip_prefix('@') {
        let (name, items) = rest.split_once('|')?;
        let name = name.trim();
        let apps: Vec<App> = items.split(';').filter_map(parse_app_entry).collect();
        if name.is_empty() || apps.is_empty() {
            return None;
        }
        return Some(PinEntry::Folder {
            name: name.to_string(),
            apps,
        });
    }
    parse_app_entry(entry).map(PinEntry::App)
}

fn read_pinned(st: &mut State) {
    st.pinned.clear();
    for entry in st.cfg.launcher.pinned.clone() {
        if let Some(pin) = parse_pin_entry(&entry) {
            st.pinned.push(pin);
        }
    }
}

/// Move one pinned entry to a new place and save the list. The model has one
/// item for each config entry, so the indices are the same.
fn move_pinned(state: &Rc<RefCell<State>>, from: i32, to: i32) {
    let all = crate::config::file_config();
    let mut list = all.launcher.pinned.clone();
    let from = from.max(0) as usize;
    let to = to.max(0) as usize;
    if from >= list.len() || to >= list.len() || from == to {
        return;
    }
    let entry = list.remove(from);
    list.insert(to, entry);
    let path = crate::config::config_path();
    if let Err(e) = crate::config::set_launcher_list(&path, "pinned", &list) {
        crate::warn!("launcher: could not save the pinned order: {e}");
        return;
    }
    {
        let mut st = state.borrow_mut();
        st.cfg.launcher.pinned = list;
        read_pinned(&mut st);
        st.pinned_items = make_pinned_items(&mut st, icon_px(PINNED_ICON_LOGICAL));
    }
    update_list(state);
    crate::request_reload();
}

/// Length of the launcher button in logical pixels for a word beside the
/// icon: the icon area, the gap, and a wide guess for the word itself.
fn label_need(label: &str) -> i32 {
    (38 + label.chars().count() as i32 * 8 + 8).min(400)
}

fn toggle(state: &Rc<RefCell<State>>, ui: &PanelWindow) {
    // The popup can close itself (pointer leave), so ask it, not our flag.
    if crate::popup::is_open() {
        close_list(state, ui);
    } else {
        open_list(state, ui);
    }
}

impl Module for LauncherModule {
    fn kind(&self) -> &'static str {
        "launcher"
    }

    fn preferred_size(&self, dpi: i32) -> Option<Size> {
        // A button with a word grows to fit the word, whatever the layout says.
        let cfg = self.state.borrow().cfg.clone();
        let label = cfg.launcher.label.trim();
        if label.is_empty() {
            return None;
        }
        Some(Size::Fixed(label_need(label) * dpi / 96))
    }

    fn configure(&mut self, cfg: &BarCfg) {
        let new_look = crate::current_config()
            .icons
            .look_for_launcher(&cfg.panel.text_color, &cfg.panel.background);
        let mut st = self.state.borrow_mut();
        // A new icon style drops the old pictures, so every place asks the
        // worker for the icon in the new look.
        let look_changed = st.look != new_look;
        if look_changed {
            st.look = new_look;
            st.icons.clear();
            st.requested_icons.clear();
            st.row_icons.clear();
        }
        // Only the parts that changed are built again. A pin change must not
        // re-read the Recent folder or rebuild the whole app list: that made a
        // pin on the bar stutter while the list was open.
        let first = !st.configured;
        let pins_changed = first || look_changed || st.cfg.launcher.pinned != cfg.launcher.pinned;
        let recent_changed = first || look_changed || st.cfg.launcher.recent != cfg.launcher.recent;
        let shortcuts_changed =
            first || look_changed || st.cfg.launcher.shortcuts != cfg.launcher.shortcuts;
        let old = &st.cfg.launcher;
        let panel_changed = !first
            && (old.show_user != cfg.launcher.show_user
                || old.show_search != cfg.launcher.show_search
                || old.show_pinned != cfg.launcher.show_pinned
                || old.recent != cfg.launcher.recent
                || old.show_shortcuts != cfg.launcher.show_shortcuts
                || old.show_apps != cfg.launcher.show_apps
                || old.show_power != cfg.launcher.show_power
                || old.max_rows != cfg.launcher.max_rows
                || old.outline != cfg.launcher.outline
                || old.sections != cfg.launcher.sections);
        st.cfg = cfg.clone();
        st.max_rows = cfg.launcher.max_rows;
        st.configured = true;
        if first {
            let name = user_name();
            st.user_name = name.clone();
            st.user_initial = user_initial(&name);
            st.user_avatar = user_picture().and_then(|path| avatar_image(&path));
        }
        if pins_changed {
            read_pinned(&mut st);
            st.pinned_items = make_pinned_items(&mut st, icon_px(PINNED_ICON_LOGICAL));
        }
        if recent_changed {
            st.recent = read_recent(cfg);
            let recent = st.recent.clone();
            st.recent_items = make_items(&mut st, &recent, icon_px(LIST_ICON_LOGICAL));
        }
        if shortcuts_changed {
            st.shortcuts = read_shortcuts(cfg);
            let shortcuts = st.shortcuts.clone();
            st.shortcut_items =
                make_shortcut_items(&mut st, &shortcuts, icon_px(SHORTCUT_ICON_LOGICAL));
        }
        let ready = st.apps_model.is_some();
        let pinned = st.pinned_items.clone();
        let recent = st.recent_items.clone();
        let shortcut_items = st.shortcut_items.clone();
        let user_name = st.user_name.clone();
        let user_initial = st.user_initial.clone();
        let user_avatar = st.user_avatar.clone();
        let open = st.open;
        drop(st);
        // The tiles change; the all-apps rows keep their place.
        if ready && (pins_changed || recent_changed || shortcuts_changed) {
            crate::popup::set_pinned(pinned, recent);
            crate::popup::set_shortcuts(shortcut_items);
            crate::popup::set_user(user_name, user_initial, user_avatar);
            if open {
                crate::popup::refresh();
            }
        }
        if ready && look_changed {
            update_list(&self.state);
        }
        if ready && open && panel_changed {
            show_list(&self.state);
        }
    }

    fn start(&mut self, ui: &PanelWindow) {
        let state = self.state.clone();
        let weak = ui.as_weak();
        ui.global::<LauncherState>().on_toggle(move || {
            if let Some(ui) = weak.upgrade() {
                toggle(&state, &ui);
            }
        });

        // Right click on the button: the Windows Start menu, since the panel
        // has none of its own.
        ui.global::<LauncherState>()
            .on_start_menu(crate::keys::show_start_menu);

        wire_popup(&self.state, ui);
        crate::menu::wire();

        // Start the Windows search thread now, so its settings list is ready
        // before the first search.
        crate::search::start();

        // Read the Start menu and load the icons on worker threads, so the
        // bars start at once and the list is ready when it opens.
        start_scan();
        crate::host::request_pump();
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        let mut st = self.state.borrow_mut();
        st.slot_offset = offset;
        st.slot_length = length;
    }

    fn pointer(&mut self, x: i32, y: i32) {
        let (offset, length) = {
            let st = self.state.borrow();
            (st.slot_offset, st.slot_length)
        };
        super::tip_in_slot(offset, length, x, y, || {
            "Open the launcher\nRight click: Start menu".to_string()
        });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // An answer from the Windows search: show it if the text has not
        // changed since the search was sent.
        if let Some((seq, hits)) = crate::search::take() {
            let apply = {
                let mut st = self.state.borrow_mut();
                if seq != st.search_seq {
                    false
                } else {
                    // Settings pages all show the Settings app's own icon.
                    let px = icon_px(LIST_ICON_LOGICAL);
                    let exe = settings_exe();
                    let look = st.look;
                    let exe_icon = icons::shell_image_async(&exe.to_string_lossy(), px, look);
                    for hit in &hits {
                        if hit.kind == crate::search::Kind::Setting {
                            match &exe_icon {
                                Some(icon) => {
                                    st.icons.insert((hit.target.clone(), px), icon.clone());
                                }
                                None => {
                                    st.requested_icons.insert((exe.clone(), px));
                                }
                            }
                        }
                    }
                    st.hits = hits;
                    true
                }
            };
            if apply {
                update_list(&self.state);
                crate::host::request_pump();
            }
        }
        // The popup closes itself when the pointer leaves; keep our flag and
        // the button highlight in step with it.
        let open = crate::popup::is_open();
        if self.state.borrow().open != open {
            self.state.borrow_mut().open = open;
            ui.global::<LauncherState>().set_open(open);
        }
        // The Start menu scan and the icons load on worker threads. Put what
        // has arrived into the list while the bar is idle.
        if self.state.borrow().icon_version != icons::shell_image_version() {
            fill_icons(&self.state);
        }
        if install_scan(&self.state) {
            if self.state.borrow().apps_model.is_some() {
                update_list(&self.state);
            } else {
                filter_apps(&self.state);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_icons_load_on_a_worker_thread() {
        // Notepad is on every Windows install; the icon is looked up on the
        // worker thread, so the first call returns before the picture is ready.
        let name = r"C:\Windows\System32\notepad.exe";
        if !Path::new(name).exists() {
            return;
        }
        let _ = icons::shell_image_async(name, 20, crate::config::IconLook::Color);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while icons::shell_image_result(name, 20, crate::config::IconLook::Color).is_none()
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(icons::shell_image_result(name, 20, crate::config::IconLook::Color).is_some());
    }

    #[test]
    fn names_go_under_their_letter() {
        assert_eq!(initial("Steam"), 'S');
        assert_eq!(initial("steam"), 'S');
        assert_eq!(initial("7-Zip"), '#');
        assert_eq!(initial(""), '#');
        // The list ends with the names that have no letter.
        assert_eq!(ALPHABET.len(), 27);
        assert_eq!(ALPHABET.last(), Some(&'#'));
    }

    #[test]
    fn automatic_sections_fit_the_grid_without_overlap() {
        use crate::config::{
            LauncherCfg, LAUNCHER_GRID_COLS, LAUNCHER_GRID_ROWS, LAUNCHER_SECTION_COUNT,
        };
        for max_rows in [3, 14, 40] {
            for mask in 0..(1u32 << LAUNCHER_SECTION_COUNT) {
                let on = |i: usize| mask & (1 << i) != 0;
                let cfg = LauncherCfg {
                    max_rows,
                    show_search: on(0),
                    show_user: on(1),
                    show_pinned: on(2),
                    recent: on(3),
                    show_shortcuts: on(4),
                    show_apps: on(5),
                    show_power: on(6),
                    ..LauncherCfg::default()
                };
                let layout = cfg.section_layout();
                for i in 0..LAUNCHER_SECTION_COUNT {
                    if !layout.visible[i] {
                        continue;
                    }
                    let r = layout.rects[i];
                    assert!(r.x >= 0 && r.y >= 0, "rows {max_rows} mask {mask}: {i}");
                    assert!(r.w >= 1 && r.h >= 1, "rows {max_rows} mask {mask}: {i}");
                    assert!(
                        r.right() <= LAUNCHER_GRID_COLS,
                        "rows {max_rows} mask {mask}: section {i} too wide"
                    );
                    assert!(
                        r.bottom() <= LAUNCHER_GRID_ROWS,
                        "rows {max_rows} mask {mask}: section {i} too tall"
                    );
                    for j in i + 1..LAUNCHER_SECTION_COUNT {
                        if layout.visible[j] {
                            assert!(
                                !r.overlaps(layout.rects[j]),
                                "rows {max_rows} mask {mask}: {i} meets {j}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_custom_section_layout_is_cleaned_and_kept() {
        use crate::config::{parse_launcher_sections, LauncherCfg};
        let cfg = LauncherCfg {
            pinned: Vec::new(),
            recent: true,
            sections: vec![
                "search 0 0 20 1".to_string(),
                "pinned 0 3 9 8".to_string(),
                "recent 0 11 9 4".to_string(),
                "shortcuts 9 11 11 5".to_string(),
                "apps 9 1 10 10".to_string(),
                "power 0 17 20 1".to_string(),
                "unknown 1 1 1 1".to_string(),
            ],
            ..LauncherCfg::default()
        };
        let layout = cfg.section_layout();
        assert!(layout.custom);
        assert_eq!(layout.rects[3].y, 11);
        assert_eq!(layout.rects[5].w, 10);
        // A section left out keeps its automatic place.
        assert!(layout.rects[1].w > 0);
        let parsed = parse_launcher_sections(&["pinned 99 99 99 99".to_string()]).unwrap();
        let pinned = parsed[2].unwrap();
        assert!(pinned.x + pinned.w <= crate::config::LAUNCHER_GRID_COLS);
        assert!(pinned.y + pinned.h <= crate::config::LAUNCHER_GRID_ROWS);
    }

    #[test]
    fn an_old_custom_layout_falls_back_to_the_automatic_one() {
        use crate::config::LauncherCfg;
        // A layout saved before the user and shortcuts sections existed.
        let cfg = LauncherCfg {
            pinned: Vec::new(),
            recent: true,
            sections: vec![
                "search 0 0 20 1".to_string(),
                "pinned 0 1 9 11".to_string(),
                "recent 0 12 9 4".to_string(),
                "apps 9 1 11 15".to_string(),
                "power 0 16 20 1".to_string(),
            ],
            ..LauncherCfg::default()
        };
        let layout = cfg.section_layout();
        assert!(!layout.custom);
        // The user header and the pinned section no longer share rows.
        assert!(!layout.rects[1].overlaps(layout.rects[2]));
    }

    #[test]
    fn shortcut_icons_fit_a_row_a_column_and_a_block() {
        use crate::popup::shortcut_grid;
        // A wide row: one line of icons, sized to the row height.
        let (cols, rows, tile) = shortcut_grid(352, 32, 8);
        assert_eq!((cols, rows), (8, 1));
        assert_eq!(tile, 24);
        // A tall column along a two-cell edge: one column, large icons.
        let (cols, rows, tile) = shortcut_grid(64, 576, 8);
        assert_eq!((cols, rows), (1, 8));
        assert_eq!(tile, 40);
        // A narrow one-cell column still fits every icon, smaller.
        let (cols, rows, tile) = shortcut_grid(32, 160, 8);
        assert_eq!((cols, rows), (1, 8));
        assert!(tile > 0 && rows * tile + (rows - 1) * 4 <= 160 - 8);
        // A large block: a balanced grid of big icons.
        let (cols, rows, tile) = shortcut_grid(352, 160, 8);
        assert_eq!((cols, rows), (4, 2));
        assert_eq!(tile, 40);
        // No shortcuts needs no room.
        assert_eq!(shortcut_grid(352, 32, 0), (1, 1, 24));
    }

    #[test]
    fn the_user_name_is_never_empty() {
        let name = user_name();
        assert!(!name.trim().is_empty());
        assert_eq!(user_initial(&name).chars().count(), 1);
    }

    #[test]
    fn a_custom_layout_leaves_off_sections_out() {
        use crate::config::{launcher_layout_entries, LauncherCfg};
        let cfg = LauncherCfg {
            show_user: false,
            sections: vec![
                "search 0 0 20 1".to_string(),
                "user 0 1 9 2".to_string(),
                "pinned 0 3 9 9".to_string(),
            ],
            ..LauncherCfg::default()
        };
        let layout = cfg.section_layout();
        assert!(layout.custom);
        assert!(!layout.visible[1]);
        assert_eq!(layout.rects[1].w, 0);
        let entries = launcher_layout_entries(&layout.rects);
        assert!(!entries.iter().any(|e| e.starts_with("user ")));
        for other in ["search", "pinned", "apps", "shortcuts", "power"] {
            assert!(entries.iter().any(|e| e.starts_with(&format!("{other} "))));
        }
    }

    #[test]
    fn shortcuts_use_the_default_set_and_skip_unknown_names() {
        use crate::config::{LauncherCfg, LAUNCHER_SHORTCUTS, LAUNCHER_SHORTCUTS_DEFAULT};
        let cfg = LauncherCfg::default();
        let defs = cfg.shortcut_defs();
        assert_eq!(defs.len(), LAUNCHER_SHORTCUTS_DEFAULT.len());
        for word in LAUNCHER_SHORTCUTS_DEFAULT {
            assert!(LAUNCHER_SHORTCUTS.iter().any(|d| d.word == word));
        }
        let cfg = LauncherCfg {
            shortcuts: vec![
                "Run".to_string(),
                "nope".to_string(),
                "run".to_string(),
                "pictures".to_string(),
            ],
            ..LauncherCfg::default()
        };
        let words: Vec<&str> = cfg.shortcut_defs().iter().map(|d| d.word).collect();
        assert_eq!(words, vec!["run", "pictures"]);
    }

    #[test]
    fn launcher_commands_are_read_and_other_text_is_a_search() {
        assert_eq!(parse_command("= 2+2"), Some(Command::Calc("2+2".into())));
        assert_eq!(parse_command("=2*3"), Some(Command::Calc("2*3".into())));
        assert_eq!(
            parse_command("> notepad"),
            Some(Command::Run("notepad".into()))
        );
        assert_eq!(
            parse_command("g weather today"),
            Some(Command::Web {
                name: "Google",
                base: "https://www.google.com/search?q=",
                terms: "weather today".into(),
            })
        );
        assert_eq!(
            parse_command("DDG rust"),
            Some(Command::Web {
                name: "DuckDuckGo",
                base: "https://duckduckgo.com/?q=",
                terms: "rust".into(),
            })
        );
        assert_eq!(parse_command("notepad"), None);
        assert_eq!(parse_command("g"), None);
        assert_eq!(parse_command("google docs"), None);
    }

    #[test]
    fn command_rows_show_a_result_a_web_search_or_a_run_line() {
        let row = command_row(Command::Calc("2+2".into()));
        assert_eq!(row.heading, "Calculator");
        assert_eq!(row.title, "= 4");
        assert!(matches!(row.action, Action::Copy(ref value) if value == "4"));
        let row = command_row(Command::Calc("2+".into()));
        assert!(matches!(row.action, Action::Hint));
        let row = command_row(Command::Web {
            name: "Google",
            base: "https://www.google.com/search?q=",
            terms: "rust lang".into(),
        });
        assert_eq!(row.title, "Search Google for \"rust lang\"");
        assert!(
            matches!(row.action, Action::Web { ref url } if url == "https://www.google.com/search?q=rust+lang")
        );
        let row = command_row(Command::Run(
            "> notepad".trim_start_matches('>').trim().into(),
        ));
        assert_eq!(row.title, "Run: notepad");
        assert!(matches!(row.action, Action::Run(ref cmd) if cmd == "notepad"));
    }

    #[test]
    fn web_text_fits_in_an_address() {
        assert_eq!(percent_encode("a b"), "a+b");
        assert_eq!(percent_encode("c++ & co"), "c%2B%2B+%26+co");
        assert_eq!(percent_encode("simple-1_2.3~x"), "simple-1_2.3~x");
    }
}
