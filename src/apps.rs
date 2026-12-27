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
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

use crate::jumplist;

/// One thing the launcher can start.
#[derive(Clone, Debug)]
pub struct App {
    /// Shown in the list: the shortcut's file name without `.lnk`.
    pub title: String,
    /// Path handed to the shell (a `.lnk`, `.exe`, ...).
    pub path: PathBuf,
    /// Windows puts more than apps in the Start menu: readme files,
    /// uninstallers, shortcuts to documents. They do not show at the top of
    /// the list; inside their Start menu folder they still show.
    pub hidden: bool,
}

/// A folder of the Start menu, such as "7-Zip". Its row opens to show its
/// shortcuts, help files and the rest.
#[derive(Clone, Debug)]
pub struct Folder {
    /// The folder name, as the Start menu shows it.
    pub name: String,
    /// The folder itself, for its icon.
    pub path: PathBuf,
    /// Everything in the folder, subfolders included, sorted by name.
    pub items: Vec<App>,
}

/// The Start menu as the list shows it: apps at the top, and folders.
#[derive(Default)]
pub struct List {
    pub apps: Vec<App>,
    pub folders: Vec<Folder>,
}

impl List {
    /// Every app, the folder items too, sorted. The settings window lists
    /// them in one column.
    pub fn all_apps(&self) -> Vec<App> {
        let mut all = self.apps.clone();
        for folder in &self.folders {
            all.extend(folder.items.iter().cloned());
        }
        all.sort_by_key(|a| a.title.to_lowercase());
        all
    }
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
    apps.sort_by_key(|a| a.title.to_lowercase());
    apps
}

/// Every app the launcher lists, the folder items too.
pub fn all_apps() -> Vec<App> {
    list().all_apps()
}

/// Read the Start menu: the shortcuts at its top, and one folder row for each
/// of its folders. A folder row holds every shortcut below it, so "7-Zip"
/// shows its help file and its file manager together.
pub fn list() -> List {
    let mut apps: Vec<App> = Vec::new();
    let mut folders: Vec<Folder> = Vec::new();
    for var in ["ProgramData", "APPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            let dir = PathBuf::from(base)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            read_menu(&dir, &mut apps, &mut folders);
        }
    }

    // The same app can sit in the menu of all users and of this user.
    let mut seen: HashSet<String> = HashSet::new();
    apps.retain(|a| seen.insert(a.title.to_lowercase()));
    let mut seen_folders: HashSet<String> = HashSet::new();
    folders.retain(|f| !f.items.is_empty() && seen_folders.insert(f.name.to_lowercase()));

    // Store apps have no folder of their own.
    for app in folder_apps() {
        if !app.hidden && seen.insert(app.title.to_lowercase()) {
            apps.push(app);
        }
    }

    // A readme or an uninstaller at the top of the menu is no app. Inside a
    // folder it shows, so nothing is lost.
    apps.retain(|a| !a.hidden);
    apps.sort_by_key(|a| a.title.to_lowercase());
    apps.truncate(600);
    folders.sort_by_key(|f| f.name.to_lowercase());
    List { apps, folders }
}

/// Read one Start menu folder: a `.lnk` here is an app, a directory here is a
/// folder row.
fn read_menu(dir: &Path, apps: &mut Vec<App>, folders: &mut Vec<Folder>) {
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
            let mut files = Vec::new();
            collect_shortcuts(&path, 0, &mut files);
            let mut items: Vec<App> = files
                .into_iter()
                .map(|file| {
                    let mut app = App::from_path(file);
                    app.hidden = !is_app(&app.path, &app.title);
                    app
                })
                .collect();
            items.sort_by_key(|a| a.title.to_lowercase());
            items.dedup_by_key(|a| a.title.to_lowercase());
            if !items.is_empty() {
                folders.push(Folder { name, path, items });
            }
        } else if name.to_ascii_lowercase().ends_with(".lnk") {
            let mut app = App::from_path(path);
            app.hidden = !is_app(&app.path, &app.title);
            apps.push(app);
        }
    }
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
    // Only the same full program path counts. Two programs can share a file
    // name (Firefox and Firefox Nightly are both firefox.exe), and comparing
    // names alone made them one button.
    let (a, b) = (program(a), program(b));
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// Does this config entry point at `path`? An entry is "Name|command" or a
/// plain command.
pub fn entry_matches(entry: &str, path: &Path) -> bool {
    let command = entry
        .rsplit_once('|')
        .map(|(_, c)| c)
        .unwrap_or(entry)
        .trim();
    resolve(command).is_some_and(|p| same(&p, path))
}

