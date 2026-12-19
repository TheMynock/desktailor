//! Windows' own search for files, folders and settings, for the launcher.
//!
//! Files and folders come from the Windows Search index, through a shell
//! search folder built the same way the Start menu builds one. Settings come
//! from the Settings app's common pages and from the Control Panel items the
//! shell lists. All of it runs on one background thread: the launcher sends
//! the search text, and takes the newest answer on its next wake-up.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IBindCtx, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Search::{
    ICondition, IQueryParser, IQueryParserManager, IQuerySolution, QueryParserManager,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, ISearchFolderItemFactory, IShellItem,
    SHCreateItemFromParsingName, SearchFolderItemFactory, SIGDN, SIGDN_DESKTOPABSOLUTEPARSING,
    SIGDN_NORMALDISPLAY,
};

/// How many settings and how many files and folders a search shows.
const SETTINGS_MAX: usize = 4;
const FILES_MAX: usize = 6;

/// Where a result leads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Settings page or a Control Panel item.
    Setting,
    /// A file or a folder on disk.
    File,
}

/// One result of the Windows search.
#[derive(Clone)]
pub struct Hit {
    pub kind: Kind,
    pub title: String,
    /// What the shell starts: a path, an `ms-settings:` address, or a
    /// `shell:::` address.
    pub target: PathBuf,
}

/// A settings entry: a title, what it starts and words that match it.
struct Setting {
    title: String,
    target: String,
    keywords: String,
}

/// The Settings app's common pages, with words people type to find them.
const SETTINGS_PAGES: &[(&str, &str, &str)] = &[
    (
        "Display",
        "ms-settings:display",
        "brightness resolution scale hdr night light",
    ),
    (
        "Night light",
        "ms-settings:nightlight",
        "blue light warmth display",
    ),
    (
        "Sound",
        "ms-settings:sound",
        "volume speakers microphone audio output input",
    ),
    (
        "Notifications",
        "ms-settings:notifications",
        "alerts banners focus",
    ),
    (
        "Focus",
        "ms-settings:quietmomentshome",
        "do not disturb focus assist",
    ),
    (
        "Power & battery",
        "ms-settings:powersleep",
        "sleep battery saver energy",
    ),
    (
        "Storage",
        "ms-settings:storagesense",
        "disk space drive clean",
    ),
    (
        "Multitasking",
        "ms-settings:multitasking",
        "snap windows virtual desktops",
    ),
    (
        "Bluetooth & devices",
        "ms-settings:bluetooth",
        "pair mouse printer devices",
    ),
    (
        "Mouse",
        "ms-settings:mousetouchpad",
        "pointer cursor touchpad",
    ),
    (
        "Typing",
        "ms-settings:typing",
        "keyboard autocorrect suggestions",
    ),
    (
        "Wi-Fi",
        "ms-settings:network-wifi",
        "wireless internet network",
    ),
    (
        "Ethernet",
        "ms-settings:network-ethernet",
        "cable wired network",
    ),
    ("VPN", "ms-settings:network-vpn", "connection network"),
    ("Proxy", "ms-settings:network-proxy", "network server"),
    (
        "Network & internet",
        "ms-settings:network",
        "network wi-fi ethernet vpn",
    ),
    (
        "Background",
        "ms-settings:personalization-background",
        "wallpaper picture desktop",
    ),
    (
        "Colors",
        "ms-settings:personalization-colors",
        "dark mode light theme accent",
    ),
    ("Themes", "ms-settings:themes", "theme wallpaper colors"),
    (
        "Lock screen",
        "ms-settings:lockscreen",
        "lock sign in screen picture",
    ),
    ("Taskbar", "ms-settings:taskbar", "bar buttons corner"),
    (
        "Apps & features",
        "ms-settings:appsfeatures",
        "uninstall programs software remove",
    ),
    (
        "Default apps",
        "ms-settings:defaultapps",
        "browser mail photo",
    ),
    (
        "Startup apps",
        "ms-settings:startupapps",
        "start up login boot",
    ),
    (
        "Optional features",
        "ms-settings:optionalfeatures",
        "features components install",
    ),
    ("Accounts", "ms-settings:yourinfo", "profile user picture"),
    (
        "Sign-in options",
        "ms-settings:signinoptions",
        "password pin hello fingerprint",
    ),
    (
        "Email & accounts",
        "ms-settings:emailandaccounts",
        "work school account",
    ),
    (
        "Date & time",
        "ms-settings:dateandtime",
        "clock calendar time zone",
    ),
    (
        "Language & region",
        "ms-settings:regionlanguage",
        "language keyboard region format",
    ),
    ("Game Mode", "ms-settings:gaming-gamemode", "games gaming"),
    (
        "Accessibility",
        "ms-settings:accessibility",
        "ease of access narrator magnifier contrast",
    ),
    (
        "Privacy & security",
        "ms-settings:privacy",
        "permissions camera microphone location",
    ),
    (
        "Windows Update",
        "ms-settings:windowsupdate",
        "update patches upgrade",
    ),
    (
        "Windows Security",
        "ms-settings:windowsdefender",
        "defender antivirus firewall virus",
    ),
    (
        "Developer",
        "ms-settings:developers",
        "developer mode sideload",
    ),
    (
        "About",
        "ms-settings:about",
        "system information version build device",
    ),
];

