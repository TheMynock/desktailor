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

use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use windows::Win32::UI::HiDpi::GetDpiForSystem;

use super::{icons, Module};
use crate::apps::{self, App};
use crate::config::BarCfg;
use crate::layout::Size;
use crate::ui::{AppItem, LauncherState, PanelWindow};

/// Row height in the open list. Must match the row height in panel.slint.
const ROW_LOGICAL: i32 = 32;
/// The search box across the top of the popup.
const SEARCH_LOGICAL: i32 = 40;
/// Title row of the popup ("Pinned" / "All apps").
const HEADER_LOGICAL: i32 = 24;
/// Space under the list.
const PAD_LOGICAL: i32 = 12;
/// Power buttons along the bottom of the popup.
const POWER_LOGICAL: i32 = 36;
/// Popup width. Must match the widths in panel.slint.
const POPUP_W_LOGICAL: i32 = 640;
/// Icon size (logical px): big tiles in the popup, small rows in the list.
const PINNED_ICON_LOGICAL: i32 = 36;
const LIST_ICON_LOGICAL: i32 = 20;
/// Shell icon look-ups per wake-up. Each one costs a few milliseconds, so
/// doing them all before showing the list made the first open feel slow.
const ICONS_PER_PUMP: usize = 6;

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
    /// Pinned apps from the config, resolved when the config is applied.
    pinned: Vec<App>,
    pinned_items: Vec<AppItem>,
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
    /// Row indices in `rows` that still need an icon.
    pending_icons: Vec<usize>,
    /// Search text from the list's search box.
    query: String,
    /// The folders that are open, by lower-case name.
    expanded: HashSet<String>,
    /// The letters down the right edge of the list, and the row of each.
    letters: Vec<String>,
    letter_rows: Vec<i32>,
    /// Results of the Windows search for settings, files and folders.
    hits: Vec<crate::search::Hit>,
    /// Goes up with every search, so an old answer is dropped.
    search_seq: u64,
    icons: HashMap<PathBuf, Image>,
    open: bool,
    max_rows: i32,
    /// The config, for the right-click menu (pin labels, jump lists).
    cfg: BarCfg,
    /// Where the bar put this module, in device pixels along its main axis.
    /// The popup opens next to it.
    slot_offset: i32,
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

/// Icon for a path, loaded once and kept.
fn icon_for(cache: &mut HashMap<PathBuf, Image>, path: &Path, px: i32) -> Image {
    if let Some(img) = cache.get(path) {
        return img.clone();
    }
    let img = icons::shell_image(&path.to_string_lossy(), px).unwrap_or_default();
    cache.insert(path.to_path_buf(), img.clone());
    img
}

fn make_items(state: &mut State, apps: &[App], px: i32) -> Vec<AppItem> {
    apps.iter()
        .map(|app| AppItem {
            title: app.title.clone().into(),
            icon: icon_for(&mut state.icons, &app.path, px),
            header: false,
            folder: false,
            expanded: false,
            indented: false,
        })
        .collect()
}

