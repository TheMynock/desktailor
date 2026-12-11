//! Finding and starting applications.
//!
//! The app list comes from two places: the Start menu shortcuts (`*.lnk` in
//! the user and all-users Start menu folders) and the shell's `AppsFolder`,
//! which holds the Store (UWP) apps. Every entry can be started by handing its
//! path to the shell, so the shell resolves the target for us.
//!
//! Both places also list readme files, help files and uninstallers. Those are
//! filtered out; see `is_app` and `usable_app_id`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use windows::core::{w, Interface, HSTRING};
use windows::Win32::System::Com::{
    CoCreateInstance, IBindCtx, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::UI::Shell::{
    IShellItem, IShellItem2, IShellLinkW, SHCreateItemFromParsingName, ShellExecuteW, ShellLink,
    SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::jumplist;

/// One thing the launcher can start.
#[derive(Clone, Debug)]
pub struct App {
    /// Shown in the list: the shortcut's file name without `.lnk`.
    pub title: String,
    /// Path handed to the shell (a `.lnk`, `.exe`, ...).
    pub path: PathBuf,
    /// Windows puts more than apps in the Start menu: readme files,
    /// uninstallers, shortcuts to documents. They do not show in the list, but
    /// they are kept in the "Hidden" category, so nothing is lost.
    pub hidden: bool,
}

/// The category that is kept out of the list. Move an app here to stop seeing
/// it. Items Windows hides by default start here.
pub const HIDDEN: &str = "Hidden";

/// What an app is for. The list groups apps under these names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Internet,
    Office,
    Games,
    Media,
    Development,
    Tools,
    Other,
    /// Not shown in the list; see `HIDDEN`.
    Hidden,
}

impl Category {
    /// The groups, in the order the list shows them.
    pub const ALL: [Category; 7] = [
        Category::Internet,
        Category::Office,
        Category::Games,
        Category::Media,
        Category::Development,
        Category::Tools,
        Category::Other,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Category::Internet => "Internet",
            Category::Office => "Office",
            Category::Games => "Games",
            Category::Media => "Media",
            Category::Development => "Development",
            Category::Tools => "Tools",
            Category::Other => "Other",
            Category::Hidden => HIDDEN,
        }
    }
}

/// Words that mark a group. The first match wins, so narrow words come first.
const CATEGORY_WORDS: &[(Category, &[&str])] = &[
    (
        Category::Games,
        &[
            "steam",
            "epic games",
            "epicgames",
            "battle.net",
            "gog",
            "ubisoft",
            "rockstar",
            "minecraft",
            "riot",
            "valorant",
            "league of legends",
            "world of warcraft",
            "cataclysm",
            "diablo",
            "overwatch",
            "xbox",
            "game bar",
            "game pass",
            "itch",
            "playnite",
            "artcraft",
            "wowup",
            "solitaire",
            "minesweeper",
            "chess",
            "freecell",
            "mahjong",
            "poker",
            "sudoku",
            "zelda",
            "pokemon",
            "purble place",
            "casual games",
            "pubcraft",
            "hearts",
        ],
    ),
    (
        Category::Office,
        &[
            "word",
            "excel",
            "powerpoint",
            "onenote",
            "outlook",
            "office",
            "libreoffice",
            "onlyoffice",
            "textmaker",
            "planmaker",
            "presentations",
            "acrobat",
            "pdf",
            "obsidian",
            "notion",
            "joplin",
            "evernote",
            "bibisco",
            "scrivener",
            "xournal",
            "calendar",
            "sticky notes",
            "to do",
            "document",
            "spreadsheet",
            "presentation",
            "phone link",
            "power automate",
        ],
    ),
    (
        Category::Internet,
        &[
            "chrome",
            "chromium",
            "firefox",
            "betterbird",
            "thunderbird",
            "seamonkey",
            "edge",
            "brave",
            "opera",
            "vivaldi",
            "waterfox",
            "floorp",
            "zen",
            "librewolf",
            "pale moon",
            "browser",
            "discord",
            "slack",
            "teams",
            "zoom",
            "telegram",
            "signal",
            "whatsapp",
            "skype",
            "element",
            "mumble",
            "mail",
            "ftp",
            "pop peeper",
            "downloader",
        ],
    ),
    (
        Category::Media,
        &[
            "vlc",
            "potplayer",
            "mpv",
            "mpc-hc",
            "spotify",
            "itunes",
            "music",
            "photo",
            "video",
            "shotcut",
            "obs studio",
            "audacity",
            "gimp",
            "krita",
            "blender",
            "paint",
            "player",
            "media",
            "cinema",
            "davinci",
            "kdenlive",
            "handbrake",
            "streamlabs",
            "foobar",
            "aimp",
            "winamp",
            "irfanview",
            "jango radio",
            "euphony",
            "fxsound",
            "sound recorder",
            "voice recorder",
            "imagine",
            "comfy",
        ],
    ),
    (
        Category::Development,
        &[
            "visual studio",
            "vs code",
            "code",
            "rider",
            "pycharm",
            "intellij",
            "webstorm",
            "eclipse",
            "android studio",
            "git",
            "node",
            "python",
            "rust",
            "cargo",
            "terminal",
            "powershell",
            "command prompt",
            "docker",
            "postman",
            "insomnia",
            "sublime",
            "dev home",
            "windows kits",
            "application verifier",
            "sql",
            "unity",
            "godot",
            "development kit",
            "app cert kit",
        ],
    ),
    (
        Category::Tools,
        &[
            "settings",
            "control panel",
            "task manager",
            "explorer",
            "files",
            "commander",
            "q-dir",
            "file pilot",
            "file labs",
            "deskbox",
            "7-zip",
            "winrar",
            "zip",
            "notepad",
            "calculator",
            "clock",
            "alarms",
            "administrative tools",
            "windows tools",
            "device manager",
            "disk",
            "defrag",
            "registry editor",
            "regedit",
            "amd software",
            "nvidia",
            "armoury crate",
            "razer synapse",
            "command palette",
            "snipping",
            "get help",
            "feedback",
            "family",
            "resource monitor",
            "services",
            "system information",
            "system configuration",
            "remote desktop",
            "quick assist",
            "virtual assistant",
            "windows backup",
            "windows security",
            "recovery",
            "memory diagnostics",
            "character map",
            "on-screen keyboard",
            "magnify",
            "narrator",
            "steps recorder",
            "odbc",
            "iscsi",
            "dns changer",
            "rainmeter",
            "powertoys",
            "power toys",
            "winaero",
            "windhawk",
            "wintoys",
            "sharex",
            "volume2",
            "opus",
            "captions",
            "font",
            "store",
            "pc manager",
            "profile manager",
        ],
    ),
];

