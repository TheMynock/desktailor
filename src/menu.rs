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
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, IsIconic, PostMessageW, SetForegroundWindow, ShowWindow, SW_MINIMIZE,
    SW_RESTORE, SW_SHOWNORMAL, WM_CLOSE,
};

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
/// Height of the Recycle Bin question, logical pixels. Match the question
/// in `PanelMenu` in panel.slint.
const CONFIRM_LOGICAL: i32 = 70;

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
    /// Bring another window of a grouped task button to the front.
    Activate(isize),
    /// Start a program with administrator rights.
    RunAs(PathBuf),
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
    /// Ask before emptying the Recycle Bin.
    RecycleEmpty,
    /// Wallpaper: next, previous or a random picture in the slideshow folder.
    WallpaperNext,
    WallpaperPrev,
    WallpaperRandom,
    /// Open the settings window on the wallpaper page.
    WallpaperSettings,
    /// Open the slideshow folder in Explorer.
    WallpaperOpenFolder,
    /// Clipboard manager: copy an item back, pin, unpin or remove it.
    ClipboardCopy(crate::modules::clipboard::Item),
    ClipboardPin(crate::modules::clipboard::Item),
    ClipboardUnpin(crate::modules::clipboard::Item),
    ClipboardRemove(crate::modules::clipboard::Item),
    /// Clipboard manager: empty the recent and pinned lists.
    ClipboardClear,
    /// Clipboard manager: turn recording on or off, and keep its list menu
    /// open for the next item.
    ClipboardPause,
    /// Clipboard manager: turn recording on or off, and close the menu.
    ClipboardPauseOnly,
    /// Virtual pet: pet, feed or play with it.
    PetPet,
    PetFeed,
    PetPlay,
    PetTrick,
    PetNap,
    /// Open the settings window on the virtual pet page.
    PetSettings,
    /// Open the settings window on the page of any module.
    ModuleSettings(String),
    /// Media module: the player controls.
    MediaPrev,
    MediaToggle,
    MediaNext,
    MediaPlaylist,
    /// Media module: switch the bar's own player or the Windows media session.
    MediaSource(crate::config::MediaSource),
    /// Volume module: mute or unmute, open the Windows mixer, and make a
    /// sound output the default one.
    VolumeMute,
    VolumeMixer,
    VolumeOutput(String),
    /// Keyboard module: switch to one installed layout, by its handle.
    KeyboardLayout(isize),
    /// Keep Awake: choose the mode or the time limit, or turn it off.
    KeepAwakeScreen(bool),
    KeepAwakeLimit(Option<u64>),
    KeepAwakeOff,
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
    /// The other windows of a grouped task button: title and window.
    pub windows: Vec<(String, isize)>,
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
            windows: Vec::new(),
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
            windows: Vec::new(),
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
    /// The action behind the Pin or Unpin button of each menu row.
    static ALT_ACTIONS: RefCell<Vec<Option<Action>>> = const { RefCell::new(Vec::new()) };
    /// The action behind the cross button of each menu row.
    static REMOVE_ACTIONS: RefCell<Vec<Option<Action>>> = const { RefCell::new(Vec::new()) };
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
        menu.on_menu_pin(move |index| {
            let action = ALT_ACTIONS.with(|a| a.borrow().get(index as usize).cloned().flatten());
            crate::popup::hide_menu();
            if let Some(action) = action {
                let bar = MENU_BAR.with(|b| b.get());
                crate::with_bar(bar, || run(action));
            }
        });
        menu.on_menu_remove(move |index| {
            let action = REMOVE_ACTIONS.with(|a| a.borrow().get(index as usize).cloned().flatten());
            crate::popup::hide_menu();
            if let Some(action) = action {
                let bar = MENU_BAR.with(|b| b.get());
                crate::with_bar(bar, || run(action));
            }
        });
        // The menu window also asks the Recycle Bin question: 0 empties the
        // bin, 1 cancels.
        menu.on_confirm_answer(move |id| {
            crate::popup::hide_menu();
            if id == 0 {
                crate::modules::recycle::empty_bin_now_async();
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
    ALT_ACTIONS.with(|a| a.borrow_mut().clear());
    REMOVE_ACTIONS.with(|a| a.borrow_mut().clear());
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

    // A grouped task button lists its other windows first.
    if !target.windows.is_empty() {
        for (title, hwnd) in &target.windows {
            row(title, 0, Some(Action::Activate(*hwnd)));
        }
        row("", 2, None);
    }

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
        (Some(hwnd), Some(path)) => {
            row("New window", 0, Some(Action::Launch(path.clone())));
            row("Close window", 0, Some(Action::Close(hwnd)));
        }
        (Some(hwnd), None) => row("Close window", 0, Some(Action::Close(hwnd))),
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
                Action::PinLauncher(command.clone())
            }),
        );
        // Shell places are not programs: they cannot run as administrator.
        if !command.starts_with("shell:") {
            row("Run as administrator", 0, Some(Action::RunAs(path.clone())));
        }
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
        Action::Activate(hwnd) => unsafe {
            let h = HWND(hwnd as *mut _);
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            if GetForegroundWindow() != h {
                let _ = SetForegroundWindow(h);
            } else {
                let _ = ShowWindow(h, SW_MINIMIZE);
            }
        },
        Action::RunAs(path) => apps::launch_admin(&path),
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
        Action::RecycleEmpty => {
            let scale = dpi() as f32 / 96.0;
            let width = (WIDTH_LOGICAL as f32 * scale) as i32;
            let height = (CONFIRM_LOGICAL as f32 * scale) as i32;
            crate::popup::show_confirm(width, height);
        }
        Action::WallpaperNext => crate::modules::wallpaper::menu_next(),
        Action::WallpaperPrev => crate::modules::wallpaper::menu_prev(),
        Action::WallpaperRandom => crate::modules::wallpaper::menu_random(),
        Action::WallpaperSettings => crate::popup::show_module_page("wallpaper"),
        Action::WallpaperOpenFolder => crate::modules::wallpaper::open_folder(),
        Action::ClipboardCopy(item) => crate::modules::clipboard::copy_item(&item),
        Action::ClipboardPin(item) => {
            crate::modules::clipboard::pin(&item);
            refresh_clipboard();
        }
        Action::ClipboardUnpin(item) => {
            crate::modules::clipboard::unpin(&item);
            refresh_clipboard();
        }
        Action::ClipboardRemove(item) => {
            crate::modules::clipboard::remove(&item);
            refresh_clipboard();
        }
        Action::ClipboardClear => {
            crate::modules::clipboard::clear_all();
            refresh_clipboard();
        }
        Action::ClipboardPause => {
            crate::modules::clipboard::toggle_paused();
            refresh_clipboard();
        }
        Action::ClipboardPauseOnly => {
            crate::modules::clipboard::toggle_paused();
        }
        Action::PetPet => crate::modules::pet::interact(crate::modules::pet::PetAction::Pet),
        Action::PetFeed => crate::modules::pet::interact(crate::modules::pet::PetAction::Feed),
        Action::PetPlay => crate::modules::pet::interact(crate::modules::pet::PetAction::Play),
        Action::PetTrick => crate::modules::pet::interact(crate::modules::pet::PetAction::Trick),
        Action::PetNap => crate::modules::pet::interact(crate::modules::pet::PetAction::Nap),
        Action::PetSettings => crate::popup::show_module_page("pet"),
        Action::ModuleSettings(kind) => crate::popup::show_module_page(&kind),
        Action::MediaPrev => {
            crate::modules::media::menu_prev();
            crate::host::request_pump();
        }
        Action::MediaToggle => {
            crate::modules::media::menu_toggle();
            crate::host::request_pump();
        }
        Action::MediaNext => {
            crate::modules::media::menu_next();
            crate::host::request_pump();
        }
        Action::MediaPlaylist => crate::modules::media::show_playlist(),
        Action::MediaSource(source) => crate::modules::media::set_source(source),
        Action::VolumeMute => {
            let muted = crate::volume::muted().unwrap_or(false);
            crate::volume::set_muted(!muted);
            crate::volume_osd::show();
            crate::host::request_pump();
        }
        Action::VolumeMixer => crate::modules::volume::mixer(),
        Action::VolumeOutput(id) => {
            if !crate::volume::set_output(&id) {
                crate::warn!("menu: Windows did not switch the sound output");
            }
            crate::host::request_pump();
        }
        Action::KeyboardLayout(hkl) => crate::modules::keyboard::switch_to(hkl),
        Action::KeepAwakeScreen(screen) => {
            crate::keepawake::set_screen(screen);
            crate::host::request_pump();
        }
        Action::KeepAwakeLimit(limit) => {
            crate::keepawake::set_limit(limit);
            crate::host::request_pump();
        }
        Action::KeepAwakeOff => {
            crate::keepawake::turn_off();
            crate::host::request_pump();
        }
    }
}

