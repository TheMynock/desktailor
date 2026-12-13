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
use crate::config::{self, BarCfg};
use crate::layout::Size;
use crate::power;
use crate::ui::{AppItem, LauncherState, PanelWindow};

/// Row height in the open list. Must match the row height in panel.slint.
const ROW_LOGICAL: i32 = 32;
/// Title row of the popup ("Pinned" / "All apps").
const HEADER_LOGICAL: i32 = 32;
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

/// One row of the list: a category name, or an app (index into `visible`).
#[derive(Clone)]
enum Row {
    /// A category name. Its apps follow when the category is open.
    Header(String),
    App(usize),
    /// The row that starts a new category of your own.
    NewCategory,
}

#[derive(Default)]
struct State {
    /// Pinned apps from the config, resolved when the config is applied.
    pinned: Vec<App>,
    pinned_items: Vec<AppItem>,
    apps: Vec<App>,
    /// The apps the list shows now: `apps`, kept to the search text.
    visible: Vec<App>,
    /// The list model, kept so rows can be filled without resetting the
    /// scroll position.
    apps_model: Option<Rc<VecModel<AppItem>>>,
    app_items: Vec<AppItem>,
    /// The rows of the list: category names and apps, in the order shown.
    rows: Vec<Row>,
    /// Row indices in `rows` that still need an icon.
    pending_icons: Vec<usize>,
    /// Search text from the list's search box.
    query: String,
    /// The category names of your own, from the config.
    custom: Vec<String>,
    /// Where you put an app: (app title, category name), from the config.
    moves: Vec<(String, String)>,
    /// The category rows that are open, by lower-case name.
    expanded: HashSet<String>,
    /// The row for a new category was clicked and is waiting for a name.
    naming: bool,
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
            expanded: false,
            indented: false,
            create: false,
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
        ((HEADER_LOGICAL + rows * ROW_LOGICAL + POWER_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;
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
    let loaded = {
        let mut st = state.borrow_mut();
        if st.apps.is_empty() {
            st.apps = apps::all_apps();
        }
        st.apps.clone()
    };
    LIVE_APPS.with(|apps| *apps.borrow_mut() = Some(loaded));
    filter_apps(state);
}

/// The category of an app: where you put it, or the best guess.
fn category_of(state: &State, app: &App) -> String {
    for (title, category) in &state.moves {
        if title.eq_ignore_ascii_case(&app.title) {
            return category.clone();
        }
    }
    apps::category(app).title().to_string()
}

/// Build the list from the search text and the open categories. With no search
/// text the list is the category names only; a search shows a flat list of the
/// apps that match.
fn filter_apps(state: &Rc<RefCell<State>>) {
    let mut st = state.borrow_mut();
    let query = st.query.trim().to_lowercase();
    // The category of every app, before a search drops any of them.
    let all: Vec<(App, String)> = {
        let fixed: &State = &st;
        st.apps
            .iter()
            .map(|app| (app.clone(), category_of(fixed, app)))
            .collect()
    };
    // "Hidden" apps show in no list, not even a search: to see them again, move
    // them with "Move to...".
    let picked: Vec<(App, String)> = all
        .into_iter()
        .filter(|(app, category)| {
            query.is_empty()
                || (!category.eq_ignore_ascii_case(apps::HIDDEN)
                    && app.title.to_lowercase().contains(&query))
        })
        .collect();
    st.visible = picked.iter().map(|(app, _)| app.clone()).collect();
    let categories: Vec<String> = picked.into_iter().map(|(_, category)| category).collect();

    let mut rows: Vec<Row> = Vec::with_capacity(st.visible.len() + 8);
    if query.is_empty() {
        for name in apps::group_names(&st.custom) {
            let here: Vec<usize> = categories
                .iter()
                .enumerate()
                .filter(|(_, category)| category.eq_ignore_ascii_case(&name))
                .map(|(i, _)| i)
                .collect();
            if here.is_empty() {
                continue;
            }
            rows.push(Row::Header(name.clone()));
            if st.expanded.contains(&name.to_lowercase()) {
                rows.extend(here.into_iter().map(Row::App));
            }
        }
        rows.push(Row::NewCategory);
    } else {
        rows.extend((0..st.visible.len()).map(Row::App));
    }

    let visible = &st.visible;
    let expanded = &st.expanded;
    let grouped = query.is_empty();
    let items: Vec<AppItem> = rows
        .iter()
        .map(|row| match row {
            Row::Header(name) => AppItem {
                title: name.as_str().into(),
                icon: Image::default(),
                header: true,
                expanded: expanded.contains(&name.to_lowercase()),
                indented: false,
                create: false,
            },
            Row::NewCategory => AppItem {
                title: "New category...".into(),
                icon: Image::default(),
                header: true,
                expanded: false,
                indented: false,
                create: true,
            },
            Row::App(i) => AppItem {
                title: visible[*i].title.clone().into(),
                icon: st.icons.get(&visible[*i].path).cloned().unwrap_or_default(),
                header: false,
                expanded: false,
                indented: grouped,
                create: false,
            },
        })
        .collect();
    let pending: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter_map(|(r, row)| match row {
            Row::App(i) if !st.icons.contains_key(&visible[*i].path) => Some(r),
            _ => None,
        })
        .rev()
        .collect();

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
            st.pending_icons
                .pop()
                .and_then(|row| match st.rows.get(row) {
                    Some(Row::App(i)) => st
                        .visible
                        .get(*i)
                        .map(|a| (row, a.title.clone(), a.path.clone())),
                    _ => None,
                })
        };
        let Some((row, title, path)) = next else {
            break;
        };

        let image = {
            let mut st = state.borrow_mut();
            icon_for(&mut st.icons, &path, icon_px(LIST_ICON_LOGICAL))
        };
        let model = {
            let mut st = state.borrow_mut();
            if let Some(item) = st.app_items.get_mut(row) {
                item.icon = image.clone();
            }
            st.apps_model.clone()
        };
        if let Some(model) = model {
            model.set_row_data(
                row,
                AppItem {
                    title: title.into(),
                    icon: image,
                    header: false,
                    expanded: false,
                    indented: true,
                    create: false,
                },
            );
        }
        loaded += 1;
    }