/// Read an "App name = Category" line from the config.
pub fn parse_move(entry: &str) -> Option<(String, String)> {
    let (app, category) = entry.split_once('=')?;
    let app = app.trim();
    let category = category.trim();
    if app.is_empty() || category.is_empty() {
        return None;
    }
    Some((app.to_string(), category.to_string()))
}

/// The category names, in the order the list shows them: the built-in groups,
/// then your own, with "Other" last. "Hidden" is never one of them.
pub fn group_names(custom: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Category::ALL
        .iter()
        .filter(|category| **category != Category::Other)
        .map(|category| category.title().to_string())
        .collect();
    for name in custom {
        let name = name.trim();
        // A name that is one of the built-in groups would appear twice.
        let built_in = Category::ALL
            .iter()
            .any(|category| category.title().eq_ignore_ascii_case(name));
        if !name.is_empty()
            && !built_in
            && !name.eq_ignore_ascii_case(HIDDEN)
            && !names.iter().any(|n| n.eq_ignore_ascii_case(name))
        {
            names.push(name.to_string());
        }
    }
    names.push(Category::Other.title().to_string());
    names
}

/// The names the "Move to..." menu offers: the categories of the list, then
/// "Hidden" at the end, out of the way.
pub fn move_names(custom: &[String]) -> Vec<String> {
    let mut names = group_names(custom);
    names.push(HIDDEN.to_string());
    names
}

/// Best guess at what an app is for, from its name and program file.
pub fn category(app: &App) -> Category {
    if app.hidden {
        return Category::Hidden;
    }
    let mut name = app.title.to_lowercase();
    let path = app.path.to_string_lossy();
    if !path.starts_with("shell:") {
        if let Some(stem) = app.path.file_stem().and_then(|s| s.to_str()) {
            name.push(' ');
            name.push_str(&stem.to_lowercase());
        }
    }
    for (category, words) in CATEGORY_WORDS {
        if words.iter().any(|w| name.contains(w)) {
            return *category;
        }
    }
    Category::Other
}

impl App {
    pub fn from_path(path: PathBuf) -> App {
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| path.display().to_string());
        App {
            title,
            path,
            hidden: false,
        }
    }
}

/// Walk a Start menu folder and collect shortcut paths. The depth limit stops
/// a folder junction from looping forever.
fn collect_shortcuts(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            // Shortcuts here start programs at login; they are not apps.
            if name.eq_ignore_ascii_case("Startup") {
                continue;
            }
            collect_shortcuts(&path, depth + 1, out);
        } else if name.to_ascii_lowercase().ends_with(".lnk") {
            out.push(path);
        }
    }
}