/// Size of the popup window in device pixels. It is one size, tall as the list
/// may get: the list shrinks and grows inside it, and the window stays put.
fn popup_size(state: &State) -> (i32, i32) {
    let scale = dpi() as f32 / 96.0;
    let rows = state.max_rows;
    let mon = crate::monitor_rect();

    let mut width = (POPUP_W_LOGICAL as f32 * scale) as i32;
    let mut height =
        ((SEARCH_LOGICAL + HEADER_LOGICAL + rows * ROW_LOGICAL + POWER_LOGICAL + PAD_LOGICAL)
            as f32
            * scale) as i32;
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

/// Read the Start menu and build the list model, once.
fn prepare(state: &Rc<RefCell<State>>) {
    if state.borrow().apps.is_empty() {
        let list = apps::list();
        // The settings window lists every app, the folder items too.
        let mut all = list.apps.clone();
        for folder in &list.folders {
            all.extend(folder.items.iter().cloned());
        }
        all.sort_by_key(|a| a.title.to_lowercase());
        LIVE_APPS.with(|apps| *apps.borrow_mut() = Some(all));
        let mut st = state.borrow_mut();
        st.apps = list.apps;
        st.folders = list.folders;
    }
    filter_apps(state);
}

/// Build the rows from the search text. With no search text the rows are the
/// letters A–Z, the apps, and the Start menu folders, which open to show
/// their items. A search shows one flat list of the apps that match.
fn filter_apps(state: &Rc<RefCell<State>>) {
    let mut st = state.borrow_mut();
    let query = st.query.trim().to_lowercase();
    let mut rows: Vec<Row> = Vec::new();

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

    let items: Vec<AppItem> = rows
        .iter()
        .map(|row| match row {
            Row::Letter(text) => AppItem {
                title: text.as_str().into(),
                icon: Image::default(),
                header: true,
                folder: false,
                expanded: false,
                indented: false,
            },
            Row::App(i) => {
                let app = &st.shown[*i];
                AppItem {
                    title: app.title.as_str().into(),
                    icon: st.icons.get(&app.path).cloned().unwrap_or_default(),
                    header: false,
                    folder: false,
                    expanded: false,
                    indented: false,
                }
            }
            Row::Folder(fi) => {
                let folder = &st.folders[*fi];
                AppItem {
                    title: folder.name.as_str().into(),
                    icon: st.icons.get(&folder.path).cloned().unwrap_or_default(),
                    header: false,
                    folder: true,
                    expanded: st.expanded.contains(&folder.name.to_lowercase()),
                    indented: false,
                }
            }
            Row::Item(fi, ii) => {
                let app = &st.folders[*fi].items[*ii];
                AppItem {
                    title: app.title.as_str().into(),
                    icon: st.icons.get(&app.path).cloned().unwrap_or_default(),
                    header: false,
                    folder: false,
                    expanded: false,
                    indented: true,
                }
            }
        })
        .collect();
    let pending: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| icon_path(&st, row).is_some_and(|path| !st.icons.contains_key(&path)))
        .map(|(r, _)| r)
        .rev()
        .collect();

    st.letters = letters;
    st.letter_rows = letter_rows;
    st.app_items = items;
    st.rows = rows;
    st.pending_icons = pending;
    st.apps_model = Some(Rc::new(VecModel::from(st.app_items.clone())));
}

/// Load up to `budget` missing icons into the list. Returns how many loaded.
fn load_icons(state: &Rc<RefCell<State>>, budget: usize) -> usize {
    let mut loaded = 0;
    for _ in 0..budget {
        let next = {
            let mut st = state.borrow_mut();
            let row = st.pending_icons.pop();
            row.and_then(|row| {
                let path = icon_path(&st, st.rows.get(row)?)?;
                Some((row, path))
            })
        };
        let Some((row, path)) = next else {
            break;
        };

        let image = {
            let mut st = state.borrow_mut();
            icon_for(&mut st.icons, &path, icon_px(LIST_ICON_LOGICAL))
        };
        let (model, item) = {
            let mut st = state.borrow_mut();
            if let Some(item) = st.app_items.get_mut(row) {
                item.icon = image;
            }
            (st.apps_model.clone(), st.app_items.get(row).cloned())
        };
        if let (Some(model), Some(item)) = (model, item) {
            model.set_row_data(row, item);
        }
        loaded += 1;
    }

    if loaded > 0 {
        crate::popup::refresh();
    }
    loaded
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
    let (model, pinned) = {
        let st = state.borrow();
        (st.apps_model.clone(), st.pinned_items.clone())
    };
    if let Some(model) = model {
        crate::popup::set_items(pinned, ModelRc::from(model));
        crate::popup::refresh();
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
        st.search_seq = st.search_seq.wrapping_add(1);
        drop(st);
        if reset {
            crate::popup::with_ui(|popup| popup.set_query("".into()));
        }
    }
    prepare(state);

    let rows = {
        let mut st = state.borrow_mut();
        // The Start menu is ready by now, so a pin that could not be found
        // earlier gets its place back here.
        read_pinned(&mut st);
        let pinned = st.pinned.clone();
        st.pinned_items = make_items(&mut st, &pinned, icon_px(PINNED_ICON_LOGICAL));
        st.max_rows as usize
    };
    // Usually everything is warm already. If not, finish the rows the user
    // will see before showing the window; the rest follow in the background.
    load_icons(state, rows);

    state.borrow_mut().open = true;
    ui.global::<LauncherState>().set_open(true);
    show_list(state);
}

