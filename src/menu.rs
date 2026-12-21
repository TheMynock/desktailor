//! The right-click menu, shared by task buttons and launcher icons.
//!
//! It uses the launcher popup window as a menu (see `popup::show_menu`), so a
//! menu needs no extra window. The rows are built here, and the action behind
//! each row is run here, so both modules show the same menu.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL, WM_CLOSE};

use crate::apps;
use crate::config;
use crate::jumplist;
use crate::ui::MenuEntry;

/// How many jump list entries the menu shows per list.
const JUMP_ROWS: usize = 6;
/// Row height and menu width, logical pixels. Match `MenuEntry` rows in
/// panel.slint.
const ROW_LOGICAL: i32 = 30;
const WIDTH_LOGICAL: i32 = 260;
const PAD_LOGICAL: i32 = 8;

/// What one menu row does.
#[derive(Clone)]
enum Action {
    Launch(PathBuf),
    /// Open a jump list entry: a file, a folder, or a task (program + args).
    Open {
        path: PathBuf,
        args: String,
    },
    Close(isize),
    PinTasks(String),
    UnpinTasks(String),
    PinLauncher(String),
    UnpinLauncher(String),
    /// Read the weather again now.
    WeatherRefresh,
    /// Open the settings window on the weather page.
    WeatherSettings,
    /// Change the weather to a saved place. Every weather module follows.
    WeatherPlace(String),
    /// Sign out, sleep, restart, shut down or lock.
    Power(crate::power::Power),
    /// Open the Recycle Bin.
    RecycleOpen,
    /// Empty the Recycle Bin.
    RecycleEmpty,
    /// Wallpaper: next, previous or a random picture in the slideshow folder.
    WallpaperNext,
    WallpaperPrev,
    WallpaperRandom,
    /// Open the settings window on the wallpaper page.
    WallpaperSettings,
    /// Open the slideshow folder in Explorer.
    WallpaperOpenFolder,
}

/// The button the menu belongs to.
pub struct Target {
    /// Shown as the menu title.
    title: String,
    /// The program or shortcut. Used for "Open" and for the pin commands.
    path: Option<PathBuf>,
    /// What the jump lists are keyed by, when that is not `path` itself (a
    /// shortcut starts a program; the lists belong to the program).
    probe: Option<PathBuf>,
    /// The AppUserModelID behind the button, when it has one. A shortcut
    /// carries it, and some shortcuts (Explorer's) have nothing else.
    id: Option<String>,
    /// The window behind the button, when it is a running window.
    hwnd: Option<isize>,
}

impl Target {
    /// A menu for a running window.
    pub fn window(title: String, path: Option<PathBuf>, hwnd: isize) -> Target {
        Target {
            title,
            probe: None,
            id: None,
            path,
            hwnd: Some(hwnd),
        }
    }

    /// A menu for an app that is not running: "Open" starts `path`.
    pub fn app(title: String, path: PathBuf) -> Target {
        // Both lookups call the shell and are cached, so a right-click on a
        // pinned app does not wait for it again.
        let probe = Some(apps::program(&path));
        let id = jumplist::link_id(&path);
        Target {
            title,
            path: Some(path),
            probe,
            id,
            hwnd: None,
        }
    }
}

thread_local! {
    /// The action behind each row of the open menu.
    static ACTIONS: RefCell<Vec<Option<Action>>> = const { RefCell::new(Vec::new()) };
    /// The bar the open menu belongs to. The menu is a window of its own, so
    /// its click runs with no bar active; a pin or a move must still reach the
    /// bar the user opened the menu on.
    static MENU_BAR: Cell<usize> = const { Cell::new(0) };
}

/// Connect the menu window's callback. Call it from a module's `start()`.
pub fn wire() {
    crate::popup::with_menu(|menu| {
        menu.on_menu_action(move |index| {
            let action = ACTIONS.with(|a| a.borrow().get(index as usize).cloned().flatten());
            crate::popup::hide_menu();
            if let Some(action) = action {
                let bar = MENU_BAR.with(|b| b.get());
                crate::with_bar(bar, || run(action));
            }
        });
    });
}