struct Request {
    seq: u64,
    query: String,
}

static SENDER: OnceLock<Mutex<Sender<Request>>> = OnceLock::new();
static DONE: Mutex<Option<(u64, Vec<Hit>)>> = Mutex::new(None);

/// Start the search thread and build the settings list, so the first search
/// does not wait for it.
pub fn start() {
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Request>();
        std::thread::spawn(move || worker(rx));
        Mutex::new(tx)
    });
}

/// Ask for results for a new search text. `seq` goes up with every search, so
/// the launcher can drop an answer that arrived after the text changed.
pub fn submit(seq: u64, query: String) {
    start();
    if let Some(tx) = SENDER.get() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(Request { seq, query });
        }
    }
}

/// The newest answer, if the search thread has finished one.
pub fn take() -> Option<(u64, Vec<Hit>)> {
    DONE.lock().ok().and_then(|mut slot| slot.take())
}

fn worker(rx: Receiver<Request>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let settings = settings_index();
    while let Ok(mut request) = rx.recv() {
        // Only the newest text matters: skip the ones typed before it.
        while let Ok(newer) = rx.try_recv() {
            request = newer;
        }
        if request.query.trim().is_empty() {
            continue;
        }
        let hits = run(&request.query, &settings);
        if let Ok(mut slot) = DONE.lock() {
            *slot = Some((request.seq, hits));
        }
        crate::host::request_pump();
    }
}

fn run(query: &str, settings: &[Setting]) -> Vec<Hit> {
    let mut hits = match_settings(query, settings);
    hits.extend(files(query, FILES_MAX));
    hits
}

/// The settings that match the search text: the Settings app's pages first,
/// then the Control Panel items.
fn match_settings(query: &str, all: &[Setting]) -> Vec<Hit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(u8, &Setting)> = Vec::new();
    for s in all {
        let title = s.title.to_lowercase();
        // A title that starts with the text comes first; then one that has
        // it; then one whose keywords have it.
        let score = if title.starts_with(&q) {
            0
        } else if title.contains(&q) {
            1
        } else if s.keywords.to_lowercase().contains(&q) {
            2
        } else {
            continue;
        };
        scored.push((score, s));
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.title.to_lowercase().cmp(&b.1.title.to_lowercase()))
    });
    scored
        .into_iter()
        .take(SETTINGS_MAX)
        .map(|(_, s)| Hit {
            kind: Kind::Setting,
            title: s.title.clone(),
            target: PathBuf::from(&s.target),
        })
        .collect()
}

fn settings_index() -> Vec<Setting> {
    let mut out: Vec<Setting> = SETTINGS_PAGES
        .iter()
        .map(|(title, target, keywords)| Setting {
            title: (*title).to_string(),
            target: (*target).to_string(),
            keywords: (*keywords).to_string(),
        })
        .collect();
    out.extend(control_panel());
    out.sort_by_key(|s| s.title.to_lowercase());
    out
}

/// The items of the shell's "All Control Panel Items" folder: every applet
/// in one list, not the category folders.
fn control_panel() -> Vec<Setting> {
    let mut out = Vec::new();
    unsafe {
        let folder: IShellItem = match SHCreateItemFromParsingName(
            w!("shell:::{ED7BA470-8E54-465E-825C-99712043E01C}"),
            None::<&IBindCtx>,
        ) {
            Ok(folder) => folder,
            Err(_) => return out,
        };
        let list: IEnumShellItems = match folder.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems) {
            Ok(list) => list,
            Err(_) => return out,
        };
        loop {
            let mut items = [None; 1];
            let mut fetched = 0u32;
            if list.Next(&mut items, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = items[0].take() else {
                break;
            };
            let (Some(title), Some(parsing)) = (
                item_text(&item, SIGDN_NORMALDISPLAY),
                item_text(&item, SIGDN_DESKTOPABSOLUTEPARSING),
            ) else {
                continue;
            };
            out.push(Setting {
                title,
                target: format!("shell:{parsing}"),
                keywords: String::new(),
            });
        }
    }
    out
}