/// Is `path` in this config list?
pub fn listed(list: &[String], path: &Path) -> bool {
    list.iter().any(|entry| entry_matches(entry, path))
}

/// Open a shortcut file for reading. `None` when the path is not a shortcut
/// or Windows cannot read it.
fn open_link(link: &Path) -> Option<IShellLinkW> {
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
        Some(shell)
    }
}

/// The program a loaded shortcut starts, if it names one.
unsafe fn link_target(shell: &IShellLinkW) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    shell.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    (!text.is_empty()).then(|| PathBuf::from(text))
}

/// The program a shortcut starts. `None` when the path is not a shortcut or
/// does not name a program (a document, a folder, ...).
pub fn target(link: &Path) -> Option<PathBuf> {
    let shell = open_link(link)?;
    unsafe { link_target(&shell) }
}

/// The icon file and icon index a shortcut shows: its own icon location when
/// it names one, else the program it starts at index 0. `None` for a path that
/// is not a shortcut.
pub fn shortcut_icon(link: &Path) -> Option<(PathBuf, i32)> {
    let shell = open_link(link)?;
    unsafe {
        let mut buf = [0u16; 1024];
        let mut index = 0i32;
        if shell.GetIconLocation(&mut buf, &mut index).is_ok() {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
            if !text.is_empty() {
                return Some((PathBuf::from(text), index));
            }
        }
        Some((link_target(&shell)?, 0))
    }
}

/// Open a web address in the browser Windows uses for it.
pub fn open_url(url: &str) {
    let target = HSTRING::from(url);
    unsafe {
        let rc = ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL);
        if rc.0 as isize <= 32 {
            crate::warn!("launcher: could not open the address {url}");
        }
    }
}

/// Run a command line the way the Windows Run dialog does: the command goes
/// through `cmd.exe /C start`, which reads paths with spaces, arguments and
/// the built-in commands of the command prompt. The command prompt window
/// itself stays hidden.
pub fn run_command(command: &str) {
    let command = command.trim();
    if command.is_empty() {
        return;
    }
    let params = HSTRING::from(format!("/C start \"\" {command}"));
    unsafe {
        let rc = ShellExecuteW(None, w!("open"), w!("cmd.exe"), &params, None, SW_HIDE);
        if rc.0 as isize <= 32 {
            crate::warn!("launcher: could not run the command {command}");
        }
    }
}

/// Start an app with the shell, which also handles `.lnk` files.
pub fn launch(path: &Path) {
    let text = path.to_string_lossy();
    // A Control Panel item, a known folder or another shell address opens
    // through Explorer.
    if text.starts_with("shell:") {
        let params = HSTRING::from(text.as_ref());
        unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                w!("explorer.exe"),
                &params,
                None,
                SW_SHOWNORMAL,
            );
        }
        return;
    }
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

/// Start a program with administrator rights. Windows shows its consent
/// prompt first. A program that refuses loses nothing.
pub fn launch_admin(path: &Path) {
    let file = HSTRING::from(path.as_os_str());
    unsafe {
        let rc = ShellExecuteW(None, w!("runas"), &file, None, None, SW_SHOWNORMAL);
        if rc.0 as isize <= 32 {
            crate::warn!(
                "could not start {} as administrator (the prompt was closed or refused)",
                path.display()
            );
        }
    }
}