/// Build the menu for `target` and show it at the cursor.
pub fn show(target: Target, cfg: &crate::config::BarCfg) {
    let (entries, actions) = build(&target, cfg);
    let scale = dpi() as f32 / 96.0;
    let width = (WIDTH_LOGICAL as f32 * scale) as i32;
    let height = ((entries.len() as i32 * ROW_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;

    ACTIONS.with(|a| *a.borrow_mut() = actions);
    MENU_BAR.with(|b| b.set(crate::active_bar()));
    crate::popup::show_menu(entries, width, height);
}

fn dpi() -> i32 {
    (unsafe { GetDpiForSystem() } as i32).max(96)
}

fn build(target: &Target, cfg: &crate::config::BarCfg) -> (Vec<MenuEntry>, Vec<Option<Action>>) {
    let mut entries: Vec<MenuEntry> = Vec::new();
    let mut actions: Vec<Option<Action>> = Vec::new();
    let mut row = |label: &str, kind: i32, action: Option<Action>| {
        entries.push(MenuEntry {
            label: label.into(),
            kind,
        });
        actions.push(action);
    };

    row(&target.title, 1, None);
    row("", 2, None);

    // The app's own jump list: recent entries, then its tasks. The shell keeps
    // both in one file per app; see `jumplist`.
    let handle = target.hwnd.unwrap_or(0);
    let program = target.probe.as_deref().or(target.path.as_deref());
    let mut recent = jumplist::recent(handle, program, JUMP_ROWS);
    let mut tasks = jumplist::tasks(handle, program, JUMP_ROWS);
    // Some shortcuts start no file program (Explorer's): their app id is the
    // only way to find the jump list.
    if recent.is_empty() && tasks.is_empty() {
        if let Some(id) = target.id.as_deref() {
            recent = jumplist::recent_for(id, JUMP_ROWS);
            tasks = jumplist::tasks_for(id, JUMP_ROWS);
        }
    }
    for list in [recent, tasks] {
        if list.is_empty() {
            continue;
        }
        for item in list {
            row(
                &item.title,
                0,
                Some(Action::Open {
                    path: item.path,
                    args: item.args,
                }),
            );
        }
        row("", 2, None);
    }

    match (target.hwnd, &target.path) {
        (Some(hwnd), _) => row("Close window", 0, Some(Action::Close(hwnd))),
        (None, Some(path)) => row("Open", 0, Some(Action::Launch(path.clone()))),
        (None, None) => {}
    }

    if let Some(path) = &target.path {
        row("", 2, None);
        let command = path.to_string_lossy().into_owned();

        let pinned = apps::listed(&cfg.tasks.pinned, path);
        row(
            if pinned {
                "Unpin from task list"
            } else {
                "Pin to task list"
            },
            0,
            Some(if pinned {
                Action::UnpinTasks(command.clone())
            } else {
                Action::PinTasks(command.clone())
            }),
        );

        let pinned = apps::listed(&cfg.launcher.pinned, path);
        row(
            if pinned {
                "Unpin from launcher"
            } else {
                "Pin to launcher"
            },
            0,
            Some(if pinned {
                Action::UnpinLauncher(command.clone())
            } else {
                Action::PinLauncher(command)
            }),
        );
    }

    (entries, actions)
}

fn run(action: Action) {
    match action {
        Action::Launch(path) => apps::launch(&path),
        Action::Open { path, args } => {
            let file = HSTRING::from(path.to_string_lossy().as_ref());
            let params = HSTRING::from(args.as_str());
            unsafe {
                ShellExecuteW(None, w!("open"), &file, &params, None, SW_SHOWNORMAL);
            }
        }
        Action::Close(hwnd) => unsafe {
            let _ = PostMessageW(HWND(hwnd as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        Action::PinTasks(cmd) => set_pinned("tasks", &cmd, true),
        Action::UnpinTasks(cmd) => set_pinned("tasks", &cmd, false),
        Action::PinLauncher(cmd) => set_pinned("launcher", &cmd, true),
        Action::UnpinLauncher(cmd) => set_pinned("launcher", &cmd, false),
        Action::WeatherRefresh => crate::modules::weather::request_refresh(),
        Action::WeatherSettings => crate::popup::show_module_page("weather"),
        Action::WeatherPlace(city) => {
            if let Err(e) = crate::popup::use_weather_place(&city) {
                crate::warn!("menu: could not change the weather place: {e}");
            }
        }
        Action::Power(action) => {
            if let Err(e) = crate::power::run(action) {
                crate::warn!("power: {e}");
            }
        }
        Action::RecycleOpen => crate::modules::recycle::open_bin(),
        Action::RecycleEmpty => crate::modules::recycle::empty_bin(),
        Action::WallpaperNext => crate::modules::wallpaper::menu_next(),
        Action::WallpaperPrev => crate::modules::wallpaper::menu_prev(),
        Action::WallpaperRandom => crate::modules::wallpaper::menu_random(),
        Action::WallpaperSettings => crate::popup::show_module_page("wallpaper"),
        Action::WallpaperOpenFolder => crate::modules::wallpaper::open_folder(),
    }
}

/// Show the wallpaper menu at the cursor: next, previous, random, the settings
/// page, and the slideshow folder when one is set.
pub fn show_wallpaper() {
    let cfg = crate::config::file_config().wallpaper;
    let folder = cfg.folder;
    let mut entries = vec![
        MenuEntry {
            label: "Wallpaper".into(),
            kind: 1,
        },
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
    ];
    let mut actions = vec![None, None];
    // Next, previous and random move through the slideshow folder, so they
    // show only in Slideshow mode.
    if cfg.mode == crate::config::WallpaperMode::Slideshow {
        entries.extend([
            MenuEntry {
                label: "Next wallpaper".into(),
                kind: 0,
            },
            MenuEntry {
                label: "Previous wallpaper".into(),
                kind: 0,
            },
            MenuEntry {
                label: "Random wallpaper".into(),
                kind: 0,
            },
            MenuEntry {
                label: "".into(),
                kind: 2,
            },
        ]);
        actions.extend([
            Some(Action::WallpaperNext),
            Some(Action::WallpaperPrev),
            Some(Action::WallpaperRandom),
            None,
        ]);
    }
    entries.push(MenuEntry {
        label: "Wallpaper settings...".into(),
        kind: 0,
    });
    actions.push(Some(Action::WallpaperSettings));
    if !folder.trim().is_empty() {
        entries.push(MenuEntry {
            label: "".into(),
            kind: 2,
        });
        entries.push(MenuEntry {
            label: "Open picture folder".into(),
            kind: 0,
        });
        actions.push(None);
        actions.push(Some(Action::WallpaperOpenFolder));
    }
    MENU_BAR.with(|b| b.set(crate::active_bar()));
    let scale = dpi() as f32 / 96.0;
    let width = (WIDTH_LOGICAL as f32 * scale) as i32;
    let height = ((entries.len() as i32 * ROW_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;
    ACTIONS.with(|a| *a.borrow_mut() = actions);
    crate::popup::show_menu(entries, width, height);
}

/// The power menu of the launcher: sign out, sleep, restart, shut down and
/// lock. When Windows Update waits for a restart, it also offers to install
/// the updates on restart or shut down, as the Windows Start menu does.
pub fn show_power() {
    let mut entries = vec![
        MenuEntry {
            label: "Power".into(),
            kind: 1,
        },
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
        MenuEntry {
            label: "Sign out".into(),
            kind: 0,
        },
        MenuEntry {
            label: "Sleep".into(),
            kind: 0,
        },
        MenuEntry {
            label: "Restart".into(),
            kind: 0,
        },
        MenuEntry {
            label: "Shut down".into(),
            kind: 0,
        },
    ];
    let mut actions = vec![
        None,
        None,
        Some(Action::Power(crate::power::Power::LogOut)),
        Some(Action::Power(crate::power::Power::Sleep)),
        Some(Action::Power(crate::power::Power::Restart)),
        Some(Action::Power(crate::power::Power::ShutDown)),
    ];
    if crate::power::update_pending() {
        entries.extend([
            MenuEntry {
                label: "Update and restart".into(),
                kind: 0,
            },
            MenuEntry {
                label: "Update and shut down".into(),
                kind: 0,
            },
        ]);
        actions.extend([
            Some(Action::Power(crate::power::Power::UpdateRestart)),
            Some(Action::Power(crate::power::Power::UpdateShutDown)),
        ]);
    }
    entries.push(MenuEntry {
        label: "Lock".into(),
        kind: 0,
    });
    actions.push(Some(Action::Power(crate::power::Power::Lock)));
    MENU_BAR.with(|b| b.set(crate::active_bar()));

    let scale = dpi() as f32 / 96.0;
    let width = (WIDTH_LOGICAL as f32 * scale) as i32;
    let height = ((entries.len() as i32 * ROW_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;
    ACTIONS.with(|a| *a.borrow_mut() = actions);
    crate::popup::show_menu(entries, width, height);
}

/// Show the Recycle Bin menu at the cursor: Open or Empty.
pub fn show_recycle() {
    let entries = vec![
        MenuEntry {
            label: "Recycle bin".into(),
            kind: 1,
        },
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
        MenuEntry {
            label: "Open".into(),
            kind: 0,
        },
        MenuEntry {
            label: "Empty".into(),
            kind: 0,
        },
    ];
    let actions = vec![
        None,
        None,
        Some(Action::RecycleOpen),
        Some(Action::RecycleEmpty),
    ];
    MENU_BAR.with(|b| b.set(crate::active_bar()));

    let scale = dpi() as f32 / 96.0;
    let width = (WIDTH_LOGICAL as f32 * scale) as i32;
    let height = ((entries.len() as i32 * ROW_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;
    ACTIONS.with(|a| *a.borrow_mut() = actions);
    crate::popup::show_menu(entries, width, height);
}

/// Show the menu of the weather module at the cursor: read it again, change to
/// a saved place, or open its settings page.
pub fn show_weather() {
    let mut entries = vec![
        MenuEntry {
            label: "Weather".into(),
            kind: 1,
        },
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
        MenuEntry {
            label: "Refresh now".into(),
            kind: 0,
        },
        MenuEntry {
            label: "Weather settings...".into(),
            kind: 0,
        },
    ];
    let mut actions = vec![
        None,
        None,
        Some(Action::WeatherRefresh),
        Some(Action::WeatherSettings),
    ];
    // The saved places: every weather module changes with one click, and the
    // list stays short.
    let places = crate::config::file_config().weather.locations;
    if !places.is_empty() {
        entries.push(MenuEntry {
            label: "".into(),
            kind: 2,
        });
        entries.push(MenuEntry {
            label: "Saved places".into(),
            kind: 1,
        });
        actions.push(None);
        actions.push(None);
        for city in places.iter().take(crate::config::WEATHER_LOCATIONS_MAX) {
            entries.push(MenuEntry {
                label: city.as_str().into(),
                kind: 0,
            });
            actions.push(Some(Action::WeatherPlace(city.clone())));
        }
    }
    MENU_BAR.with(|b| b.set(crate::active_bar()));

    let scale = dpi() as f32 / 96.0;
    let width = (WIDTH_LOGICAL as f32 * scale) as i32;
    let height = ((entries.len() as i32 * ROW_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;
    ACTIONS.with(|a| *a.borrow_mut() = actions);
    crate::popup::show_menu(entries, width, height);
}

/// The active bar as the config file holds it now. A change from a menu builds
/// on the file, not on the copy the bars loaded: two quick changes must not
/// lose one, and the watcher can reload between them.
fn bar_of_file() -> crate::config::BarCfg {
    config::file_config()
        .bars
        .get(crate::active_bar())
        .cloned()
        .unwrap_or_default()
}

/// Write the new list to the config file. The running panel reloads it on its
/// own: the config watcher sees the change.
fn set_pinned(section: &str, command: &str, pin: bool) {
    let cfg = bar_of_file();
    let mut list = if section == "tasks" {
        cfg.tasks.pinned.clone()
    } else {
        cfg.launcher.pinned.clone()
    };
    let path = PathBuf::from(command);

    if pin {
        if !apps::listed(&list, &path) {
            list.push(command.to_string());
        }
    } else {
        list.retain(|entry| !apps::entry_matches(entry, &path));
    }

    let path = config::config_path();
    let saved = if section == "tasks" {
        // The task list's pins are shared by every bar.
        config::set_task_pins(&path, &list)
    } else {
        // The launcher's lists are shared by every bar.
        config::set_launcher_list(&path, "pinned", &list)
    };
    if let Err(e) = saved {
        crate::warn!("could not save pinned apps: {e}");
        return;
    }
    // Do not wait for the config watcher: the bar and the settings window
    // must show the new pin now.
    crate::request_reload();
}