/// Search the Windows Search index for files and folders whose name or
/// contents match the text.
fn files(query: &str, max: usize) -> Vec<Hit> {
    let mut out: Vec<Hit> = Vec::new();
    unsafe {
        let mut body = || -> windows::core::Result<()> {
            let manager: IQueryParserManager =
                CoCreateInstance(&QueryParserManager, None, CLSCTX_INPROC_SERVER)?;
            let parser: IQueryParser = manager.CreateLoadedParser(w!("SystemIndex"), 0)?;
            let text = HSTRING::from(query);
            let solution: IQuerySolution = parser.Parse(PCWSTR(text.as_ptr()), None)?;
            let mut condition: Option<ICondition> = None;
            solution.GetQuery(Some(&mut condition), None)?;
            let condition = condition.ok_or_else(|| windows::core::Error::from(E_FAIL))?;

            let factory: ISearchFolderItemFactory =
                CoCreateInstance(&SearchFolderItemFactory, None, CLSCTX_INPROC_SERVER)?;
            factory.SetDisplayName(w!("Desktailor"))?;
            factory.SetCondition(&condition)?;
            let root: IShellItem = factory.GetShellItem()?;
            let list: IEnumShellItems = root.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems)?;
            loop {
                if out.len() >= max {
                    break;
                }
                let mut items = [None; 1];
                let mut fetched = 0u32;
                if list.Next(&mut items, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                let Some(item) = items[0].take() else {
                    break;
                };
                let (Some(title), Some(parsing)) = (
                    item_text(&item, SIGDN_NORMALDISPLAY),
                    item_text(&item, SIGDN_DESKTOPABSOLUTEPARSING),
                ) else {
                    continue;
                };
                let path = PathBuf::from(&parsing);
                // Only real files and folders on a drive: a search can also
                // return shell items that have no path to open. Shortcuts in
                // the Start menu are already in the app list.
                if !Path::new(&parsing).is_absolute()
                    || parsing.to_lowercase().contains("\\start menu\\")
                {
                    continue;
                }
                if out.iter().any(|h| h.target == path) {
                    continue;
                }
                out.push(Hit {
                    kind: Kind::File,
                    title,
                    target: path,
                });
            }
            Ok(())
        };
        let _ = body();
    }
    out
}

/// An item's display or parsing name as text.
unsafe fn item_text(item: &IShellItem, which: SIGDN) -> Option<String> {
    let pw = item.GetDisplayName(which).ok()?;
    let text = pw.to_string().ok();
    CoTaskMemFree(Some(pw.0 as *const core::ffi::c_void));
    let text = text?.trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages() -> Vec<Setting> {
        SETTINGS_PAGES
            .iter()
            .map(|(title, target, keywords)| Setting {
                title: (*title).to_string(),
                target: (*target).to_string(),
                keywords: (*keywords).to_string(),
            })
            .collect()
    }

    #[test]
    fn settings_match_by_name_and_by_word() {
        let all = pages();
        let hits = match_settings("blue", &all);
        assert_eq!(
            hits.first().map(|h| h.title.as_str()),
            Some("Bluetooth & devices")
        );
        assert_eq!(hits[0].target, PathBuf::from("ms-settings:bluetooth"));
        let hits = match_settings("dark", &all);
        assert_eq!(hits.first().map(|h| h.title.as_str()), Some("Colors"));
        let hits = match_settings("display", &all);
        assert_eq!(hits.first().map(|h| h.title.as_str()), Some("Display"));
    }

    #[test]
    fn blank_text_finds_nothing() {
        assert!(match_settings("  ", &pages()).is_empty());
    }

    #[test]
    fn control_panel_items_come_from_the_shell() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let items = control_panel();
        crate::warn!("control panel items: {}", items.len());
        for s in items.iter().take(3) {
            crate::warn!("  {} -> {}", s.title, s.target);
        }
        assert!(!items.is_empty());
        assert!(items.iter().all(|s| s.target.starts_with("shell:")));
    }

    #[test]
    fn windows_search_finds_files() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let hits = files("notepad", 3);
        crate::warn!(
            "file hits: {:?}",
            hits.iter()
                .map(|h| (&h.title, &h.target))
                .collect::<Vec<_>>()
        );
        assert!(hits.len() <= 3);
        assert!(hits.iter().all(|h| h.target.is_absolute()));
    }
}