/// Add one action row of a module menu.
fn action_row(
    entries: &mut Vec<MenuEntry>,
    actions: &mut Vec<Option<Action>>,
    label: &str,
    action: Action,
) {
    entries.push(MenuEntry {
        label: label.into(),
        kind: 0,
    });
    actions.push(Some(action));
}

/// Add a separator row to a menu.
fn separator(entries: &mut Vec<MenuEntry>, actions: &mut Vec<Option<Action>>) {
    entries.push(MenuEntry {
        label: "".into(),
        kind: 2,
    });
    actions.push(None);
}

/// Add a dimmed row to a menu. It does nothing when clicked.
fn disabled_row(entries: &mut Vec<MenuEntry>, actions: &mut Vec<Option<Action>>, label: &str) {
    entries.push(MenuEntry {
        label: label.into(),
        kind: 7,
    });
    actions.push(None);
}

/// Show the shared menu of a module at the cursor: its name, the actions that
/// fit it, then its settings page.
pub fn show_module(kind: &str) {
    let title = crate::modules::title(kind).unwrap_or(kind);
    let mut entries = vec![
        MenuEntry {
            label: title.into(),
            kind: 1,
        },
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
    ];
    let mut actions: Vec<Option<Action>> = vec![None, None];
    match kind {
        "media" => {
            let source = crate::modules::media::menu_source();
            let (playing, can_prev, can_toggle, can_next) = match source {
                crate::config::MediaSource::Local => {
                    (crate::player::view().playing, true, true, true)
                }
                crate::config::MediaSource::Session => {
                    let view = crate::session::view();
                    (view.playing, view.can_prev, view.can_toggle, view.can_next)
                }
            };
            if can_prev {
                action_row(
                    &mut entries,
                    &mut actions,
                    "Previous track",
                    Action::MediaPrev,
                );
            } else {
                disabled_row(&mut entries, &mut actions, "Previous track");
            }
            let label = if playing { "Pause" } else { "Play" };
            if can_toggle {
                action_row(&mut entries, &mut actions, label, Action::MediaToggle);
            } else {
                disabled_row(&mut entries, &mut actions, label);
            }
            if can_next {
                action_row(&mut entries, &mut actions, "Next track", Action::MediaNext);
            } else {
                disabled_row(&mut entries, &mut actions, "Next track");
            }
            if source == crate::config::MediaSource::Local {
                action_row(
                    &mut entries,
                    &mut actions,
                    "Open playlist",
                    Action::MediaPlaylist,
                );
            }
            separator(&mut entries, &mut actions);
            match source {
                crate::config::MediaSource::Local => {
                    disabled_row(&mut entries, &mut actions, "Source: Desktailor player");
                    action_row(
                        &mut entries,
                        &mut actions,
                        "Switch to Windows media session",
                        Action::MediaSource(crate::config::MediaSource::Session),
                    );
                }
                crate::config::MediaSource::Session => {
                    action_row(
                        &mut entries,
                        &mut actions,
                        "Switch to Desktailor player",
                        Action::MediaSource(crate::config::MediaSource::Local),
                    );
                    disabled_row(&mut entries, &mut actions, "Source: Windows media session");
                }
            }
            separator(&mut entries, &mut actions);
        }
        "volume" => {
            let muted = crate::volume::muted().unwrap_or(false);
            action_row(
                &mut entries,
                &mut actions,
                if muted { "Unmute" } else { "Mute" },
                Action::VolumeMute,
            );
            action_row(
                &mut entries,
                &mut actions,
                "Open Windows volume mixer",
                Action::VolumeMixer,
            );
            separator(&mut entries, &mut actions);
            let outputs = crate::volume::outputs();
            if !outputs.is_empty() {
                disabled_row(&mut entries, &mut actions, "Sound output");
                for output in outputs {
                    let label = if output.default {
                        format!("{}  (current)", output.name)
                    } else {
                        output.name
                    };
                    action_row(
                        &mut entries,
                        &mut actions,
                        &label,
                        Action::VolumeOutput(output.id),
                    );
                }
                separator(&mut entries, &mut actions);
            }
        }
        "keepawake" => {
            let st = crate::keepawake::status();
            entries.push(MenuEntry {
                label: crate::keepawake::describe(st).into(),
                kind: 1,
            });
            actions.push(None);
            if st.active {
                action_row(
                    &mut entries,
                    &mut actions,
                    "Turn off now",
                    Action::KeepAwakeOff,
                );
            }
            separator(&mut entries, &mut actions);
            let screen = if st.screen {
                "Keep screen on  (current)"
            } else {
                "Keep screen on"
            };
            let system = if !st.screen {
                "Keep system awake only  (current)"
            } else {
                "Keep system awake only"
            };
            action_row(&mut entries, &mut actions, screen, Action::KeepAwakeScreen(true));
            action_row(&mut entries, &mut actions, system, Action::KeepAwakeScreen(false));
            separator(&mut entries, &mut actions);
            let label = if st.limit.is_none() {
                "Until I turn it off  (current)"
            } else {
                "Until I turn it off"
            };
            action_row(
                &mut entries,
                &mut actions,
                label,
                Action::KeepAwakeLimit(None),
            );
            for (secs, name) in crate::keepawake::LIMITS {
                let label = if st.limit == Some(*secs) {
                    format!("{name}  (current)")
                } else {
                    name.to_string()
                };
                action_row(
                    &mut entries,
                    &mut actions,
                    &label,
                    Action::KeepAwakeLimit(Some(*secs)),
                );
            }
            separator(&mut entries, &mut actions);
        }
        "clipboard" => {
            let paused = crate::modules::clipboard::paused();
            action_row(
                &mut entries,
                &mut actions,
                if paused {
                    "Resume recording"
                } else {
                    "Pause recording"
                },
                Action::ClipboardPauseOnly,
            );
            separator(&mut entries, &mut actions);
        }
        _ => {}
    }
    action_row(
        &mut entries,
        &mut actions,
        &format!("{title} settings..."),
        Action::ModuleSettings(kind.to_string()),
    );
    MENU_BAR.with(|b| b.set(crate::active_bar()));
    let scale = dpi() as f32 / 96.0;
    let width = (WIDTH_LOGICAL as f32 * scale) as i32;
    let height = ((entries.len() as i32 * ROW_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;
    ACTIONS.with(|a| *a.borrow_mut() = actions);
    ALT_ACTIONS.with(|a| a.borrow_mut().clear());
    REMOVE_ACTIONS.with(|a| a.borrow_mut().clear());
    crate::popup::show_menu(entries, width, height);
}

/// Show the keyboard menu at the cursor: every installed layout by name,
/// with the one the foreground window uses marked, then the settings page.
pub fn show_keyboard() {
    let current = crate::modules::keyboard::current_handle();
    let layouts = crate::modules::keyboard::layouts();
    let mut entries = vec![
        MenuEntry {
            label: "Keyboard layout".into(),
            kind: 1,
        },
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
    ];
    let mut actions: Vec<Option<Action>> = vec![None, None];
    for (hkl, name) in layouts {
        let label = if hkl == current {
            format!("{name}  (current)")
        } else {
            name
        };
        action_row(
            &mut entries,
            &mut actions,
            &label,
            Action::KeyboardLayout(hkl),
        );
    }
    separator(&mut entries, &mut actions);
    action_row(
        &mut entries,
        &mut actions,
        "Keyboard settings...",
        Action::ModuleSettings("keyboard".into()),
    );
    MENU_BAR.with(|b| b.set(crate::active_bar()));
    let scale = dpi() as f32 / 96.0;
    let width = (WIDTH_LOGICAL as f32 * scale) as i32;
    let height = ((entries.len() as i32 * ROW_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;
    ACTIONS.with(|a| *a.borrow_mut() = actions);
    ALT_ACTIONS.with(|a| a.borrow_mut().clear());
    REMOVE_ACTIONS.with(|a| a.borrow_mut().clear());
    crate::popup::show_menu(entries, width, height);
}

/// The rows of the clipboard menu, the action lists and its size.
struct ClipboardMenu {
    entries: Vec<MenuEntry>,
    actions: Vec<Option<Action>>,
    alt: Vec<Option<Action>>,
    remove: Vec<Option<Action>>,
    width: i32,
    height: i32,
}

/// Build the rows, actions and size of the clipboard menu.
fn clipboard_menu() -> ClipboardMenu {
    let (pinned, recent) = crate::modules::clipboard::items();
    let any_items = !pinned.is_empty() || !recent.is_empty();
    let paused = crate::modules::clipboard::paused();
    let mut entries = vec![
        MenuEntry {
            label: (if paused {
                "Clipboard (paused)"
            } else {
                "Clipboard"
            })
            .into(),
            kind: 1,
        },
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
        MenuEntry {
            label: (if paused {
                "Resume recording"
            } else {
                "Pause recording"
            })
            .into(),
            kind: 5,
        },
        MenuEntry {
            label: "Browser add-ons copy passwords without a privacy marker.".into(),
            kind: 6,
        },
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
    ];
    let mut actions: Vec<Option<Action>> =
        vec![None, None, Some(Action::ClipboardPause), None, None];
    let mut alt: Vec<Option<Action>> = vec![None, None, None, None, None];
    let mut remove: Vec<Option<Action>> = vec![None, None, None, None, None];
    if pinned.is_empty() && recent.is_empty() {
        entries.push(MenuEntry {
            label: "No copied items yet".into(),
            kind: 1,
        });
        actions.push(None);
        alt.push(None);
        remove.push(None);
    }
    if !pinned.is_empty() {
        entries.push(MenuEntry {
            label: "Pinned".into(),
            kind: 1,
        });
        actions.push(None);
        alt.push(None);
        remove.push(None);
        for item in pinned {
            entries.push(MenuEntry {
                label: crate::modules::clipboard::snippet(&item).into(),
                kind: 3,
            });
            actions.push(Some(Action::ClipboardCopy(item.clone())));
            alt.push(Some(Action::ClipboardUnpin(item.clone())));
            remove.push(Some(Action::ClipboardRemove(item)));
        }
    }
    if !recent.is_empty() {
        entries.push(MenuEntry {
            label: "Recent".into(),
            kind: 1,
        });
        actions.push(None);
        alt.push(None);
        remove.push(None);
        for item in recent {
            entries.push(MenuEntry {
                label: crate::modules::clipboard::snippet(&item).into(),
                kind: 4,
            });
            actions.push(Some(Action::ClipboardCopy(item.clone())));
            alt.push(Some(Action::ClipboardPin(item.clone())));
            remove.push(Some(Action::ClipboardRemove(item)));
        }
    }
    if any_items {
        entries.push(MenuEntry {
            label: "Clear all".into(),
            kind: 0,
        });
        actions.push(Some(Action::ClipboardClear));
        alt.push(None);
        remove.push(None);
    }
    entries.push(MenuEntry {
        label: "".into(),
        kind: 2,
    });
    entries.push(MenuEntry {
        label: "Clipboard settings...".into(),
        kind: 0,
    });
    actions.push(None);
    actions.push(Some(Action::ModuleSettings("clipboard".into())));
    alt.push(None);
    alt.push(None);
    remove.push(None);
    remove.push(None);
    let scale = dpi() as f32 / 96.0;
    let width = (WIDTH_LOGICAL as f32 * scale) as i32;
    let height = ((entries.len() as i32 * ROW_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;
    ClipboardMenu {
        entries,
        actions,
        alt,
        remove,
        width,
        height,
    }
}

/// Show the clipboard menu at the cursor: pinned items first, then the recent
/// items. A click on a row copies it; the buttons at the right pin or unpin
/// the item and remove it from the list.
pub fn show_clipboard() {
    let menu = clipboard_menu();
    MENU_BAR.with(|b| b.set(crate::active_bar()));
    ACTIONS.with(|a| *a.borrow_mut() = menu.actions);
    ALT_ACTIONS.with(|a| *a.borrow_mut() = menu.alt);
    REMOVE_ACTIONS.with(|a| *a.borrow_mut() = menu.remove);
    crate::popup::show_menu(menu.entries, menu.width, menu.height);
}

/// Show the clipboard menu again in its own place after a pin, unpin or
/// remove, so it stays next to the bar button.
fn refresh_clipboard() {
    let menu = clipboard_menu();
    ACTIONS.with(|a| *a.borrow_mut() = menu.actions);
    ALT_ACTIONS.with(|a| *a.borrow_mut() = menu.alt);
    REMOVE_ACTIONS.with(|a| *a.borrow_mut() = menu.remove);
    crate::popup::refresh_menu(menu.entries, menu.width, menu.height);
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
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
        MenuEntry {
            label: "Recycle bin settings...".into(),
            kind: 0,
        },
    ];
    let actions = vec![
        None,
        None,
        Some(Action::RecycleOpen),
        Some(Action::RecycleEmpty),
        None,
        Some(Action::ModuleSettings("recycle".into())),
    ];
    MENU_BAR.with(|b| b.set(crate::active_bar()));

    let scale = dpi() as f32 / 96.0;
    let width = (WIDTH_LOGICAL as f32 * scale) as i32;
    let height = ((entries.len() as i32 * ROW_LOGICAL + PAD_LOGICAL) as f32 * scale) as i32;
    ACTIONS.with(|a| *a.borrow_mut() = actions);
    crate::popup::show_menu(entries, width, height);
}

/// Show the menu of the virtual pet at the cursor: its name, its mood and its
/// actions, then its settings page.
pub fn show_pet() {
    let cfg = crate::config::file_config();
    let name = cfg.pet.name.clone();
    let mood = crate::modules::pet::mood();
    let message = crate::modules::pet::message();
    // While the pet sleeps the action rows are dimmed and do nothing.
    let asleep = crate::modules::pet::asleep();
    let act_kind = if asleep { 7 } else { 0 };
    let mut entries = vec![
        MenuEntry {
            label: name.into(),
            kind: 1,
        },
        MenuEntry {
            label: format!("{mood} · {message}").into(),
            kind: 1,
        },
        MenuEntry {
            label: "".into(),
            kind: 2,
        },
        MenuEntry {
            label: "Pet".into(),
            kind: act_kind,
        },
        MenuEntry {
            label: "Feed a treat".into(),
            kind: act_kind,
        },
        MenuEntry {
            label: "Play with a toy".into(),
            kind: act_kind,
        },
        MenuEntry {
            label: "Do a trick".into(),
            kind: act_kind,
        },
    ];
    let mut actions = vec![
        None,
        None,
        None,
        if asleep { None } else { Some(Action::PetPet) },
        if asleep { None } else { Some(Action::PetFeed) },
        if asleep { None } else { Some(Action::PetPlay) },
        if asleep { None } else { Some(Action::PetTrick) },
    ];
    // A nap only matters in the needs game, where sleep brings energy back.
    // While the pet sleeps the row wakes it early instead.
    if cfg.pet.needs {
        entries.push(MenuEntry {
            label: if asleep { "Wake up" } else { "Take a nap" }.into(),
            kind: 0,
        });
        actions.push(Some(Action::PetNap));
    }
    entries.push(MenuEntry {
        label: "".into(),
        kind: 2,
    });
    actions.push(None);
    entries.push(MenuEntry {
        label: "Pet settings...".into(),
        kind: 0,
    });
    actions.push(Some(Action::PetSettings));
    // With the needs game on, two lines sit under the mood: the meters and
    // the level.
    let status = crate::modules::pet::status();
    if !status.is_empty() {
        let at = 3;
        for (i, line) in status.iter().enumerate() {
            entries.insert(
                at + i,
                MenuEntry {
                    label: line.clone().into(),
                    kind: 1,
                },
            );
            actions.insert(at + i, None);
        }
        entries.insert(
            at + status.len(),
            MenuEntry {
                label: "".into(),
                kind: 2,
            },
        );
        actions.insert(at + status.len(), None);
    }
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