    if loaded > 0 {
        crate::popup::refresh();
    }
    loaded
}

/// The app on a list row, if that row is an app and not a category name.
fn app_at(state: &Rc<RefCell<State>>, row: i32) -> Option<App> {
    let st = state.borrow();
    match st.rows.get(row as usize) {
        Some(Row::App(i)) => st.visible.get(*i).cloned(),
        _ => None,
    }
}

/// Build the list again and put it in the popup. The window keeps its size;
/// the list shrinks and scrolls inside it.
fn update_list(state: &Rc<RefCell<State>>) {
    filter_apps(state);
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
        // Every open starts fresh: no search text, no half-typed name, and no
        // category left open.
        let reset = !st.query.is_empty() || st.naming || !st.expanded.is_empty();
        st.query.clear();
        st.naming = false;
        st.expanded.clear();
        drop(st);
        if reset {
            crate::popup::with_ui(|popup| {
                popup.set_query("".into());
                popup.set_new_name("".into());
                popup.set_naming(false);
            });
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

    // Right click on a category name: a small menu with "Delete category", for
    // the categories you made. A built-in category has no such menu.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_context_category(move |row| {
            let name = {
                let st = local.borrow();
                match st.rows.get(row as usize) {
                    Some(Row::Header(name)) => Some(name.clone()),
                    _ => None,
                }
            };
            let Some(name) = name else {
                return;
            };
            let mine = local
                .borrow()
                .custom
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&name));
            if mine {
                crate::menu::show_category(name);
            }
        });
    });

    // Search: keep the apps whose name matches. The window does not resize.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_search_changed(move |text| {
            local.borrow_mut().query = text.to_string();
            update_list(&local);
            crate::host::request_pump();
        });
    });

    // A category row opens or closes its apps. The last row starts a new
    // category.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_toggle_category(move |row| {
            let clicked = {
                let st = local.borrow();
                st.rows.get(row as usize).cloned()
            };
            match clicked {
                Some(Row::Header(name)) => {
                    let key = name.to_lowercase();
                    let mut st = local.borrow_mut();
                    if !st.expanded.remove(&key) {
                        st.expanded.insert(key);
                    }
                    drop(st);
                    update_list(&local);
                    crate::host::request_pump();
                }
                Some(Row::NewCategory) => {
                    local.borrow_mut().naming = true;
                    crate::popup::with_ui(|popup| {
                        popup.set_new_name("".into());
                        popup.set_naming(true);
                    });
                    update_list(&local);
                    crate::host::request_pump();
                }
                _ => {}
            }
        });
    });

    // The name for the new category was typed and Enter was pressed.
    let local = state.clone();
    crate::popup::with_ui(|popup| {
        popup.on_new_category(move |name| {
            add_category(&local, name.as_str());
        });
    });

    // Power buttons along the bottom.
    let weak = panel;
    crate::popup::with_ui(|popup| {
        popup.on_power(move |index| {
            let action = match index {
                0 => power::Power::LogOut,
                1 => power::Power::Sleep,
                2 => power::Power::Restart,
                _ => power::Power::ShutDown,
            };
            finish(&weak);
            if let Err(e) = power::run(action) {
                eprintln!("power: {e}");
            }
        });
    });
}