/// Names Windows puts in the Start menu that are not apps: uninstallers,
/// readme files, links to web pages.
const NOT_APPS: [&str; 11] = [
    "uninstall",
    "private browsing",
    "readme",
    "read me",
    "release notes",
    "license",
    "changelog",
    "whatsnew",
    "what's new",
    "website",
    "homepage",
];

fn junk_name(title: &str) -> bool {
    let t = title.to_lowercase();
    NOT_APPS.iter().any(|k| t.contains(k))
}

/// Does this shortcut start an app? The Start menu also holds readme files,
/// help files and uninstallers. A shortcut that starts a program (`.exe`), or
/// one that has an app id of its own (File Explorer), counts as an app.
fn is_app(link: &Path, title: &str) -> bool {
    if junk_name(title) {
        return false;
    }
    match target(link) {
        Some(program) => {
            program
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                || jumplist::link_id(link).is_some()
        }
        None => jumplist::link_id(link).is_some(),
    }
}

/// All apps from the Start menu, sorted by name, one entry per name.
pub fn start_menu_apps() -> Vec<App> {
    let mut files = Vec::new();
    for var in ["ProgramData", "APPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            let dir = PathBuf::from(base)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            collect_shortcuts(&dir, 0, &mut files);
        }
    }

    // The same app can be listed for all users and for this user.
    let mut seen: HashSet<String> = HashSet::new();
    let mut apps: Vec<App> = Vec::new();
    for file in files {
        let mut app = App::from_path(file);
        if !seen.insert(app.title.to_lowercase()) {
            continue;
        }
        // Not an app (a readme, an uninstaller, a document): kept, out of the
        // list, in "Hidden".
        app.hidden = !is_app(&app.path, &app.title);
        apps.push(app);
    }

    apps.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    apps
}

/// Does this `AppsFolder` id name an app? That folder also lists help files,
/// documents and uninstallers, whose ids are file paths or class ids, and the
/// extra verbs of an app (Firefox's private browsing window) after a `;`.
pub fn usable_app_id(id: &str) -> bool {
    if id.is_empty() || id.contains(';') {
        return false;
    }
    id.contains('!') || !id.contains(&['\\', '/', '{', ':', '"'][..])
}

/// Store (UWP) apps: the items in the shell's `AppsFolder`. They have no
/// program file; the shell starts them from their app id.
pub fn folder_apps() -> Vec<App> {
    use windows::Win32::UI::Shell::{BHID_EnumItems, IEnumShellItems};

    let mut apps = Vec::new();
    unsafe {
        let root: IShellItem = match SHCreateItemFromParsingName(
            &HSTRING::from("shell:AppsFolder"),
            None::<&IBindCtx>,
        ) {
            Ok(i) => i,
            Err(_) => return apps,
        };
        let list: IEnumShellItems = match root.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems) {
            Ok(l) => l,
            Err(_) => return apps,
        };
        loop {
            let mut one = [None];
            if list.Next(&mut one, None).is_err() {
                break;
            }
            let Some(item) = one[0].take() else {
                break;
            };
            let Ok(item) = item.cast::<IShellItem2>() else {
                continue;
            };
            let id = item
                .GetString(&jumplist::PKEY_APP_ID)
                .map(jumplist::take_string)
                .unwrap_or_default();
            if !usable_app_id(&id) {
                continue;
            }
            let title = item
                .GetDisplayName(SIGDN_NORMALDISPLAY)
                .map(jumplist::take_string)
                .unwrap_or_default();
            let title = title.trim().to_string();
            if title.is_empty() {
                continue;
            }
            apps.push(App {
                title: title.clone(),
                path: PathBuf::from(format!("shell:AppsFolder\\{id}")),
                hidden: junk_name(&title),
            });
        }
    }
    apps.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    apps
}

/// Every app the launcher lists: Start menu shortcuts, then Store apps, one
/// entry per name.
pub fn all_apps() -> Vec<App> {
    let mut apps = start_menu_apps();
    let mut seen: HashSet<String> = apps.iter().map(|a| a.title.to_lowercase()).collect();
    for app in folder_apps() {
        if seen.insert(app.title.to_lowercase()) {
            apps.push(app);
        }
    }
    apps.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    // A runaway list is not useful. The limit is high enough for the hidden
    // items too.
    apps.truncate(600);
    apps
}