/// Put the list model in the popup and place the window, so its height fits
/// the rows it now shows.
fn show_list(state: &Rc<RefCell<State>>) {
    let (width, height, model, anchor, pinned_items) = {
        let st = state.borrow();
        let (w, h) = popup_size(&st);
        (
            w,
            h,
            st.apps_model.clone(),
            st.slot_offset,
            st.pinned_items.clone(),
        )
    };
    let Some(model) = model else {
        return;
    };
    crate::popup::set_items(pinned_items, ModelRc::from(model));
    push_letters(state);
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
            let path = local
                .borrow()
                .pinned
                .get(index as usize)
                .map(|a| a.path.clone());
            if let Some(path) = path {
                apps::launch(&path);
            }
            finish(&weak);
        });
    });

    let local = state.clone();
    let weak = panel.clone();
    crate::popup::with_ui(|popup| {
        popup.on_launch_app(move |row| {
            if let Some(app) = app_at(&local, row) {
                apps::launch(&app.path);
            }
            finish(&weak);
        });
    });

    // Right click on a pinned app or on a row of the app list: the same menu
    // the task buttons show, so jump lists and pins work here too.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_context_pinned(move |index| {
            let app = local.borrow().pinned.get(index as usize).cloned();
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
            let seq = {
                let mut st = local.borrow_mut();
                st.query = text.to_string();
                st.hits.clear();
                st.search_seq = st.search_seq.wrapping_add(1);
                st.search_seq
            };
            crate::search::submit(seq, text.to_string());
            update_list(&local);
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
fn read_pinned(st: &mut State) {
    st.pinned.clear();
    for entry in st.cfg.launcher.pinned.clone() {
        // "Name|command" gives the button a friendly name.
        let (title, command) = match entry.split_once('|') {
            Some((t, c)) => (Some(t.trim()), c.trim()),
            None => (None, entry.trim()),
        };
        match apps::resolve(command) {
            Some(path) => {
                let mut app = App::from_path(path);
                if let Some(t) = title {
                    if !t.is_empty() {
                        app.title = t.to_string();
                    }
                }
                st.pinned.push(app);
            }
            None => eprintln!("launcher: cannot find pinned app \"{command}\""),
        }
    }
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
        let mut st = self.state.borrow_mut();
        st.cfg = cfg.clone();
        st.max_rows = cfg.launcher.max_rows;
        read_pinned(&mut st);
        let pinned = st.pinned.clone();
        st.pinned_items = make_items(&mut st, &pinned, icon_px(PINNED_ICON_LOGICAL));
        let ready = st.apps_model.is_some();
        drop(st);
        // A saved move or category changes the list, which may be open.
        if ready {
            update_list(&self.state);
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

        // Read the Start menu now and fill the icons while the bar is idle, so
        // the first open has nothing to wait for.
        prepare(&self.state);
        crate::host::request_pump();
    }

    fn set_slot(&mut self, offset: i32, _length: i32) {
        self.state.borrow_mut().slot_offset = offset;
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
                    let exe = std::env::var_os("windir")
                        .map(|w| {
                            Path::new(&w)
                                .join("ImmersiveControlPanel")
                                .join("SystemSettings.exe")
                        })
                        .unwrap_or_else(|| {
                            PathBuf::from(r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe")
                        });
                    for hit in &hits {
                        if hit.kind == crate::search::Kind::Setting
                            && !st.icons.contains_key(&hit.target)
                        {
                            let icon = icon_for(&mut st.icons, &exe, px);
                            st.icons.insert(hit.target.clone(), icon);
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
        if self.state.borrow().pending_icons.is_empty() {
            return;
        }
        // A few icons per wake-up, whether the list is open or not, so a click
        // later finds the list ready.
        load_icons(&self.state, ICONS_PER_PUMP);
        if !self.state.borrow().pending_icons.is_empty() {
            crate::host::request_pump();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