/// Add a category of your own, open it, and save it in the config.
fn add_category(state: &Rc<RefCell<State>>, name: &str) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    // "Hidden" belongs to the list, not to you.
    if name.eq_ignore_ascii_case(apps::HIDDEN) {
        let mut st = state.borrow_mut();
        st.naming = false;
        drop(st);
        update_list(state);
        crate::host::request_pump();
        return;
    }
    let cfg = crate::current_bar();
    let mut list = cfg.launcher.categories.clone();
    if !list.iter().any(|c| c.eq_ignore_ascii_case(name)) {
        list.push(name.to_string());
    }
    let path = config::config_path();
    // The launcher's lists are shared by every bar.
    if let Err(e) = config::set_launcher_list(&path, "categories", &list) {
        eprintln!("could not save the new category: {e}");
    }
    {
        let mut st = state.borrow_mut();
        st.naming = false;
        st.custom = list;
        st.expanded.insert(name.to_lowercase());
    }
    // The name row itself goes away in `poll`: taking it away inside its own
    // key callback would pull it from under Slint.
    update_list(state);
    crate::host::request_pump();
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
        st.custom = cfg.launcher.categories.clone();
        // A move only counts when its category still exists. A category you
        // deleted, or a name you edited by hand, would hide the app.
        let known = apps::move_names(&st.custom);
        st.moves = cfg
            .launcher
            .moves
            .iter()
            .filter_map(|entry| apps::parse_move(entry))
            .filter(|(_, category)| known.iter().any(|name| name.eq_ignore_ascii_case(category)))
            .collect();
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

        wire_popup(&self.state, ui);
        crate::menu::wire();

        // Read the Start menu now and fill the icons while the bar is idle, so
        // the first open has nothing to wait for.
        prepare(&self.state);
        crate::host::request_pump();
    }

    fn set_slot(&mut self, offset: i32, _length: i32) {
        self.state.borrow_mut().slot_offset = offset;
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // The popup closes itself when the pointer leaves; keep our flag and
        // the button highlight in step with it.
        let open = crate::popup::is_open();
        if self.state.borrow().open != open {
            self.state.borrow_mut().open = open;
            ui.global::<LauncherState>().set_open(open);
        }
        // A typed category name was taken: hide the name row here, not inside
        // its own key callback.
        if !self.state.borrow().naming && crate::popup::naming() {
            crate::popup::with_ui(|popup| {
                popup.set_naming(false);
                popup.set_new_name("".into());
            });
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