/// Turn a config entry into a path: an absolute path, a relative path that
/// exists, or a bare program name looked up in `PATH`.
pub fn resolve(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    // A Store app is not a file: the shell starts it from this name.
    if command.to_ascii_lowercase().starts_with("shell:") {
        return Some(PathBuf::from(command));
    }
    let path = PathBuf::from(command);
    if path.as_os_str().is_empty() {
        return None;
    }
    if path.exists() {
        return Some(path);
    }
    if path.is_absolute() {
        return None;
    }

    let has_ext = path.extension().is_some();
    let search = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&search) {
        let candidate = if has_ext {
            dir.join(&path)
        } else {
            dir.join(&path).with_extension("exe")
        };
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

/// The program a path starts: a shortcut's target, or the path itself.
///
/// A shortcut is not the program, so the config can name one app by its
/// shortcut and another by its program. This is cached: the task list asks
/// for it for every button on every refresh.
pub fn program(path: &Path) -> PathBuf {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static CACHE: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();

    let key = path.to_string_lossy().to_lowercase();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some(found) = map.get(&key) {
            return found.clone();
        }
    }
    let found = target(path).unwrap_or_else(|| path.to_path_buf());
    if let Ok(mut map) = cache.lock() {
        map.insert(key, found.clone());
    }
    found
}

/// Do these two paths start the same program? A shortcut and its program
/// count as the same.
pub fn same(a: &Path, b: &Path) -> bool {
    if a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) {
        return true;
    }
    let (a, b) = (program(a), program(b));
    if a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) {
        return true;
    }
    match (a.file_name(), b.file_name()) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        _ => false,
    }
}

/// Does this config entry point at `path`? An entry is "Name|command" or a
/// plain command.
pub fn entry_matches(entry: &str, path: &Path) -> bool {
    let command = entry
        .rsplit_once('|')
        .map(|(_, c)| c)
        .unwrap_or(entry)
        .trim();
    resolve(command).map_or(false, |p| same(&p, path))
}

/// Is `path` in this config list?
pub fn listed(list: &[String], path: &Path) -> bool {
    list.iter().any(|entry| entry_matches(entry, path))
}

/// The program a shortcut starts. `None` when the path is not a shortcut or
/// does not name a program (a document, a folder, ...).
pub fn target(link: &Path) -> Option<PathBuf> {
    if !link
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
    {
        return None;
    }
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = shell.cast().ok()?;
        file.Load(&HSTRING::from(link.as_os_str()), STGM_READ)
            .ok()?;
        let mut buf = [0u16; 1024];
        shell.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (!text.is_empty()).then(|| PathBuf::from(text))
    }
}

/// Start an app with the shell, which also handles `.lnk` files.
pub fn launch(path: &Path) {
    let file = HSTRING::from(path.as_os_str());
    unsafe {
        // The return value is a HINSTANCE cast to a value; 32 and below means
        // an error.
        let rc = ShellExecuteW(None, w!("open"), &file, None, None, SW_SHOWNORMAL);
        if rc.0 as isize <= 32 {
            // A Store app sometimes refuses this form; the shell's own starter
            // opens it.
            let name = HSTRING::from(path.to_string_lossy().as_ref());
            ShellExecuteW(
                None,
                w!("open"),
                w!("explorer.exe"),
                &name,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_line_names_an_app_and_a_category() {
        assert_eq!(
            parse_move("Steam = Games"),
            Some(("Steam".to_string(), "Games".to_string()))
        );
        assert_eq!(
            parse_move("  Steam=Games  "),
            Some(("Steam".to_string(), "Games".to_string()))
        );
        assert_eq!(parse_move("Steam"), None);
        assert_eq!(parse_move(" = Games"), None);
        assert_eq!(parse_move("Steam = "), None);
    }

    #[test]
    fn hidden_is_offered_but_never_in_the_list() {
        let names = group_names(&[]);
        assert!(!names.iter().any(|n| n.eq_ignore_ascii_case(HIDDEN)));
        // A category you made with that name is ignored.
        let names = group_names(&["hidden".to_string()]);
        assert!(!names.iter().any(|n| n.eq_ignore_ascii_case(HIDDEN)));
        // The move menu offers it, after every other name.
        let moves = move_names(&[]);
        assert_eq!(moves.last().map(String::as_str), Some(HIDDEN));
    }

    #[test]
    fn a_hidden_app_has_no_guessed_category() {
        let app = App {
            title: "Steam".to_string(),
            path: PathBuf::from("steam.lnk"),
            hidden: true,
        };
        assert_eq!(category(&app), Category::Hidden);
        let app = App {
            hidden: false,
            ..app
        };
        assert_eq!(category(&app), Category::Games);
    }

    #[test]
    fn your_own_categories_come_before_other() {
        let names = group_names(&["Work".to_string(), "other".to_string()]);
        assert_eq!(names.first().map(String::as_str), Some("Internet"));
        assert_eq!(names.last().map(String::as_str), Some("Other"));
        assert!(names.contains(&"Work".to_string()));
        // "other" does not appear twice, in any case.
        assert_eq!(
            names
                .iter()
                .filter(|n| n.eq_ignore_ascii_case("other"))
                .count(),
            1
        );
    }
}
