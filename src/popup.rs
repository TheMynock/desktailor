//! The launcher popup and the right-click menu: two small topmost windows
//! above the bar.
//!
//! The panel window spans the whole screen edge, so anything drawn inside it is
//! as long as the bar. A separate window is the only way to get a small start
//! menu. It draws with the same software renderer as the panel, and it closes
//! when the pointer leaves it (it never takes focus).
//!
//! The menu has its own window too, so it can open at the cursor without
//! changing the app list behind it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, ShellExecuteW,
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
    FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::apps;
use crate::config::{
    config_path, BarCfg, Config, Edge, ItemCfg, LauncherLayout, LauncherRect, Mode, ScheduleEntry,
    SizeSpec, TaskbarMode, WallpaperCfg, WallpaperMode, WallpaperMonitorCfg, WallpaperStyle,
    LAUNCHER_CELL,
    LAUNCHER_GRID_COLS, LAUNCHER_GRID_ROWS, LAUNCHER_SECTIONS,
};
use crate::player::FailAction;
use crate::ui::{
    AlertWindow, AppItem, CalendarDay, CalendarWindow, CommandCenterPopup, CursorRow, LauncherPopup,
    LauncherSection, LayoutChoice, MenuEntry, MiniItem, MonitorPopup, MonitorRow, NoteItem, NotesWindow, NoticeItem,
    NotificationsPopup, OutputChoice, PanelMenu, PetWindow, PlayErrorWindow, PlaylistWindow, PopupTheme,
    PreviewPart, ProcRow, SearchHit, SettingsState, SettingsWindow, StopwatchWindow, SystemPopup,
    TaskEntry, TaskManagerWindow,
    TasksPopup, TitlebarItem, ToastWindow, TrackItem, TrayItem, TrayPopup, UpdateWindow,
    VolumePopup, VolumeSessionRow, WallpaperChoice, WeatherDayItem, WeatherHourItem, WeatherPopup,
    WeatherStat, WorldClockItem, ZoneBox,
};

/// Not exported by the windows-crate modules we import.
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_POPUP: usize = 21;
const TIMER_MENU: usize = 22;
/// Checks where the pointer is while a menu is open.
const TIMER_MENU_POLL: usize = 23;
const TIMER_TRAY: usize = 24;
/// Checks where the pointer is while the hidden icons are open.
const TIMER_TRAY_POLL: usize = 25;
const TIMER_SYSTEM: usize = 26;
/// Checks where the pointer is while the system panel is open.
const TIMER_SYSTEM_POLL: usize = 27;
const TIMER_CC: usize = 52;
/// Checks where the pointer is and refreshes the readings while the command
/// center is open.
const TIMER_CC_POLL: usize = 53;
const TIMER_TASKMGR: usize = 54;
/// Pulls the newest process sample into the task manager window while it is
/// open.
const TIMER_TASKMGR_TICK: usize = 55;
const TIMER_TASKS: usize = 28;
/// Checks where the pointer is while the task overflow list is open.
const TIMER_TASKS_POLL: usize = 29;
const TIMER_SETTINGS: usize = 30;
const TIMER_WEATHER: usize = 31;
/// Checks where the pointer is while the weather panel is open.
const TIMER_WEATHER_POLL: usize = 32;
const TIMER_PLAYLIST: usize = 33;
/// One-shot timer that scrolls the list to the playing song after it shows.
const TIMER_PLAYLIST_SCROLL: usize = 34;
const TIMER_PLAY_ERROR: usize = 43;
const TIMER_UPDATE: usize = 44;
/// Checks for a downloaded update that waits for a restart.
const TIMER_UPDATE_POLL: usize = 45;
const TIMER_ALERT: usize = 46;
const TIMER_QUEUE_DRAW: usize = 47;
const TIMER_CALENDAR: usize = 35;
const TIMER_NOTES: usize = 40;
const TIMER_STOPWATCH: usize = 41;
const TIMER_PET: usize = 50;
/// Refreshes the pet panel's meters while it is open, so a nap shows its
/// energy coming back.
const TIMER_PET_TICK: usize = 51;
/// Updates the stopwatch window while it runs.
const TIMER_STOPWATCH_TICK: usize = 42;
const TIMER_TOAST: usize = 48;
/// Closes a toast that nobody answered.
const TIMER_TOAST_HIDE: usize = 49;
const TIMER_NOTIF: usize = 36;
/// Checks where the pointer is while the notification panel is open.
const TIMER_NOTIF_POLL: usize = 37;
const TIMER_MONITOR: usize = 38;
/// Checks where the pointer is while the monitor detail panel is open.
const TIMER_MONITOR_POLL: usize = 39;
const TIMER_VOLUME: usize = 56;
/// Checks where the pointer is and refreshes the sliders while the volume
/// panel is open.
const TIMER_VOLUME_POLL: usize = 57;
/// How often the volume panel reads the volume and the apps again, in ms.
const VOLUME_POLL_MS: u32 = 400;
/// The volume panel, logical pixels. The item positions are worked out here
/// and VolumePopup in panel.slint draws them.
const VOLUME_W: i32 = 300;
/// Space from the top of the window to the first app row.
const VOLUME_APPS_TOP: i32 = 90;
/// Height of one app row and the gap below it.
const VOLUME_ROW: i32 = 46;
const VOLUME_GAP: i32 = 4;
/// Height of the "No apps are playing sound" line.
const VOLUME_EMPTY: i32 = 30;
const VOLUME_PAD: i32 = 10;
/// The monitor detail panel, logical pixels. The item positions are worked
/// out here and MonitorPopup in panel.slint draws them.
const MONITOR_W: i32 = 320;
/// Space from the top of the window to the first heading.
const MONITOR_TOP: i32 = 34;
/// Height of a group heading, including its gap above the first row.
const MONITOR_HEADING: i32 = 22;
/// Height of one reading card and the gap below it.
const MONITOR_ROW: i32 = 28;
const MONITOR_GAP: i32 = 4;
/// Height of the "Per-core CPU" heading, including its gap above the grid.
const MONITOR_CORE_HEAD: i32 = 24;
/// Height of one core card and the gap between two lines of cores.
const MONITOR_CORE_ROW: i32 = 32;
const MONITOR_CORE_GAP: i32 = 4;
/// Core cards to a line. Must match MonitorPopup in panel.slint.
const MONITOR_CORE_COLS: usize = 4;
const MONITOR_PAD: i32 = 10;
/// Height of the Task Manager button along the bottom.
const MONITOR_BUTTON: i32 = 40;
/// The notification panel, logical pixels. Must match NotificationsPopup in
/// panel.slint.
const NOTIF_W: i32 = 300;
const NOTIF_ROW: i32 = 60;
/// The height of one open notification row, logical pixels.
const NOTIF_EXPANDED: i32 = 160;
const NOTIF_MAX_ROWS: usize = 8;
/// The calendar window, logical pixels. Must match CalendarWindow in
/// panel.slint.
const CALENDAR_W: i32 = 360;
const CALENDAR_H: i32 = 610;
/// The width of the world clock column beside the month. Must match the
/// `world-w` property of CalendarWindow in ui/panel.slint.
const WORLD_W: i32 = 200;
/// The notes window, logical pixels. Must match NotesWindow in panel.slint.
const NOTES_W: i32 = 380;
const NOTES_H: i32 = 340;
/// The task manager window, logical pixels.
const TM_W: i32 = 760;
const TM_H: i32 = 572;
/// The pet panel, logical pixels. Must match PetWindow in panel.slint.
const PET_W: i32 = 296;
const PET_H: i32 = 252;
/// The toast for a finished timer or alarm, logical pixels. Must match
/// ToastWindow in panel.slint.
const TOAST_W: i32 = 330;
const TOAST_H: i32 = 104;
/// How long a toast stays when nobody clicks it, milliseconds.
const TOAST_SHOW_MS: u32 = 12_000;
// Window sizes and layout steps, generated from ui/window_sizes.slint.
include!(concat!(env!("OUT_DIR"), "/window_sizes.rs"));
/// Size of the cover pictures in the playlist window, device pixels.
const PLAYLIST_COVER_PX: u32 = 192;
/// How many rows the task overflow list shows.
const TASKS_MAX_ROWS: usize = 16;
/// Size of the chevron at the end of a full task list, logical pixels. Same as
/// MORE_W in src/modules/tasks.rs.
const MORE_SPOT: i32 = 26;
/// How often that check runs, in milliseconds.
const TRAY_POLL_MS: u32 = 100;
/// Size of the chevron on the bar, logical pixels. Same as MORE in
/// src/modules/tray.rs.
const TRAY_CHEVRON: i32 = 22;
/// How often that check runs, in milliseconds.
const MENU_POLL_MS: u32 = 100;
/// Slack around the menu, device pixels: a small overshoot with the mouse does
/// not close it.
const MENU_MARGIN: i32 = 10;
/// How many checks in a row the pointer must be away before the menu closes.
const MENU_GRACE: u8 = 2;

const TRANSPARENT: PremultipliedRgbaColor = PremultipliedRgbaColor {
    red: 0,
    green: 0,
    blue: 0,
    alpha: 0,
};

/// One Win32 window and the Slint surface that draws into it.
struct Surface {
    hwnd: HWND,
    window: Rc<MinimalSoftwareWindow>,
    size: Cell<(i32, i32)>,
    /// Slint's output (RGBA, premultiplied).
    buffer: RefCell<Vec<PremultipliedRgbaColor>>,
    /// Same pixels in Windows' BGRA order, ready to blit.
    dib: RefCell<Vec<u32>>,
    /// The window's wake-up timer id.
    timer: usize,
}

/// The app list window.
struct Popup {
    surface: Surface,
    ui: LauncherPopup,
    /// The window that had focus when the list opened; it gets focus back
    /// when the list closes.
    previous: Cell<isize>,
    /// The list has the keyboard, so the search box is in use. While it does,
    /// a shrinking list must not close itself under the pointer.
    focused: Cell<bool>,
    /// The bar whose launcher opened the list. Its pins and categories are the
    /// ones a right-click menu changes, whatever bar pumped last.
    bar: Cell<usize>,
}

/// The right-click menu window.
struct Menu {
    surface: Surface,
    ui: PanelMenu,
    /// Checks in a row with the pointer away from the menu.
    outside: Cell<u8>,
    /// The bar whose module opened it, so its actions reach that bar.
    bar: Cell<usize>,
}

/// The window with the hidden tray icons.
struct TrayOverflow {
    surface: Surface,
    ui: TrayPopup,
    /// Checks in a row with the pointer away from the icons.
    outside: Cell<u8>,
    /// The icon whose button went down, and where: (index, x, y).
    press: Cell<Option<(usize, i32, i32)>>,
    /// The same for the right button.
    press_right: Cell<Option<(usize, i32, i32)>>,
    /// The bar whose module opened it.
    bar: Cell<usize>,
    /// The last left click: (time, index), to spot a double click.
    last_click: Cell<(u32, usize)>,
    /// The chevron on the bar. The pointer may rest there without closing the
    /// icons, because that is where it was when they opened.
    keep: Cell<RECT>,
}

/// The system panel under the gear.
struct SystemPanel {
    surface: Surface,
    /// The bar whose gear opened the panel. The settings window opens beside
    /// that bar, not beside the first one.
    bar: Cell<usize>,
    /// Kept alive: the window draws this component. The bar's settings window
    /// will wire its own callbacks through it.
    _ui: SystemPopup,
    /// Checks in a row with the pointer away from the panel.
    outside: Cell<u8>,
    /// The gear on the bar. The pointer rests there just after the panel opens.
    keep: Cell<RECT>,
}

/// The command center panel under the gear: Wi-Fi, Bluetooth, the volume
/// slider and the buttons for the settings windows and power.
struct CommandCenterPanel {
    surface: Surface,
    ui: CommandCenterPopup,
    /// The bar whose gear opened the panel. The settings window opens beside
    /// that bar.
    bar: Cell<usize>,
    /// Checks in a row with the pointer away from the panel.
    outside: Cell<u8>,
    /// The gear on the bar. The pointer rests there just after the panel opens.
    keep: Cell<RECT>,
    /// The panel's old screen area after a resize, so a shrink does not close
    /// the panel while the pointer stays where the old panel was.
    stay: Cell<RECT>,
    /// Where the gear starts along the bar, in device pixels, and the scale
    /// the panel opened at. The panel is placed again when the power actions
    /// open.
    anchor: Cell<i32>,
    dpi: Cell<i32>,
    /// True while the power actions show.
    power_open: Cell<bool>,
    /// True while the panel asks before it empties the Recycle Bin.
    empty_open: Cell<bool>,
    /// True while the layout list shows below the buttons.
    layouts_open: Cell<bool>,
    /// Poll ticks since the radios were read last.
    ticks: Cell<u32>,
    /// The radio state version shown now.
    radio_seen: Cell<u64>,
    /// True while the sound output list shows below the output button.
    outputs_open: Cell<bool>,
    /// The sound outputs read last.
    outputs: RefCell<Vec<crate::volume::Output>>,
    /// The media snapshot version shown in the panel.
    media_seen: Cell<u64>,
    /// The cover of the Windows media session's song.
    media_cover: RefCell<crate::modules::media::RemoteCover>,
    /// The song position shown last, and when it was read.
    media_pos: Cell<f64>,
    media_pos_at: Cell<std::time::Instant>,
    /// The song position the Windows media session last reported.
    media_view_pos: Cell<f64>,
    /// When the position slider last asked the session to move.
    media_hold: Cell<Option<std::time::Instant>>,
    /// The brightness state version shown in the panel.
    brightness_seen: Cell<u64>,
}

/// The settings window: a normal window with a title bar, so it can be moved
/// and closed like any other program's window.
struct Settings {
    surface: Surface,
    ui: SettingsWindow,
    /// The module block whose tooltip is waiting or up, or -1.
    tip: Cell<i32>,
}

/// The playlist window of the bar's own music player.
struct PlaylistPanel {
    surface: Surface,
    ui: PlaylistWindow,
    /// True while a button is held, so a drag draws at once.
    dragging: Cell<bool>,
    /// The rows last put into the window's list model.
    rows: RefCell<Vec<TrackItem>>,
    /// For each song in the playlist, its row in the window.
    row_of_track: RefCell<Vec<usize>>,
    /// The list model of the window.
    model: RefCell<Option<Rc<slint::VecModel<TrackItem>>>>,
    /// The playlist list version that `rows` was made from.
    list_version: Cell<Option<u64>>,
    /// The song that `rows` marks as active.
    synced_current: Cell<Option<usize>>,
    /// The search text, as typed in the window.
    filter: RefCell<String>,
    /// The search text that `rows` was made with.
    synced_filter: RefCell<String>,
    /// A scroll to the active row waits for the window to lay out.
    scroll_pending: Cell<bool>,
    /// The cover of the current song, read on a worker thread.
    cover: RefCell<crate::modules::media::CoverLoader>,
}

/// The error dialog of the music player.
struct PlayErrorPanel {
    surface: Surface,
    ui: PlayErrorWindow,
    /// The failure the window shows now.
    shown: Cell<u64>,
}

/// The dialog that asks to restart when a new version is ready.
struct UpdatePanel {
    surface: Surface,
    ui: UpdateWindow,
    /// True after "Restart later", so the dialog stays away this run.
    dismissed: Cell<bool>,
    /// The version the window shows now.
    shown: RefCell<String>,
}

/// The dialog that reads an active weather alert.
struct AlertPanel {
    surface: Surface,
    ui: AlertWindow,
    /// True while a button is held, so a drag draws at once.
    dragging: Cell<bool>,
}

/// The notification panel beside the bell.
struct NotificationsPanel {
    surface: Surface,
    ui: NotificationsPopup,
    /// The bar whose bell opened the panel. The panel stays beside that bell
    /// when its rows change, also when another bar made the change.
    bar: Cell<usize>,
    /// Checks in a row with the pointer away from the panel.
    outside: Cell<u8>,
    /// The bell on the bar. The pointer rests there just after opening.
    keep: Cell<RECT>,
    /// Where the bell starts, in device pixels along the bar.
    anchor: Cell<i32>,
    dpi: Cell<i32>,
    /// The notification list revision the panel shows.
    seen: Cell<u64>,
    /// The Windows IDs of the rows shown now, in the same order.
    ids: RefCell<Vec<u32>>,
    /// The panel's old screen area after it changes size, so a click that
    /// changes the list does not also count as the pointer leaving the panel.
    stay: Cell<RECT>,
    /// The row that is open to show all its text, or -1.
    expanded: Cell<i32>,
}

/// The calendar window: the month, holidays and reminders.
struct CalendarPanel {
    surface: Surface,
    ui: CalendarWindow,
    /// The month on screen.
    year: Cell<i32>,
    month: Cell<u32>,
    /// The day the reminder list belongs to.
    selected: Cell<(i32, u32, u32)>,
    /// Every saved reminder.
    reminders: RefCell<Vec<(String, String)>>,
    /// Every saved alarm.
    alarms: RefCell<Vec<crate::calendar::Alarm>>,
}

/// The notes window: the note list and the text box of the current note.
struct NotesPanel {
    surface: Surface,
    ui: NotesWindow,
}

/// The task manager window: the process list, its search and sort, and the
/// sampler thread while the window is open.
struct TaskManagerPanel {
    surface: Surface,
    ui: TaskManagerWindow,
    /// The process sampler while the window is open.
    sampler: RefCell<Option<crate::processes::Sampler>>,
    /// Every process in the newest sample.
    procs: RefCell<Vec<crate::processes::ProcInfo>>,
    /// The samples' serial number shown now.
    serial: Cell<u64>,
    /// The rows now shown, after the search filter and the sort.
    rows: RefCell<Vec<crate::processes::ProcInfo>>,
    /// The rows last put into the window's model.
    shown: RefCell<Vec<ProcRow>>,
    /// The model of the window's list, kept so a refresh can change rows in
    /// place and the list keeps its scroll place.
    model: RefCell<Option<Rc<slint::VecModel<ProcRow>>>>,
    /// The search text, as typed in the window.
    filter: RefCell<String>,
    /// Sort column (0 name, 1 PID, 2 CPU, 3 memory) and descending order.
    sort: Cell<(u8, bool)>,
    /// The PID of the selected row, kept across list refreshes.
    selected_pid: Cell<Option<u32>>,
    /// A process that waits for a second End task click.
    pending_end: Cell<Option<u32>>,
    /// Where the window was when it last closed, in screen pixels.
    last_pos: Cell<Option<(i32, i32)>>,
}

/// The pet panel, in game mode: the pet, its meters and the buttons.
struct PetPanel {
    surface: Surface,
    ui: PetWindow,
    /// When the panel pet blinks next, and until when its eyes stay shut.
    blink_at: Cell<std::time::Instant>,
    blink_until: Cell<Option<std::time::Instant>>,
    /// How many blinks have run; spreads the gaps out, as on the bar.
    blinks: Cell<u32>,
}

/// The stopwatch and timer window.
struct StopwatchPanel {
    surface: Surface,
    ui: StopwatchWindow,
    /// Stopwatch: time kept before the current run started, and when it began.
    sw_base: Cell<u64>,
    sw_started: Cell<Option<std::time::Instant>>,
    sw_running: Cell<bool>,
    /// Timer: milliseconds left, and when it ends while running.
    timer_left: Cell<u64>,
    timer_end: Cell<Option<std::time::Instant>>,
    timer_running: Cell<bool>,
    /// The stopwatch laps: the time on the clock at each lap.
    sw_laps: RefCell<Vec<u64>>,
    /// The lap rows the window shows now.
    laps_shown: RefCell<Vec<String>>,
}

/// The toast for a finished timer or alarm: a small window in the corner that
/// takes no focus and closes by itself.
struct ToastPanel {
    surface: Surface,
    ui: ToastWindow,
    /// The alarm label the Snooze button snoozes, when the toast is for an alarm.
    snooze_label: RefCell<Option<String>>,
}

/// The weather panel under the weather module.
struct WeatherPanel {
    surface: Surface,
    ui: WeatherPopup,
    /// Checks in a row with the pointer away from the panel.
    outside: Cell<u8>,
    /// The module on the bar, where the pointer rests just after it opens.
    keep: Cell<RECT>,
    /// The alerts of the report the panel shows now.
    alerts: RefCell<Vec<crate::weather::AlertView>>,
}

/// The system monitor detail panel under the monitor module.
struct MonitorPanel {
    surface: Surface,
    ui: MonitorPopup,
    /// Checks in a row with the pointer away from the panel.
    outside: Cell<u8>,
    /// The module on the bar, where the pointer rests just after it opens.
    keep: Cell<RECT>,
    /// The bar whose monitor opened the panel. Only that bar's readings
    /// update the open panel; the other bars have their own monitor parts.
    bar: Cell<usize>,
    /// Where the module starts along the bar, in device pixels, and the scale
    /// it opened at, so the panel can be placed again when its size changes.
    anchor: Cell<i32>,
    dpi: Cell<i32>,
}

/// The volume panel under the volume module: the output volume and one slider
/// for each app that plays sound.
struct VolumePanel {
    surface: Surface,
    ui: VolumePopup,
    /// Checks in a row with the pointer away from the panel.
    outside: Cell<u8>,
    /// The module on the bar, where the pointer rests just after it opens.
    keep: Cell<RECT>,
    /// The bar whose volume module opened the panel.
    bar: Cell<usize>,
    /// Where the module starts along the bar, in device pixels, and the scale
    /// it opened at, so the panel can be placed again when its size changes.
    anchor: Cell<i32>,
    dpi: Cell<i32>,
    /// The app rows the panel shows now.
    rows: RefCell<Vec<VolumeSessionRow>>,
    /// The list model of the app rows, kept so a refresh changes rows in place
    /// and a slider being dragged keeps its drag.
    model: RefCell<Option<Rc<slint::VecModel<VolumeSessionRow>>>>,
}

/// The window with the task buttons that did not fit on the bar.
struct TasksPanel {
    surface: Surface,
    ui: TasksPopup,
    /// Checks in a row with the pointer away from the list.
    outside: Cell<u8>,
    /// The chevron on the bar, where the list opens from.
    keep: Cell<RECT>,
}

/// What the user did with a hidden icon.
#[derive(Clone, Copy)]
pub enum TrayAct {
    /// Left click: the program shows its window.
    Click,
    /// Two quick left clicks: some programs only open on this one.
    Double,
    /// Right click: the program shows its own menu.
    Right,
    /// The icon was dragged out: put it back on the bar.
    Restore,
}

/// What the popup does with an icon: `(index, what happened)`.
#[derive(Clone)]
pub struct TrayAction(pub Rc<dyn Fn(usize, TrayAct)>);

/// A click on a task button, reported by its index.
type IndexFn = Rc<dyn Fn(usize)>;

thread_local! {
    static POPUP: RefCell<Option<Rc<Popup>>> = const { RefCell::new(None) };
    static MENU: RefCell<Option<Rc<Menu>>> = const { RefCell::new(None) };
    static TRAY: RefCell<Option<Rc<TrayOverflow>>> = const { RefCell::new(None) };
    static SYSTEM: RefCell<Option<Rc<SystemPanel>>> = const { RefCell::new(None) };
    static COMMAND: RefCell<Option<Rc<CommandCenterPanel>>> = const { RefCell::new(None) };
    static TASKS: RefCell<Option<Rc<TasksPanel>>> = const { RefCell::new(None) };
    static WEATHER: RefCell<Option<Rc<WeatherPanel>>> = const { RefCell::new(None) };
    static PLAYLIST: RefCell<Option<Rc<PlaylistPanel>>> = const { RefCell::new(None) };
    static PLAY_ERROR: RefCell<Option<Rc<PlayErrorPanel>>> = const { RefCell::new(None) };
    static UPDATE: RefCell<Option<Rc<UpdatePanel>>> = const { RefCell::new(None) };
    static ALERT: RefCell<Option<Rc<AlertPanel>>> = const { RefCell::new(None) };
    static CALENDAR: RefCell<Option<Rc<CalendarPanel>>> = const { RefCell::new(None) };
    /// Refreshes the world clock times while the calendar is open.
    static CALENDAR_TICK: RefCell<slint::Timer> = RefCell::new(slint::Timer::default());
    static NOTES: RefCell<Option<Rc<NotesPanel>>> = const { RefCell::new(None) };
    static TASK_MGR: RefCell<Option<Rc<TaskManagerPanel>>> = const { RefCell::new(None) };
    static PETPANEL: RefCell<Option<Rc<PetPanel>>> = const { RefCell::new(None) };
    static STOPWATCH: RefCell<Option<Rc<StopwatchPanel>>> = const { RefCell::new(None) };
    static TOAST: RefCell<Option<Rc<ToastPanel>>> = const { RefCell::new(None) };
    static NOTIFICATIONS: RefCell<Option<Rc<NotificationsPanel>>> = const { RefCell::new(None) };
    static MONITOR: RefCell<Option<Rc<MonitorPanel>>> = const { RefCell::new(None) };
    static VOLUME_PANEL: RefCell<Option<Rc<VolumePanel>>> = const { RefCell::new(None) };
    static SETTINGS: RefCell<Option<Rc<Settings>>> = const { RefCell::new(None) };
    /// The screen the Drop areas page shows, and the area it has selected.
    static ZONE_SCREEN: Cell<usize> = const { Cell::new(0) };
    static ZONE_SELECTED: Cell<i32> = const { Cell::new(-1) };
    static TRAY_ACTION: RefCell<Option<TrayAction>> = const { RefCell::new(None) };
    static TASKS_ACTION: RefCell<Option<IndexFn>> = RefCell::new(None);
    static TASKS_CONTEXT: RefCell<Option<IndexFn>> = RefCell::new(None);
    static TASKS_CLOSE: RefCell<Option<IndexFn>> = RefCell::new(None);
    /// Every app the launcher has read, loaded once.
    static APP_LIST: RefCell<Option<Vec<apps::App>>> = const { RefCell::new(None) };
    /// The apps the page lists now.
    static APP_ROWS: RefCell<Vec<apps::App>> = const { RefCell::new(Vec::new()) };
    /// The text the app list is filtered by.
    static APP_FILTER: RefCell<String> = const { RefCell::new(String::new()) };
    /// The pinned entries the page shows, in the same order.
    static PINNED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The config keys of the tray rows, in the same order.
    static TRAY_KEYS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The pinned task programs the page shows, in the same order.
    static TASK_PINNED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn current() -> Option<Rc<Popup>> {
    POPUP.with(|p| p.borrow().clone())
}

fn current_menu() -> Option<Rc<Menu>> {
    MENU.with(|m| m.borrow().clone())
}

fn current_tray() -> Option<Rc<TrayOverflow>> {
    TRAY.with(|t| t.borrow().clone())
}

fn current_system() -> Option<Rc<SystemPanel>> {
    SYSTEM.with(|s| s.borrow().clone())
}

fn current_cc() -> Option<Rc<CommandCenterPanel>> {
    COMMAND.with(|c| c.borrow().clone())
}

fn current_tasks() -> Option<Rc<TasksPanel>> {
    TASKS.with(|t| t.borrow().clone())
}

fn current_settings() -> Option<Rc<Settings>> {
    SETTINGS.with(|s| s.borrow().clone())
}

fn current_weather() -> Option<Rc<WeatherPanel>> {
    WEATHER.with(|w| w.borrow().clone())
}

fn current_playlist() -> Option<Rc<PlaylistPanel>> {
    PLAYLIST.with(|p| p.borrow().clone())
}

fn current_play_error() -> Option<Rc<PlayErrorPanel>> {
    PLAY_ERROR.with(|p| p.borrow().clone())
}

fn current_update() -> Option<Rc<UpdatePanel>> {
    UPDATE.with(|p| p.borrow().clone())
}

fn current_alert() -> Option<Rc<AlertPanel>> {
    ALERT.with(|a| a.borrow().clone())
}

fn current_calendar() -> Option<Rc<CalendarPanel>> {
    CALENDAR.with(|c| c.borrow().clone())
}

fn current_notifications() -> Option<Rc<NotificationsPanel>> {
    NOTIFICATIONS.with(|n| n.borrow().clone())
}

fn current_monitor() -> Option<Rc<MonitorPanel>> {
    MONITOR.with(|m| m.borrow().clone())
}

fn current_volume_panel() -> Option<Rc<VolumePanel>> {
    VOLUME_PANEL.with(|v| v.borrow().clone())
}

fn current_notes() -> Option<Rc<NotesPanel>> {
    NOTES.with(|n| n.borrow().clone())
}

fn current_task_manager() -> Option<Rc<TaskManagerPanel>> {
    TASK_MGR.with(|t| t.borrow().clone())
}

fn current_pet_panel() -> Option<Rc<PetPanel>> {
    PETPANEL.with(|p| p.borrow().clone())
}

fn current_stopwatch() -> Option<Rc<StopwatchPanel>> {
    STOPWATCH.with(|s| s.borrow().clone())
}

fn current_toast() -> Option<Rc<ToastPanel>> {
    TOAST.with(|t| t.borrow().clone())
}

/// A panel or window that shares the screen with the others. The launcher and
/// its right-click menu may stay open together; every other panel closes the
/// rest when it opens. The settings window stays open while a panel opens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Launcher,
    Menu,
    Tray,
    System,
    CommandCenter,
    Tasks,
    Weather,
    Playlist,
    Calendar,
    Notifications,
    Monitor,
    Volume,
    Notes,
    Pet,
    Stopwatch,
}

/// Close every panel except the ones in `keep`.
fn close_panels(keep: &[Panel]) {
    let has = |p: Panel| keep.contains(&p);
    if !has(Panel::Launcher) {
        hide();
    }
    if !has(Panel::Menu) {
        hide_menu();
    }
    if !has(Panel::Tray) {
        hide_tray();
    }
    if !has(Panel::System) {
        hide_system();
    }
    if !has(Panel::CommandCenter) {
        hide_cc();
    }
    if !has(Panel::Tasks) {
        hide_tasks();
    }
    if !has(Panel::Weather) {
        hide_weather();
    }
    if !has(Panel::Playlist) {
        hide_playlist();
    }
    if !has(Panel::Calendar) {
        hide_calendar();
    }
    if !has(Panel::Notifications) {
        hide_notifications();
    }
    if !has(Panel::Monitor) {
        hide_monitor();
    }
    if !has(Panel::Volume) {
        hide_volume();
    }
    if !has(Panel::Notes) {
        hide_notes();
    }
    if !has(Panel::Pet) {
        hide_pet_panel();
    }
    if !has(Panel::Stopwatch) {
        hide_stopwatch();
    }
}

/// The popup's position on screen: next to the launcher button, opening away
/// from the bar, and kept inside the primary monitor. `anchor` is where the
/// button starts along the bar's main axis, in device pixels.
fn place(anchor: i32, width: i32, height: i32) -> (i32, i32) {
    let Some(bar) = crate::bar_rect() else {
        return (0, 0);
    };
    place_in(
        bar,
        crate::bar_edge(),
        crate::monitor_rect(),
        anchor,
        width,
        height,
    )
}

/// The placement math on its own, so it can be tested without a window.
fn place_in(bar: RECT, edge: Edge, mon: RECT, anchor: i32, width: i32, height: i32) -> (i32, i32) {
    let (mut x, mut y) = match edge {
        Edge::Bottom => (bar.left + anchor, bar.top - height),
        Edge::Top => (bar.left + anchor, bar.bottom),
        Edge::Left => (bar.right, bar.top + anchor),
        Edge::Right => (bar.left - width, bar.top + anchor),
    };

    // A button near the end of the bar would push the popup off screen; slide
    // the popup back instead of moving it away from the bar.
    if edge.is_horizontal() {
        if x + width > mon.right {
            x = mon.right - width;
        }
    } else if y + height > mon.bottom {
        y = mon.bottom - height;
    }
    x = x.clamp(mon.left, (mon.right - width).max(mon.left));
    y = y.clamp(mon.top, (mon.bottom - height).max(mon.top));
    (x, y)
}

/// The menu's position on screen: at the cursor, opening upward, kept on the
/// monitor.
fn menu_place(width: i32, height: i32) -> (i32, i32) {
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let mon = crate::monitor_rect();
    let mut y = cursor.y - height;
    if y < mon.top {
        y = cursor.y;
    }
    let x = cursor.x.clamp(mon.left, (mon.right - width).max(mon.left));
    let y = y.clamp(mon.top, (mon.bottom - height).max(mon.top));
    (x, y)
}

/// Create a topmost popup window of its own class. A `no_activate` window never
/// takes focus; the app list leaves that off, so its search box can take keys.
fn create_window(
    class: PCWSTR,
    title: PCWSTR,
    proc_: WNDPROC,
    no_activate: bool,
) -> Result<HWND, String> {
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: proc_,
            hInstance: hinstance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        // Layered, so a menu can be as see-through as the bar that opened it
        // (see `set_popup_alpha`). Solid until the bar's look is known.
        let mut ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
        if no_activate {
            ex |= WS_EX_NOACTIVATE;
        }
        let hwnd = CreateWindowExW(
            ex, class, title, WS_POPUP, 0, 0, 10, 10, None, None, hinstance, None,
        )
        .map_err(|e| e.to_string())?;
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        Ok(hwnd)
    }
}

/// Create the windows and the Slint components once, hidden. Must run after the
/// panel window exists. Each component takes its Slint window right after the
/// component is made.
pub fn init() {
    let hwnd = match create_window(
        w!("OfficiumseraPopupWindow"),
        w!("Desktailor Panel"),
        Some(popup_wnd_proc),
        false,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("popup: could not create the window: {e}");
            return;
        }
    };
    let ui = match LauncherPopup::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("popup: could not create the UI: {e}");
            return;
        }
    };
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_POPUP) else {
        crate::warn!("popup: Slint did not create a window");
        return;
    };
    POPUP.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(Popup {
            surface,
            ui,
            previous: Cell::new(0),
            focused: Cell::new(false),
            bar: Cell::new(0),
        }))
    });

    let hwnd = match create_window(
        w!("OfficiumseraMenuWindow"),
        w!("Desktailor Menu"),
        Some(menu_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("menu: could not create the window: {e}");
            return;
        }
    };
    let ui = match PanelMenu::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("menu: could not create the UI: {e}");
            return;
        }
    };
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_MENU) else {
        crate::warn!("menu: Slint did not create a window");
        return;
    };
    MENU.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(Menu {
            surface,
            ui,
            outside: Cell::new(0),
            bar: Cell::new(0),
        }))
    });
    // Connect the menu's click handlers once, for every module that opens one.
    crate::menu::wire();

    let hwnd = match create_window(
        w!("OfficiumseraTrayWindow"),
        w!("Desktailor Tray"),
        Some(tray_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("tray popup: could not create the window: {e}");
            return;
        }
    };
    let ui = match TrayPopup::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("tray popup: could not create the UI: {e}");
            return;
        }
    };
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_TRAY) else {
        crate::warn!("tray popup: Slint did not create a window");
        return;
    };
    TRAY.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(TrayOverflow {
            surface,
            ui,
            outside: Cell::new(0),
            press: Cell::new(None),
            press_right: Cell::new(None),
            bar: Cell::new(0),
            last_click: Cell::new((0, usize::MAX)),
            keep: Cell::new(RECT::default()),
        }))
    });

    // The system panel.
    let hwnd = match create_window(
        w!("OfficiumseraSystemWindow"),
        w!("Desktailor System"),
        Some(system_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("system panel: could not create the window: {e}");
            return;
        }
    };
    let ui = match SystemPopup::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("system panel: could not create the UI: {e}");
            return;
        }
    };
    // Each row does the same thing every time, so it is wired once here. The
    // numbers are the row ids in SystemPopup (ui/panel.slint).
    ui.on_action(|id| match id {
        0 => open_page("ms-settings:network"),
        1 => open_page("ms-settings:bluetooth"),
        2 => power(crate::power::Power::LogOut),
        3 => power(crate::power::Power::Sleep),
        4 => power(crate::power::Power::Restart),
        5 => power(crate::power::Power::ShutDown),
        // The settings window opens beside the bar whose gear this is.
        6 => crate::with_bar(system_bar(), show_settings),
        7 => open_page("ms-settings:printers"),
        8 => open_page("ms-settings:"),
        // The bar's own window closes, and its cleanup puts the taskbar back.
        9 => {
            hide_system();
            crate::shut_down();
        }
        10 => {
            hide_system();
            open_task_manager();
        }
        _ => hide_system(),
    });
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_SYSTEM) else {
        crate::warn!("system panel: Slint did not create a window");
        return;
    };
    SYSTEM.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(SystemPanel {
            surface,
            bar: Cell::new(0),
            _ui: ui,
            outside: Cell::new(0),
            keep: Cell::new(RECT::default()),
        }))
    });

    // The overflow list of the task module.
    let hwnd = match create_window(
        w!("OfficiumseraTasksWindow"),
        w!("Desktailor Tasks"),
        Some(tasks_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("task overflow: could not create the window: {e}");
            return;
        }
    };
    let ui = match TasksPopup::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("task overflow: could not create the UI: {e}");
            return;
        }
    };
    // The task module owns what a click does; it registers that when it starts.
    ui.on_activate(|index| {
        if let Some(f) = TASKS_ACTION.with(|a| a.borrow().clone()) {
            f(index as usize);
        }
    });
    ui.on_context(|index| {
        if let Some(f) = TASKS_CONTEXT.with(|a| a.borrow().clone()) {
            f(index as usize);
        }
    });
    ui.on_close_row(|index| {
        if let Some(f) = TASKS_CLOSE.with(|a| a.borrow().clone()) {
            f(index as usize);
        }
    });
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_TASKS) else {
        crate::warn!("task overflow: Slint did not create a window");
        return;
    };
    TASKS.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(TasksPanel {
            surface,
            ui,
            outside: Cell::new(0),
            keep: Cell::new(RECT::default()),
        }))
    });

    // The settings window is a normal window, not a popup: it has a title bar
    // and the user can move it.
    let hwnd = match create_settings_window() {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("settings: could not create the window: {e}");
            return;
        }
    };
    let ui = match SettingsWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("settings: could not create the UI: {e}");
            return;
        }
    };
    let values = ui.global::<SettingsState>();
    // The new schedule time starts on the next full hour, with the layout in
    // use, on the 12-hour clock.
    let targets = crate::schedule::targets();
    let draft = crate::schedule::default_target()
        .and_then(|d| targets.iter().position(|t| *t == d))
        .unwrap_or(0);
    values.set_schedule_draft(draft as i32);
    values.set_schedule_draft_label(
        targets
            .get(draft)
            .map(|t| t.layout.clone())
            .unwrap_or_default()
            .into(),
    );
    values.set_schedule_hour(crate::schedule::next_hour().0 as i32);
    values.set_schedule_minute(0);
    values.set_schedule_hour_options(strings((1..=12).map(|h| h.to_string())));
    values.set_schedule_minute_options(strings((0..60).map(|m| format!("{m:02}"))));
    values.on_step(|key, delta| step_option(&key, delta));
    values.on_choose(|key, value| choose_option(&key, value));
    values.on_switch_windows_mode(switch_windows_mode);
    values.on_launcher_grid_change(|kind, x, y, w, h| launcher_grid_change(&kind, x, y, w, h));
    values.on_launcher_grid_add(|kind, x, y| launcher_grid_add(&kind, x, y));
    values.on_launcher_grid_remove(|kind| launcher_grid_remove(&kind));
    values.on_launcher_grid_reset(launcher_grid_reset);
    values.on_save_launcher_panel(|name| launcher_panel_save(&name));
    values.on_remove_launcher_panel(launcher_panel_remove);
    values.on_use_launcher_panel(launcher_panel_use);
    values.on_save_launcher_panel_over(launcher_panel_save_over);
    values.on_pick_color(|key| pick_color(&key));
    values.on_restore(restore_defaults);
    values.on_rename(|name| rename_bar(&name));
    values.on_select_bar(select_bar);
    values.on_add_bar(add_bar);
    values.on_remove_bar(remove_bar);
    values.on_layout_drop(|kind, zone, at, from_zone, from_index| {
        layout_drop(&kind, zone, at, from_zone, from_index)
    });
    values.on_open_module(|kind| open_module(&kind));
    values.on_layout_remove(layout_remove);
    values.on_set_spacer_size(set_spacer_size);
    values.on_toggle_pin(toggle_pin);
    values.on_refresh_apps(refresh_apps);
    values.on_unpin_app(unpin_app);
    values.on_filter_apps(|text| filter_apps(&text));
    values.on_toggle_tray(toggle_tray);
    values.on_unpin_task(unpin_task);
    values.on_refresh_lists(refresh_lists);
    values.on_copy_bar(copy_bar_from);
    values.on_scroll_page(scroll_page);
    values.on_hover_module(|text, id, x, y, w, h| show_settings_tip(&text, id, x, y, w, h));
    values.on_unhover_module(unhover_settings_tip);
    values.on_search_changed(|text| search_changed(&text));
    values.on_open_hit(open_search_hit);
    values.on_set_launcher_label(|text| launcher_label(&text));
    values.on_set_titlebar_blacklist(|text| titlebar_blacklist(&text));
    values.on_remove_titlebar_blacklist(remove_titlebar_blacklist);
    values.on_save_titlebar_setup(|name| titlebar_setup_save(&name));
    values.on_remove_titlebar_setup(titlebar_setup_remove);
    values.on_use_titlebar_setup(titlebar_setup_use);
    values.on_save_titlebar_over(titlebar_setup_save_over);
    values.on_reset_titlebar(reset_titlebar);
    values.on_tb_drop(|kind, zone, at, from_zone, from_index| {
        titlebar_layout_drop(&kind, zone, at, from_zone, from_index)
    });
    values.on_tb_remove(titlebar_layout_remove);
    values.on_scroll_side(scroll_side);
    values.on_save_layout(|name| layout_save(&name));
    values.on_save_over(layout_save_over);
    values.on_load_layout(layout_load);
    values.on_remove_layout(layout_file_remove);
    values.on_load_builtin(layout_builtin);
    values.on_set_layout_mode(layout_mode);
    values.on_schedule_add(schedule_add);
    values.on_schedule_remove(schedule_remove);
    values.on_schedule_set_layout(schedule_set_layout);
    values.on_schedule_begin_edit(schedule_begin_edit);
    values.on_schedule_set_time(schedule_set_time);
    values.on_schedule_set_mode(schedule_set_mode);
    values.on_export_pack(export_pack);
    values.on_import_pack(import_pack);
    values.on_export_backup(export_backup);
    values.on_import_backup(import_backup);
    values.on_set_weather_city(|text| weather_city(&text));
    values.on_set_pet_name(|text| pet_name(&text));
    values.on_set_desktops_names(|text| desktops_names(&text));
    values.on_use_weather_location(use_saved_weather_location);
    values.on_forget_weather_location(forget_weather_location);
    values.on_save_weather_location(save_weather_location);
    values.on_set_wallpaper_folder(|text| wallpaper_folder(&text));
    values.on_set_wallpaper_picture_folder(|text| wallpaper_picture_folder(&text));
    values.on_set_wallpaper_include_presets(wallpaper_include_presets);
    values.on_wallpaper_browse_picture_folder(wallpaper_browse_picture_folder);
    values.on_wallpaper_browse_folder(wallpaper_browse_folder);
    values.on_wallpaper_clear_override(wallpaper_clear_override);
    values.on_choose_wallpaper_preset(wallpaper_choose_preset);
    values.on_choose_wallpaper_thumb(wallpaper_choose_thumb);
    values.on_apply_cursor(|name| apply_cursor(&name));
    values.on_refresh_cursors(refresh_cursors);
    values.on_check_updates(check_updates);
    values.on_install_update(install_update);
    values.on_open_log(open_log);
    values.on_copy_system_info(copy_system_info);
    values.on_zone_add(zone_add);
    values.on_zone_remove(zone_remove);
    values.on_zone_change(zone_change);
    values.on_zone_select(zone_select);
    values.on_zone_rename(|name| zone_rename(&name));
    values.on_zone_pick_screen(zone_pick_screen);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_SETTINGS) else {
        crate::warn!("settings: Slint did not create a window");
        return;
    };
    SETTINGS.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(Settings {
            surface,
            ui,
            tip: Cell::new(-1),
        }))
    });

    // The weather panel.
    let hwnd = match create_window(
        w!("OfficiumseraWeatherWindow"),
        w!("Desktailor Weather"),
        Some(weather_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("weather panel: could not create the window: {e}");
            return;
        }
    };
    let ui = match WeatherPopup::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("weather panel: could not create the UI: {e}");
            return;
        }
    };
    ui.on_alert(|| {
        if let Some(w) = current_weather() {
            let alerts = w.alerts.borrow().clone();
            show_weather_alert(&alerts);
        }
    });
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_WEATHER) else {
        crate::warn!("weather panel: Slint did not create a window");
        return;
    };
    WEATHER.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(WeatherPanel {
            surface,
            ui,
            outside: Cell::new(0),
            keep: Cell::new(RECT::default()),
            alerts: RefCell::new(Vec::new()),
        }))
    });

    // The playlist window of the music player is a normal window too.
    let hwnd = match create_playlist_window() {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("playlist: could not create the window: {e}");
            return;
        }
    };
    let ui = match PlaylistWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("playlist: could not create the UI: {e}");
            return;
        }
    };
    ui.on_add_files(|| {
        let owner = current_playlist()
            .map(|p| p.surface.hwnd)
            .unwrap_or_default();
        let paths = pick_paths(owner, false);
        if !paths.is_empty() {
            crate::player::add_paths(&paths);
            playlist_changed();
        }
    });
    ui.on_add_folder(|| {
        let owner = current_playlist()
            .map(|p| p.surface.hwnd)
            .unwrap_or_default();
        let paths = pick_paths(owner, true);
        if !paths.is_empty() {
            crate::player::add_paths(&paths);
            playlist_changed();
        }
    });
    ui.on_clear(|| {
        crate::player::clear();
        playlist_changed();
    });
    ui.on_save(|| {
        let owner = current_playlist()
            .map(|p| p.surface.hwnd)
            .unwrap_or_default();
        let Some(path) = pick_save_path(owner) else {
            return;
        };
        if let Err(e) = crate::player::save_m3u(&path) {
            crate::warn!("playlist: cannot save {}: {e}", path.display());
        }
    });
    ui.on_play(|index| {
        crate::player::play_index(index.max(0) as usize);
        playlist_changed();
    });
    ui.on_remove(|index| {
        crate::player::remove_index(index.max(0) as usize);
        playlist_changed();
    });
    ui.on_prev(|| {
        crate::player::prev();
        playlist_changed();
    });
    ui.on_toggle(|| {
        crate::player::toggle();
        playlist_changed();
    });
    ui.on_stop(|| {
        crate::player::stop();
        playlist_changed();
    });
    ui.on_next(|| {
        crate::player::next();
        playlist_changed();
    });
    ui.on_random(|| {
        crate::player::toggle_shuffle();
        playlist_changed();
    });
    ui.on_repeat_all(|| {
        crate::player::toggle_repeat_all();
        playlist_changed();
    });
    ui.on_repeat_one(|| {
        crate::player::toggle_repeat_one();
        playlist_changed();
    });
    ui.on_filter_changed(|text| {
        if let Some(p) = current_playlist() {
            *p.filter.borrow_mut() = text.to_string();
        }
        // The list is rebuilt on the next pump, not inside the text event.
        crate::host::request_pump();
    });
    ui.on_seek(|fraction| {
        crate::player::seek_fraction(fraction);
        if let Some(p) = current_playlist() {
            sync_playlist_now(&p);
        }
    });
    ui.on_hover_control(show_playlist_tip);
    ui.on_unhover_control(crate::tooltip::hide);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_PLAYLIST) else {
        crate::warn!("playlist: Slint did not create a window");
        return;
    };
    PLAYLIST.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(PlaylistPanel {
            surface,
            ui,
            dragging: Cell::new(false),
            rows: RefCell::new(Vec::new()),
            row_of_track: RefCell::new(Vec::new()),
            model: RefCell::new(None),
            list_version: Cell::new(None),
            synced_current: Cell::new(None),
            filter: RefCell::new(String::new()),
            synced_filter: RefCell::new(String::new()),
            scroll_pending: Cell::new(false),
            cover: RefCell::new(crate::modules::media::CoverLoader::new(PLAYLIST_COVER_PX)),
        }))
    });

    // The error dialog of the music player is a normal window too.
    let hwnd = match create_play_error_window() {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("playlist: could not create the error window: {e}");
            return;
        }
    };
    let ui = match PlayErrorWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("playlist: could not create the error UI: {e}");
            return;
        }
    };
    ui.on_skip(|| finish_failure(FailAction::Skip));
    ui.on_remove(|| finish_failure(FailAction::Remove));
    ui.on_stop(|| finish_failure(FailAction::Stop));
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_PLAY_ERROR) else {
        crate::warn!("playlist: Slint did not create the error window");
        return;
    };
    PLAY_ERROR.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(PlayErrorPanel {
            surface,
            ui,
            shown: Cell::new(0),
        }))
    });

    // The update dialog is a normal window too: it asks to restart when a new
    // version is downloaded at startup.
    let hwnd = match create_update_window() {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("update: could not create the restart window: {e}");
            return;
        }
    };
    let ui = match UpdateWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("update: could not create the restart UI: {e}");
            return;
        }
    };
    ui.on_restart_now(restart_for_update);
    ui.on_restart_later(hide_update_later);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_UPDATE) else {
        crate::warn!("update: Slint did not create the restart window");
        return;
    };
    UPDATE.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(UpdatePanel {
            surface,
            ui,
            dismissed: Cell::new(false),
            shown: RefCell::new(String::new()),
        }))
    });
    unsafe {
        SetTimer(hwnd, TIMER_UPDATE_POLL, 1000, None);
    }

    // The weather alert dialog is a normal window too.
    let hwnd = match create_alert_window() {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("weather alert: could not create the window: {e}");
            return;
        }
    };
    let ui = match AlertWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("weather alert: could not create the UI: {e}");
            return;
        }
    };
    ui.on_dismiss(hide_weather_alert);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_ALERT) else {
        crate::warn!("weather alert: Slint did not create a window");
        return;
    };
    ALERT.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(AlertPanel {
            surface,
            ui,
            dragging: Cell::new(false),
        }));
    });

    // The calendar window is a normal window.
    let hwnd = match create_calendar_window() {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("calendar: could not create the window: {e}");
            return;
        }
    };
    let ui = match CalendarWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("calendar: could not create the UI: {e}");
            return;
        }
    };
    ui.set_weekdays(ModelRc::new(slint::VecModel::from(vec![
        slint::SharedString::from("Sun"),
        slint::SharedString::from("Mon"),
        slint::SharedString::from("Tue"),
        slint::SharedString::from("Wed"),
        slint::SharedString::from("Thu"),
        slint::SharedString::from("Fri"),
        slint::SharedString::from("Sat"),
    ])));
    ui.on_prev_month(|| shift_calendar_month(-1));
    ui.on_next_month(|| shift_calendar_month(1));
    ui.on_today(|| {
        if let Some(c) = current_calendar() {
            let t = crate::calendar::today();
            c.year.set(t.0);
            c.month.set(t.1);
            c.selected.set(t);
            sync_calendar(&c);
        }
    });
    ui.on_pick(|index| {
        if let Some(c) = current_calendar() {
            let (y, m) = (c.year.get(), c.month.get());
            let first = crate::calendar::weekday(y, m, 1) as i32;
            let (sy, sm, sd) = crate::calendar::add_days(y, m, 1, -first);
            let d = crate::calendar::add_days(sy, sm, sd, index);
            c.year.set(d.0);
            c.month.set(d.1);
            c.selected.set(d);
            sync_calendar(&c);
        }
    });
    ui.on_input_changed(|text| {
        if let Some(c) = current_calendar() {
            if c.ui.get_reminder_input().as_str() != text.as_str() {
                c.ui.set_reminder_input(text);
            }
        }
    });
    ui.on_add_reminder(add_calendar_reminder);
    ui.on_remove_reminder(remove_calendar_reminder);
    ui.on_alarm_input_changed(|text| {
        if let Some(c) = current_calendar() {
            if c.ui.get_alarm_input().as_str() != text.as_str() {
                c.ui.set_alarm_input(text);
            }
        }
    });
    set_calendar_clock(&ui, calendar_is_24h());
    ui.on_add_alarm(add_calendar_alarm);
    ui.on_remove_alarm(remove_calendar_alarm);
    ui.on_add_world(add_calendar_world);
    ui.on_remove_world(remove_calendar_world);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_CALENDAR) else {
        crate::warn!("calendar: Slint did not create a window");
        return;
    };
    let now = crate::calendar::today();
    CALENDAR.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(CalendarPanel {
            surface,
            ui,
            year: Cell::new(now.0),
            month: Cell::new(now.1),
            selected: Cell::new(now),
            reminders: RefCell::new(crate::calendar::load_reminders()),
            alarms: RefCell::new(crate::calendar::load_alarms()),
        }))
    });

    // The notification panel is a popup with no focus.
    let hwnd = match create_window(
        w!("OfficiumseraNotificationsWindow"),
        w!("Desktailor Notifications"),
        Some(notifications_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("notifications: could not create the window: {e}");
            return;
        }
    };
    let ui = match NotificationsPopup::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("notifications: could not create the UI: {e}");
            return;
        }
    };
    ui.on_open_center(|| {
        hide_notifications();
        crate::keys::notification_center();
    });
    ui.on_remove(|index| {
        let id = current_notifications()
            .and_then(|n| n.ids.borrow().get(index.max(0) as usize).copied());
        if let Some(id) = id {
            crate::notices::remove(id);
        }
    });
    ui.on_clear_all(|| {
        crate::notices::clear_all();
    });
    ui.on_toggle(|index| {
        let Some(n) = current_notifications() else {
            return;
        };
        let rows = n.ids.borrow().len() as i32;
        let next = if n.expanded.get() == index || index < 0 || index >= rows {
            -1
        } else {
            index
        };
        n.expanded.set(next);
        n.ui.set_expanded(next);
        let mut old = RECT::default();
        let _ = unsafe { GetWindowRect(n.surface.hwnd, &mut old) };
        resize_notifications(&n, rows, Some(old));
        n.surface.pump();
    });
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_NOTIF) else {
        crate::warn!("notifications: Slint did not create a window");
        return;
    };
    NOTIFICATIONS.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(NotificationsPanel {
            surface,
            ui,
            bar: Cell::new(0),
            outside: Cell::new(0),
            keep: Cell::new(RECT::default()),
            anchor: Cell::new(0),
            dpi: Cell::new(96),
            seen: Cell::new(0),
            ids: RefCell::new(Vec::new()),
            stay: Cell::new(RECT::default()),
            expanded: Cell::new(-1),
        }))
    });

    // The monitor detail panel is a popup with no focus.
    let hwnd = match create_window(
        w!("OfficiumseraMonitorWindow"),
        w!("Desktailor Monitor"),
        Some(monitor_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("monitor panel: could not create the window: {e}");
            return;
        }
    };
    let ui = match MonitorPopup::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("monitor panel: could not create the UI: {e}");
            return;
        }
    };
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_MONITOR) else {
        crate::warn!("monitor panel: Slint did not create a window");
        return;
    };
    MONITOR.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(MonitorPanel {
            surface,
            ui,
            outside: Cell::new(0),
            keep: Cell::new(RECT::default()),
            bar: Cell::new(0),
            anchor: Cell::new(0),
            dpi: Cell::new(96),
        }))
    });

    // The volume panel under the volume module: a popup with no focus.
    let hwnd = match create_window(
        w!("OfficiumseraVolumeWindow"),
        w!("Desktailor Volume"),
        Some(volume_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("volume panel: could not create the window: {e}");
            return;
        }
    };
    let ui = match VolumePopup::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("volume panel: could not create the UI: {e}");
            return;
        }
    };
    ui.on_volume_changed(volume_changed);
    ui.on_toggle_mute(volume_toggle_mute);
    ui.on_session_volume(volume_session_changed);
    ui.on_session_mute(volume_session_mute);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_VOLUME) else {
        crate::warn!("volume panel: Slint did not create a window");
        return;
    };
    VOLUME_PANEL.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(VolumePanel {
            surface,
            ui,
            outside: Cell::new(0),
            keep: Cell::new(RECT::default()),
            bar: Cell::new(0),
            anchor: Cell::new(0),
            dpi: Cell::new(96),
            rows: RefCell::new(Vec::new()),
            model: RefCell::new(None),
        }))
    });

    // The notes window is a normal window of its own.
    let hwnd = match create_tool_window(
        w!("OfficiumseraNotesWindow"),
        w!("Desktailor Notes"),
        notes_wnd_proc,
        NOTES_W,
        NOTES_H,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("notes: could not create the window: {e}");
            return;
        }
    };
    let ui = match NotesWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("notes: could not create the UI: {e}");
            return;
        }
    };
    ui.on_changed(|index, text| {
        crate::modules::notes::set_text(index.max(0) as usize, text.as_str());
        if let Some(n) = current_notes() {
            refresh_notes(&n);
        }
    });
    ui.on_select(select_note);
    ui.on_add(add_note);
    ui.on_remove(|index| remove_note(index.max(0) as usize));
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_NOTES) else {
        crate::warn!("notes: Slint did not create a window");
        return;
    };
    NOTES.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(NotesPanel { surface, ui }));
    });

    // The task manager window is a normal window of its own.
    let hwnd = match create_task_manager_window() {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("task manager: could not create the window: {e}");
            return;
        }
    };
    let ui = match TaskManagerWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("task manager: could not create the UI: {e}");
            return;
        }
    };
    ui.on_filter_changed(|text| {
        if let Some(t) = current_task_manager() {
            *t.filter.borrow_mut() = text.to_string();
            t.selected_pid.set(None);
            t.ui.set_status("".into());
            refresh_task_manager(&t);
            t.surface.queue_pump();
        }
    });
    ui.on_sort(|col| {
        if let Some(t) = current_task_manager() {
            let (old_col, old_desc) = t.sort.get();
            let col = col.clamp(0, 3) as u8;
            let desc = if col == old_col {
                !old_desc
            } else {
                matches!(col, 2 | 3)
            };
            t.sort.set((col, desc));
            refresh_task_manager(&t);
            t.surface.queue_pump();
        }
    });
    ui.on_pick(task_manager_pick);
    ui.on_end_task(task_manager_end);
    ui.on_open_location(task_manager_open_location);
    ui.on_copy_path(task_manager_copy_path);
    ui.on_open_windows_task_manager(|| {
        if let Err(e) = std::process::Command::new("taskmgr.exe").spawn() {
            crate::warn!("task manager: could not open Windows Task Manager: {e}");
            if let Some(t) = current_task_manager() {
                t.ui
                    .set_status(format!("Could not open Windows Task Manager: {e}").into());
                t.surface.queue_pump();
            }
        }
    });
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_TASKMGR) else {
        crate::warn!("task manager: Slint did not create a window");
        return;
    };
    TASK_MGR.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(TaskManagerPanel {
            surface,
            ui,
            sampler: RefCell::new(None),
            procs: RefCell::new(Vec::new()),
            serial: Cell::new(0),
            rows: RefCell::new(Vec::new()),
            shown: RefCell::new(Vec::new()),
            model: RefCell::new(None),
            filter: RefCell::new(String::new()),
            sort: Cell::new((2, true)),
            selected_pid: Cell::new(None),
            pending_end: Cell::new(None),
            last_pos: Cell::new(None),
        }))
    });

    // The pet panel, in game mode: the pet, its meters and its buttons.
    let hwnd = match create_tool_window(
        w!("OfficiumseraPetWindow"),
        w!("Desktailor Pet"),
        pet_wnd_proc,
        PET_W,
        PET_H,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("pet: could not create the window: {e}");
            return;
        }
    };
    let ui = match PetWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("pet: could not create the UI: {e}");
            return;
        }
    };
    ui.on_act(|id| {
        let action = match id {
            0 => crate::modules::pet::PetAction::Pet,
            1 => crate::modules::pet::PetAction::Feed,
            2 => crate::modules::pet::PetAction::Play,
            3 => crate::modules::pet::PetAction::Trick,
            _ => crate::modules::pet::PetAction::Nap,
        };
        crate::modules::pet::interact(action);
    });
    ui.on_dismiss(hide_pet_panel);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_PET) else {
        crate::warn!("pet: Slint did not create a window");
        return;
    };
    PETPANEL.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(PetPanel {
            surface,
            ui,
            blink_at: Cell::new(std::time::Instant::now() + std::time::Duration::from_millis(1600)),
            blink_until: Cell::new(None),
            blinks: Cell::new(0),
        }));
    });

    // The stopwatch and timer window is a normal window too.
    let hwnd = match create_tool_window(
        w!("OfficiumseraStopwatchWindow"),
        w!("Desktailor Stopwatch"),
        stopwatch_wnd_proc,
        STOPWATCH_W,
        STOPWATCH_H,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("stopwatch: could not create the window: {e}");
            return;
        }
    };
    let ui = match StopwatchWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("stopwatch: could not create the UI: {e}");
            return;
        }
    };
    ui.on_sw_toggle(toggle_stopwatch);
    ui.on_sw_lap(lap_stopwatch);
    ui.on_sw_reset(reset_stopwatch);
    ui.on_timer_start(start_timer);
    ui.on_timer_stop(stop_timer);
    ui.on_timer_reset(reset_timer);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_STOPWATCH) else {
        crate::warn!("stopwatch: Slint did not create a window");
        return;
    };
    STOPWATCH.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(StopwatchPanel {
            surface,
            ui,
            sw_base: Cell::new(0),
            sw_started: Cell::new(None),
            sw_running: Cell::new(false),
            timer_left: Cell::new(0),
            timer_end: Cell::new(None),
            timer_running: Cell::new(false),
            sw_laps: RefCell::new(Vec::new()),
            laps_shown: RefCell::new(Vec::new()),
        }));
    });

    // The toast for a finished timer or alarm: a topmost popup that takes no
    // focus.
    let hwnd = match create_window(
        w!("OfficiumseraToastWindow"),
        w!("Desktailor"),
        Some(toast_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("toast: could not create the window: {e}");
            return;
        }
    };
    let ui = match ToastWindow::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("toast: could not create the UI: {e}");
            return;
        }
    };
    ui.on_snooze(toast_snooze);
    ui.on_dismiss(hide_toast);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_TOAST) else {
        crate::warn!("toast: Slint did not create a window");
        return;
    };
    TOAST.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(ToastPanel {
            surface,
            ui,
            snooze_label: RefCell::new(None),
        }));
    });

    // The command center panel under the gear: a popup of its own.
    let hwnd = match create_window(
        w!("OfficiumseraCommandCenterWindow"),
        w!("Desktailor Command Center"),
        Some(cc_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("command center: could not create the window: {e}");
            return;
        }
    };
    let ui = match CommandCenterPopup::new() {
        Ok(u) => u,
        Err(e) => {
            crate::warn!("command center: could not create the UI: {e}");
            return;
        }
    };
    ui.on_toggle_wifi(|| toggle_radio(crate::radio::Kind::Wifi));
    ui.on_toggle_bluetooth(|| toggle_radio(crate::radio::Kind::Bluetooth));
    ui.on_toggle_theme(toggle_cc_theme);
    ui.on_toggle_layouts(toggle_cc_layouts);
    ui.on_choose_layout(|kind, index| {
        hide_cc();
        match kind {
            0 => layout_load(index),
            1 => layout_builtin(index),
            _ => {}
        }
    });
    ui.on_volume_changed(|value| {
        crate::volume::set_percent(value);
        cc_sync_volume_now();
    });
    ui.on_toggle_mute(|| {
        let muted = crate::volume::muted().unwrap_or(false);
        crate::volume::set_muted(!muted);
        cc_sync_volume_now();
    });
    ui.on_open_desktailor(|| {
        let bar = cc_bar();
        hide_cc();
        crate::with_bar(bar, show_settings);
    });
    ui.on_open_windows(|| open_page("ms-settings:"));
    ui.on_toggle_power(toggle_cc_power);
    ui.on_power_action(|id| match id {
        0 => power(crate::power::Power::Sleep),
        1 => power(crate::power::Power::Restart),
        2 => power(crate::power::Power::ShutDown),
        _ => {}
    });
    // Quick actions: Recycle bin, screenshot, keep awake, lock and power.
    ui.on_quick_action(|id| match id {
        0 => quick_recycle_bin(),
        1 => quick_screenshot(),
        2 => quick_keep_awake(),
        3 => power(crate::power::Power::Lock),
        4 => toggle_cc_power(),
        _ => {}
    });
    ui.on_quick_empty(quick_empty_recycle_bin);
    ui.on_empty_action(empty_action);
    ui.on_media_prev(crate::session::prev);
    ui.on_media_toggle(crate::session::toggle);
    ui.on_media_next(crate::session::next);
    ui.on_media_seek(cc_media_seek);
    ui.on_brightness_changed(crate::brightness::set);
    ui.on_toggle_outputs(toggle_cc_outputs);
    ui.on_choose_output(choose_cc_output);
    ui.on_hover_control(show_cc_tip);
    ui.on_unhover_control(crate::tooltip::hide);
    ui.on_wallpaper_prev(crate::modules::wallpaper::menu_prev);
    ui.on_wallpaper_next(crate::modules::wallpaper::menu_next);
    ui.on_wallpaper_random(crate::modules::wallpaper::menu_random);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, TIMER_CC) else {
        crate::warn!("command center: Slint did not create a window");
        return;
    };
    COMMAND.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(CommandCenterPanel {
            surface,
            ui,
            bar: Cell::new(0),
            outside: Cell::new(0),
            keep: Cell::new(RECT::default()),
            stay: Cell::new(RECT::default()),
            anchor: Cell::new(0),
            dpi: Cell::new(96),
            power_open: Cell::new(false),
            empty_open: Cell::new(false),
            layouts_open: Cell::new(false),
            ticks: Cell::new(0),
            radio_seen: Cell::new(u64::MAX),
            outputs_open: Cell::new(false),
            outputs: RefCell::new(Vec::new()),
            media_seen: Cell::new(u64::MAX),
            media_cover: RefCell::new(crate::modules::media::RemoteCover::new(96)),
            media_pos: Cell::new(0.0),
            media_pos_at: Cell::new(std::time::Instant::now()),
            media_view_pos: Cell::new(0.0),
            media_hold: Cell::new(None),
            brightness_seen: Cell::new(u64::MAX),
        }))
    });

    // The menus follow the bar's colours from the first frame.
    refresh_theme();
}

/// Give every window of the bar the bar's own background, text colour and font.
/// Called when the config loads and whenever it changes, so a change in the
/// settings window reaches the menus at once. The text colour falls back to
/// black or white when the chosen one is too close to the background, so the
/// menus and the settings window never become unreadable.
pub fn refresh_theme() {
    apply_popup_theme(false);
}

/// Update only the accent color on the bar's menus and windows. A new accent
/// does not change the backgrounds, text, holiday tint, font or transparency,
/// so those are left alone and the window is not dirtied for them.
pub fn refresh_accent_theme() {
    apply_popup_theme(true);
}

fn apply_popup_theme(accent_only: bool) {
    let cfg = crate::current_config();
    let (r, g, b) = crate::config::parse_color(&cfg.panel.background).unwrap_or((0x25, 0x2A, 0x30));
    let chosen = crate::config::parse_color(&cfg.panel.text_color).unwrap_or((255, 255, 255));
    let (tr, tg, tb) = crate::config::readable_text((r, g, b), chosen);
    let background = slint::Color::from_rgb_u8(r, g, b);
    let text = slint::Color::from_rgb_u8(tr, tg, tb);
    let hover = slint::Color::from_argb_u8(0x28, tr, tg, tb);
    let dim = slint::Color::from_argb_u8(0xB0, tr, tg, tb);
    let faint = slint::Color::from_argb_u8(0x20, tr, tg, tb);
    let (hr, hg, hb) = crate::config::holiday_color(r, g, b);
    let holiday = slint::Color::from_rgb_u8(hr, hg, hb);
    // The Windows accent color, and dark or white for words on it.
    let (ar, ag, ab) = crate::theme::accent_rgb();
    let accent = slint::Color::from_rgb_u8(ar, ag, ab);
    let (ir, ig, ib) = crate::config::readable_text((ar, ag, ab), (255, 255, 255));
    let accent_ink = slint::Color::from_rgb_u8(ir, ig, ib);
    let font: slint::SharedString = cfg.panel.font.clone().into();
    // A menu is as see-through as the bar, but not so faint that its words
    // are hard to read. A clear bar has no colour of its own, so its menus
    // keep the bar's colour and stay solid. A light menu behind dark words
    // loses contrast faster over a dark desktop, so it stays more solid.
    let luma = (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000;
    let alpha = match cfg.panel.transparency {
        crate::config::Transparency::Off | crate::config::Transparency::Clear => 255,
        _ => {
            let floor = if luma > 140 { 245 } else { 205 };
            cfg.alpha().max(floor)
        }
    };

    // Each window has its own copy of a Slint global, so each one is set.
    macro_rules! apply {
        ($ui:expr, $hwnd:expr) => {{
            let t = $ui.global::<PopupTheme>();
            if t.get_accent() != accent {
                t.set_accent(accent);
            }
            if t.get_accent_ink() != accent_ink {
                t.set_accent_ink(accent_ink);
            }
            if !accent_only {
                if t.get_background() != background {
                    t.set_background(background);
                }
                if t.get_text() != text {
                    t.set_text(text);
                }
                if t.get_holiday() != holiday {
                    t.set_holiday(holiday);
                }
                if t.get_hover() != hover {
                    t.set_hover(hover);
                }
                if t.get_dim() != dim {
                    t.set_dim(dim);
                }
                if t.get_faint() != faint {
                    t.set_faint(faint);
                }
                if t.get_font() != font {
                    t.set_font(font.clone());
                }
                // Only a config or theme refresh changes the alpha.
                set_popup_alpha($hwnd, alpha);
            }
        }};
    }
    if let Some(p) = current() {
        apply!(p.ui, p.surface.hwnd);
    }
    if let Some(m) = current_menu() {
        apply!(m.ui, m.surface.hwnd);
    }
    if let Some(t) = current_tray() {
        apply!(t.ui, t.surface.hwnd);
    }
    if let Some(s) = current_system() {
        apply!(s._ui, s.surface.hwnd);
    }
    if let Some(c) = current_cc() {
        apply!(c.ui, c.surface.hwnd);
    }
    if let Some(t) = current_tasks() {
        apply!(t.ui, t.surface.hwnd);
    }
    if let Some(w) = current_weather() {
        apply!(w.ui, w.surface.hwnd);
    }
    if let Some(s) = current_settings() {
        // The settings window is a normal window: it stays solid.
        apply!(s.ui, HWND::default());
    }
    if let Some(p) = current_playlist() {
        // The playlist window is a normal window too: it stays solid.
        apply!(p.ui, HWND::default());
    }
    if let Some(p) = current_play_error() {
        // The error dialog is a normal window too: it stays solid.
        apply!(p.ui, HWND::default());
    }
    if let Some(p) = current_update() {
        // The update dialog is a normal window too: it stays solid.
        apply!(p.ui, HWND::default());
    }
    if let Some(a) = current_alert() {
        // The weather alert dialog is a normal window too: it stays solid.
        apply!(a.ui, HWND::default());
    }
    if let Some(c) = current_calendar() {
        // The calendar window is a normal window too: it stays solid.
        apply!(c.ui, HWND::default());
    }
    if let Some(n) = current_notifications() {
        apply!(n.ui, n.surface.hwnd);
    }
    if let Some(m) = current_monitor() {
        apply!(m.ui, m.surface.hwnd);
    }
    if let Some(v) = current_volume_panel() {
        apply!(v.ui, v.surface.hwnd);
    }
    if let Some(n) = current_notes() {
        apply!(n.ui, HWND::default());
    }
    if let Some(s) = current_stopwatch() {
        apply!(s.ui, HWND::default());
    }
    if let Some(t) = current_task_manager() {
        // The task manager window is a normal window too: it stays solid.
        apply!(t.ui, HWND::default());
    }
    if let Some(p) = current_pet_panel() {
        // The pet panel is a normal window too: it stays solid.
        apply!(p.ui, HWND::default());
    }
    if let Some(t) = current_toast() {
        // The toast is a normal window too: it stays solid.
        apply!(t.ui, HWND::default());
    }
}

/// Show the desktop through a menu as far as the bar shows it. A clear bar
/// keeps its menus solid, in the bar's own colour.
fn set_popup_alpha(hwnd: HWND, alpha: u8) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
    }
}

// -------------------------------------------------------------- settings ---

/// The window style of the settings window. A tool window stays out of the
/// taskbar and out of Alt-Tab, so it never shows as a task button.
const SETTINGS_STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0);
const SETTINGS_EX_STYLE: WINDOW_EX_STYLE = WS_EX_TOOLWINDOW;

/// Create the settings window: a normal window with a title bar, so it can be
/// moved and closed like any other program's window.
fn create_settings_window() -> Result<HWND, String> {
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("OfficiumseraSettingsWindow"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // The gear the bar shows, so the window is easy to tell apart.
            hIcon: gear_icon(32).unwrap_or_default(),
            hIconSm: gear_icon(16).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            SETTINGS_EX_STYLE,
            w!("OfficiumseraSettingsWindow"),
            w!("Desktailor Settings"),
            SETTINGS_STYLE,
            0,
            0,
            SETTINGS_W,
            SETTINGS_H,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| e.to_string())
    }
}

/// The bar's gear glyph, drawn as a window icon: an `HICON` of `px` x `px`.
/// GDI draws the glyph in the accent color on black; each pixel's brightness
/// becomes its alpha, so the icon has clean edges and no background.
fn gear_icon(px: i32) -> Option<HICON> {
    if px <= 0 {
        return None;
    }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: px,
                biHeight: -px, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(dib.0));
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return None;
        }

        let old = SelectObject(mem, dib);
        SetBkMode(mem, windows::Win32::Graphics::Gdi::TRANSPARENT);
        // A COLORREF is 0x00BBGGRR: the Windows accent color.
        let (ar, ag, ab) = crate::theme::accent_rgb();
        SetTextColor(
            mem,
            COLORREF(((ab as u32) << 16) | ((ag as u32) << 8) | ar as u32),
        );
        let font = CreateFontW(
            -(px * 9 / 10),
            0,
            0,
            0,
            400, // FW_NORMAL
            0,
            0,
            0,
            DEFAULT_CHARSET.0.into(),
            OUT_DEFAULT_PRECIS.0.into(),
            CLIP_DEFAULT_PRECIS.0.into(),
            ANTIALIASED_QUALITY.0.into(),
            DEFAULT_PITCH.0.into(),
            w!("Segoe UI Symbol"),
        );
        let old_font = SelectObject(mem, font);
        let mut text: Vec<u16> = "⚙\0".encode_utf16().collect();
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: px,
            bottom: px,
        };
        DrawTextW(
            mem,
            &mut text,
            &mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(mem, old_font);
        let _ = DeleteObject(HGDIOBJ(font.0));
        SelectObject(mem, old);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);

        // GDI leaves the alpha channel alone, so it becomes the brightness:
        // black is transparent, the glyph is solid. The colour is turned back
        // into straight alpha, which is what icons use.
        let n = (px as usize) * (px as usize);
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, n);
        for p in pixels.iter_mut() {
            let b = *p & 0xFF;
            let g = (*p >> 8) & 0xFF;
            let r = (*p >> 16) & 0xFF;
            let a = r.max(g).max(b);
            let (r, g, b) = if a == 0 {
                (0, 0, 0)
            } else {
                let straight = |c: u32| ((c * 255 + a / 2) / a).min(255);
                (straight(r), straight(g), straight(b))
            };
            *p = (a << 24) | (r << 16) | (g << 8) | b;
        }

        // The AND mask marks the transparent pixels. Rows run bottom-up and
        // each row starts on a 16-bit boundary.
        let stride = (px as usize).div_ceil(16) * 2;
        let mut mask_bits = vec![0u8; stride * px as usize];
        for y in 0..px as usize {
            let row = px as usize - 1 - y;
            for x in 0..px as usize {
                if (pixels[y * px as usize + x] >> 24) == 0 {
                    mask_bits[row * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        let mask = CreateBitmap(px, px, 1, 1, Some(mask_bits.as_ptr() as *const c_void));
        let info = ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: dib,
        };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(HGDIOBJ(mask.0));
        let _ = DeleteObject(HGDIOBJ(dib.0));
        icon
    }
}

/// Open the settings window, at the values the bar uses now.
pub fn show_settings() {
    close_panels(&[]);
    let Some(s) = current_settings() else {
        return;
    };
    // Already open: bring it to the front and leave it where it is.
    if s.surface.visible() {
        unsafe {
            let _ = SetForegroundWindow(s.surface.hwnd);
        }
        return;
    }
    let dpi = s.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let w = (SETTINGS_W as f32 * scale).round() as i32;
    let h = (SETTINGS_H as f32 * scale).round() as i32;

    // The title bar is not part of the area we draw, so the window must be
    // larger than it by the frame and the caption.
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            SETTINGS_STYLE,
            BOOL(0),
            SETTINGS_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let (x, y) = settings_place(outer_w, outer_h);

    // Fill and draw before the window shows, so the first frame is the real
    // one and no empty box flashes.
    s.surface.resize(w, h, dpi);
    push_values();
    s.ui.global::<SettingsState>().set_page_scroll_y(0.0);
    s.ui.global::<SettingsState>().set_side_scroll_y(0.0);
    s.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            s.surface.hwnd,
            HWND_TOP,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(s.surface.hwnd);
    }
}

/// Where the settings window opens: near the gear, at the end of the bar, and
/// clear of the bar itself. Kept on the monitor.
fn settings_place(w: i32, h: i32) -> (i32, i32) {
    let mon = crate::monitor_rect();
    let gap = 8;
    let Some(bar) = crate::bar_rect() else {
        return (
            mon.left + ((mon.right - mon.left) - w) / 2,
            mon.top + ((mon.bottom - mon.top) - h) / 3,
        );
    };
    // The gear is the last button on the bar, so the bar's far end is the
    // place to open from.
    let (x, y) = match crate::bar_edge() {
        Edge::Bottom => (bar.right - w, bar.top - h - gap),
        Edge::Top => (bar.right - w, bar.bottom + gap),
        Edge::Left => (bar.right + gap, bar.bottom - h),
        Edge::Right => (bar.left - w - gap, bar.bottom - h),
    };
    // A bar on the left or the right edge keeps space too. The window must
    // stay clear of every bar on the screen, or a bar draws over it.
    let free = crate::free_rect(mon);
    (
        x.clamp(free.left, (free.right - w).max(free.left)),
        y.clamp(free.top, (free.bottom - h).max(free.top)),
    )
}

/// Close the settings window. It stays alive, so it opens at once next time.
pub fn hide_settings() {
    // Let the wallpaper thumbnails go: they are made again when the page
    // opens, and they can be tens of megabytes while the window is shut.
    stop_thumbnail_job();
    if let Some(s) = current_settings() {
        s.tip.set(-1);
        s.surface.hide();
        let g = s.ui.global::<SettingsState>();
        let empty_presets: Vec<WallpaperChoice> = Vec::new();
        let empty_thumbs: Vec<WallpaperChoice> = Vec::new();
        g.set_wallpaper_presets(ModelRc::new(slint::VecModel::from(empty_presets)));
        g.set_wallpaper_thumbs(ModelRc::new(slint::VecModel::from(empty_thumbs)));
    }
    crate::modules::wallpaper::clear_thumb_cache();
    crate::tooltip::hide();
}

/// Show the full name of a module block in the settings window. `lx`, `ly`,
/// `lw`, `lh` are its place in the window, in logical pixels.
fn show_settings_tip(text: &str, id: i32, lx: f32, ly: f32, lw: f32, lh: f32) {
    let Some(s) = current_settings() else {
        return;
    };
    if !s.surface.visible() {
        return;
    }
    if s.tip.get() == id {
        return; // already waiting or up
    }
    s.tip.set(id);
    let scale = s.surface.dpi() as f32 / 96.0;
    let mut origin = POINT::default();
    unsafe {
        let _ = ClientToScreen(s.surface.hwnd, &mut origin);
    }
    let item = crate::tooltip::Item {
        x: origin.x + (lx * scale).round() as i32,
        y: origin.y + (ly * scale).round() as i32,
        width: (lw * scale).round() as i32,
        height: (lh * scale).round() as i32,
    };
    crate::tooltip::show_near(text, item);
}

/// The pointer left a module block. Only the block that owns the tip clears
/// it, so moving from one block to the next keeps the next tip. A negative id
/// clears any tip.
fn unhover_settings_tip(id: i32) {
    let Some(s) = current_settings() else {
        return;
    };
    if id < 0 || s.tip.get() == id {
        s.tip.set(-1);
        crate::tooltip::hide();
    }
}

/// Put the values of the config file into the window. The file is read again,
/// so the window shows what the bar will show, clamped values included.
fn push_values() {
    let Some(s) = current_settings() else {
        return;
    };
    let all =
        crate::config::load_cached(&config_path()).unwrap_or_else(|_| crate::current_config());
    let g = s.ui.global::<SettingsState>();
    // A message from the last change stays until the next one.
    g.set_bar_note("".into());
    // The sidebar lists every bar; the pages show the chosen one.
    g.set_bar_names(strings(all.bars.iter().map(|b| b.panel.name.clone())));
    let sel = (g.get_bar().max(0) as usize).min(all.bars.len().saturating_sub(1));
    g.set_bar(sel as i32);
    // "Copy layout from" offers every other bar, in file order.
    let others: Vec<String> = all
        .bars
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != sel)
        .map(|(_, b)| b.panel.name.clone())
        .collect();
    g.set_copy_bars(strings(others.into_iter()));
    let cfg = all.bars.get(sel).cloned().unwrap_or_default();
    let p = &cfg.panel;
    g.set_edge(p.edge.choice());
    g.set_dock(p.mode == Mode::Dock);
    g.set_mode(match p.mode {
        Mode::Full => 0,
        Mode::Dock => 1,
        Mode::Island => 2,
    });
    g.set_autohide(p.autohide);
    g.set_accent_tasks(p.accent_tasks);
    g.set_accent_launcher(p.accent_launcher);
    g.set_accent_hover(p.accent_hover);
    // The screens, and the one this bar sits on. The list counts from 0, the
    // config file from 1.
    let screens = crate::monitor_count().max(1);
    g.set_monitors(strings(crate::monitor_names().into_iter()));
    g.set_monitor((p.monitor.max(1) - 1).min(screens - 1));
    g.set_thickness(p.thickness);
    g.set_dock_max_length(p.dock_max_length);
    g.set_dock_max_limit(crate::monitor_edge_length(&all, sel, p.edge));
    g.set_dock_margin(p.dock_margin);
    g.set_padding(p.padding);
    g.set_spacing(p.spacing);
    let radii = p.radii();
    g.set_radius_tl(radii[0]);
    g.set_radius_tr(radii[1]);
    g.set_radius_bl(radii[2]);
    g.set_radius_br(radii[3]);
    g.set_opacity(p.opacity);
    g.set_bar_module_style(p.module_style.code());
    g.set_bar_dividers(p.dividers);
    g.set_transparency(p.transparency.code());
    let (r, gr, b) = crate::config::parse_color(&p.background).unwrap_or((0x25, 0x2A, 0x30));
    g.set_background(slint::Color::from_rgb_u8(r, gr, b));
    let (tr, tg, tb) = crate::config::parse_color(&p.text_color).unwrap_or((255, 255, 255));
    g.set_text(slint::Color::from_rgb_u8(tr, tg, tb));
    g.set_tile(slint::Color::from_argb_u8(0x26, tr, tg, tb));
    g.set_tile_edge(slint::Color::from_argb_u8(0x55, tr, tg, tb));
    g.set_font(match p.font.as_str() {
        "Arial" => 1,
        "Tahoma" => 2,
        "Verdana" => 3,
        _ => 0,
    });
    // The taskbar belongs to the program: one choice for every bar, the
    // strictest one wins.
    let taskbar = all
        .bars
        .iter()
        .map(|b| b.panel.hide_native_taskbar)
        .fold(TaskbarMode::Off, crate::strictest);
    g.set_taskbar(match taskbar {
        TaskbarMode::Off => 0,
        TaskbarMode::Autohide => 1,
        TaskbarMode::Full => 2,
    });
    // Not a config value: Windows holds this one.
    g.set_autostart(if crate::autostart::enabled() { 1 } else { 0 });
    // The Windows key choice is the program's own too.
    g.set_windows_key(all.keys.windows_key);
    // The mouse wheel and volume display options belong to the program, not
    // to a bar.
    g.set_volume_enabled(all.volume.enabled);
    g.set_volume_steps(all.volume.steps);
    g.set_volume_osd(all.volume.osd);
    g.set_volume_osd_position(crate::config::volume_osd_index(&all.volume.osd_position));
    // The window drop areas belong to the program, not to a bar.
    push_zone_values(&g, &all);
    g.set_update_auto(all.update.automatic);
    g.set_world_clocks_enabled(all.world_clocks.enabled);
    g.set_follow_windows(all.theme.follow_windows);
    g.set_windows_mode(if crate::theme::system_light() { 1 } else { 0 });
    g.set_accent_source(crate::config::accent_source_index(
        all.theme.accent_source(),
    ));
    let (ar, ag, ab) = crate::theme::accent_rgb();
    g.set_accent_color(slint::Color::from_rgb_u8(ar, ag, ab));
    g.set_titlebar_enabled(all.titlebar.enabled);
    g.set_titlebar_skin(all.titlebar.skin.code());
    // The built-in skins, in the order of TitleBarSkin::ALL. The Custom skin
    // has its own choice beside the saved title bars; it comes after the last
    // built-in skin, so each choice sends its skin code, not its place.
    let builtin_skins: Vec<&crate::config::TitleBarSkin> = crate::config::TitleBarSkin::ALL
        .iter()
        .filter(|s| **s != crate::config::TitleBarSkin::Custom)
        .collect();
    g.set_titlebar_skins(strings(builtin_skins.iter().map(|s| s.label().to_string())));
    g.set_titlebar_skin_codes(ModelRc::new(slint::VecModel::from(
        builtin_skins.iter().map(|s| s.code()).collect::<Vec<i32>>(),
    )));
    g.set_titlebar_custom_code(crate::config::TitleBarSkin::Custom.code());
    g.set_titlebar_setups(strings(crate::config::titlebar_setup_names().into_iter()));
    g.set_current_titlebar(crate::config::current_titlebar().unwrap_or_default().into());
    g.set_titlebar_blacklist("".into());
    g.set_titlebar_blocked(strings(all.titlebar.blacklist.iter().cloned()));
    // The Custom skin: its colors, sizes, title font and button glyph style.
    let custom = &all.titlebar.custom;
    let color = |text: &str, fallback: (u8, u8, u8)| {
        let (r, g, b) = crate::config::parse_color(text).unwrap_or(fallback);
        slint::Color::from_rgb_u8(r, g, b)
    };
    g.set_titlebar_caption(color(&custom.caption, (0x25, 0x2A, 0x30)));
    g.set_titlebar_caption_inactive(color(&custom.caption_inactive, (0x20, 0x25, 0x2A)));
    g.set_titlebar_text(color(&custom.text, (0xFF, 0xFF, 0xFF)));
    g.set_titlebar_text_inactive(color(&custom.text_inactive, (0x8D, 0x99, 0xA6)));
    g.set_titlebar_border(color(&custom.border, (0x3A, 0x42, 0x4B)));
    g.set_titlebar_button(color(&custom.button, (0x2E, 0x35, 0x3D)));
    g.set_titlebar_glyph(color(&custom.glyph, (0xDB, 0xE3, 0xEB)));
    g.set_titlebar_close(color(&custom.close, (0xC4, 0x42, 0x3A)));
    g.set_titlebar_close_glyph(color(&custom.close_glyph, (0xFF, 0xFF, 0xFF)));
    g.set_titlebar_height(custom.height.clamp(18, 48));
    g.set_titlebar_thickness(custom.thickness.clamp(1, 4));
    g.set_titlebar_font(crate::config::titlebar_font_index(&custom.font));
    g.set_titlebar_bold(custom.bold);
    g.set_titlebar_glyphs(custom.glyphs.code());
    g.set_titlebar_glyph_mode(custom.glyph_mode.code());
    let layout = custom.layout();
    g.set_tb_left(slint::ModelRc::new(slint::VecModel::from(titlebar_items(
        &layout[0],
    ))));
    g.set_tb_center(slint::ModelRc::new(slint::VecModel::from(titlebar_items(
        &layout[1],
    ))));
    g.set_tb_right(slint::ModelRc::new(slint::VecModel::from(titlebar_items(
        &layout[2],
    ))));
    // The parts that are not on the title bar: drag one back from the row
    // below the preview.
    let placed: Vec<String> = layout.iter().flatten().cloned().collect();
    let palette: Vec<TitlebarItem> = crate::config::TITLEBAR_PARTS
        .iter()
        .filter(|(kind, _)| !placed.iter().any(|p| p == kind))
        .map(|(kind, label)| TitlebarItem {
            kind: (*kind).into(),
            label: (*label).into(),
            index: -1,
        })
        .collect();
    g.set_tb_palette(slint::ModelRc::new(slint::VecModel::from(palette)));
    g.set_preview_parts(slint::ModelRc::new(slint::VecModel::from(preview_parts(
        custom,
    ))));
    g.set_titlebar_button_style(custom.button_style.code());
    g.set_titlebar_button_bg(custom.button_bg);
    g.set_titlebar_gradient(custom.gradient.code());
    g.set_titlebar_surface(custom.surface.code());
    g.set_titlebar_caption_end(color(&custom.caption_end, (0x3A, 0x44, 0x4F)));
    g.set_titlebar_caption_end_inactive(color(&custom.caption_end_inactive, (0x2A, 0x31, 0x38)));
    g.set_titlebar_light_min(color(&custom.light_min, (0xFE, 0xBC, 0x2E)));
    g.set_titlebar_light_max(color(&custom.light_max, (0x28, 0xC8, 0x40)));
    g.set_titlebar_light_close(color(&custom.light_close, (0xFF, 0x5F, 0x57)));
    g.set_titlebar_tab(custom.tab.code());
    let radii = custom.corner_radii();
    g.set_titlebar_corner_tl(radii[0]);
    g.set_titlebar_corner_tr(radii[1]);
    g.set_titlebar_corner_bl(radii[2]);
    g.set_titlebar_corner_br(radii[3]);
    g.set_titlebar_shadow(custom.title_shadow);
    g.set_titlebar_icon_menu(custom.icon_menu);
    g.set_titlebar_button_width(custom.button_width.clamp(24, 80));
    g.set_titlebar_button_gap(custom.button_gap.clamp(0, 16));
    g.set_titlebar_hover(color(&custom.hover, (0x3D, 0x48, 0x52)));
    g.set_titlebar_pressed(color(&custom.pressed, (0x1B, 0x20, 0x26)));
    g.set_titlebar_accent_border(custom.accent_border);
    g.set_titlebar_accent_line(custom.accent_line);
    g.set_titlebar_accent_title(custom.accent_title);
    g.set_titlebar_accent_hover(custom.accent_hover);
    g.set_titlebar_double_click(all.titlebar.double_click.code());
    g.set_titlebar_fonts(strings(
        crate::config::TITLEBAR_FONTS.iter().map(|f| f.to_string()),
    ));
    g.set_titlebar_glyph_styles(strings(
        crate::config::TitleBarGlyphs::ALL
            .iter()
            .map(|s| s.label().to_string()),
    ));
    // The layouts that can be loaded. The name typed in the box stays as it is.
    g.set_layout_names(strings(crate::config::layout_names().into_iter()));
    // A star marks a layout that has a dark and a light half.
    g.set_builtin_layouts(strings(crate::config::BUILTIN_LAYOUTS.iter().map(
        |(name, _)| {
            if crate::config::builtin_pair(name).is_some() {
                format!("{name}*")
            } else {
                name.to_string()
            }
        },
    )));
    // The time-of-day schedule: the rows, the layout choices for the picker,
    // and the 12-hour clock choices for a new time.
    let schedule_targets = crate::schedule::targets();
    g.set_schedule_layouts(strings(
        schedule_targets.iter().map(|t| t.layout.clone()),
    ));
    let draft = g.get_schedule_draft().max(0) as usize;
    let draft = if draft < schedule_targets.len() { draft } else { 0 };
    g.set_schedule_draft(draft as i32);
    g.set_schedule_draft_label(
        schedule_targets
            .get(draft)
            .map(|t| t.layout.clone())
            .unwrap_or_default()
            .into(),
    );
    let rows = crate::schedule::ui_rows();
    let row_count = rows.len() as i32;
    g.set_schedule_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    // A saved change closes the open editor. A row that is gone closes its
    // layout grid too.
    g.set_schedule_edit(-1);
    g.set_schedule_edit_menu(0);
    let layout_open = g.get_schedule_layout_open();
    if layout_open != -2 && (layout_open < -1 || layout_open >= row_count) {
        g.set_schedule_layout_open(-1);
    }

    // The sidebar: the bar's name, then one row per module in use. The label
    // says which bar the module is on, so two bars read apart.
    g.set_bar_name(p.name.clone().into());
    let mut labels: Vec<slint::SharedString> = Vec::new();
    let mut kinds: Vec<slint::SharedString> = Vec::new();
    for item in cfg
        .layout
        .start
        .iter()
        .chain(&cfg.layout.center)
        .chain(&cfg.layout.end)
    {
        // A spacer has no options of its own: it is set on the mini bar. The
        // wallpaper module has its own page under Customization.
        if item.module == "spacer"
            || item.module == "wallpaper"
            || kinds.iter().any(|k| k.as_str() == item.module)
        {
            continue;
        }
        kinds.push(item.module.clone().into());
        labels.push(format!("{} ({})", module_title(&item.module), p.name).into());
    }
    g.set_modules(slint::ModelRc::new(slint::VecModel::from(labels)));
    g.set_module_kinds(slint::ModelRc::new(slint::VecModel::from(kinds)));
    // A page that no longer exists (a module was removed) goes back to the bar.
    // Page 0 is the program options, 1 the bar, 2 the layouts, 3 the title
    // bars, 4 the mouse cursors, 5 the wallpaper, 6 the about page, 7 the
    // custom title bar, 8 the icons, 9 the schedule, then one page per module,
    // and 32 the drop areas.
    let last_page = (g.get_modules().row_count() as i32 + 9).max(ZONES_PAGE);
    if g.get_page() < 0 || g.get_page() > last_page {
        g.set_page(1);
    }
    // The About page's version and update state.
    push_about();

    // The mini bar: the modules of each region, in order.
    g.set_layout_start(slint::ModelRc::new(slint::VecModel::from(mini_items(
        &cfg.layout.start,
    ))));
    g.set_layout_center(slint::ModelRc::new(slint::VecModel::from(mini_items(
        &cfg.layout.center,
    ))));
    g.set_layout_end(slint::ModelRc::new(slint::VecModel::from(mini_items(
        &cfg.layout.end,
    ))));
    // The modules that are not on the bar can be dragged onto it.
    let used: Vec<&str> = cfg
        .layout
        .start
        .iter()
        .chain(&cfg.layout.center)
        .chain(&cfg.layout.end)
        .map(|i| i.module.as_str())
        .collect();
    // A bar can hold several spacers, so that one is always offered. The tray
    // works on one bar only, so a second bar cannot offer it.
    let tray_taken = tray_on_other_bar(&all, sel);
    let palette: Vec<MiniItem> = crate::modules::MODULES
        .iter()
        .filter(|m| m.in_settings)
        .filter(|m| m.kind == "spacer" || !used.contains(&m.kind))
        .filter(|m| !(m.kind == "tray" && tray_taken))
        .map(|m| MiniItem {
            kind: m.kind.into(),
            label: m.title.into(),
            index: -1,
        })
        .collect();
    g.set_palette(slint::ModelRc::new(slint::VecModel::from(palette)));

    // The spacer the user picked shows its size. A place that no longer holds a
    // spacer clears the choice.
    if g.get_spacer_zone() >= 0 {
        let list = match g.get_spacer_zone() {
            0 => &cfg.layout.start,
            1 => &cfg.layout.center,
            _ => &cfg.layout.end,
        };
        match list.get(g.get_spacer_index().max(0) as usize) {
            Some(item) if item.module == "spacer" => {
                if let crate::layout::Size::Fixed(v) = item.resolved_size() {
                    g.set_spacer_size(v);
                }
            }
            _ => {
                g.set_spacer_zone(-1);
                g.set_spacer_index(-1);
            }
        }
    }

    // The module options that the config file holds now.
    g.set_launcher_rows(cfg.launcher.max_rows);
    g.set_launcher_label(cfg.launcher.label.clone().into());
    g.set_launcher_icon(cfg.launcher.icon.choice());
    g.set_launcher_raised(if cfg.launcher.raised { 1 } else { 0 });
    g.set_launcher_orb(if cfg.launcher.orb { 1 } else { 0 });
    g.set_launcher_outline(cfg.launcher.outline);
    // The panel layout editor: the sections on the panel grid, the chips of
    // the sections that are off, and the grid lines.
    let layout = cfg.launcher.section_layout();
    let labels = [
        "Search",
        "User",
        "Pinned",
        "Recent",
        "Shortcuts",
        "All apps",
        "Power",
    ];
    let helps = [
        "Shows the search box across the top of the open list. The search box needs All apps to show its results.",
        "Shows your account picture and name. Click it to open your user folder.",
        "Shows the pinned apps section: the pinned tiles, folders and separators.",
        "Shows the last apps you started and your latest documents in their own section.",
        "Shows small shortcut icons for folders and Windows places, such as Documents, Pictures, Settings and Run. Add or remove names in the shortcuts list in the config file.",
        "Shows the all apps list. The search box shows its results here.",
        "Shows the Power button with sign out, sleep, restart, shut down and lock.",
    ];
    let mut sections: Vec<LauncherSection> = Vec::new();
    let mut palette: Vec<LauncherSection> = Vec::new();
    for (i, kind) in LAUNCHER_SECTIONS.iter().enumerate() {
        if layout.visible[i] {
            let r = layout.rects[i];
            sections.push(LauncherSection {
                kind: (*kind).into(),
                label: labels[i].into(),
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                active: true,
                help: helps[i].into(),
            });
        } else {
            let d = crate::config::launcher_default_rect(kind);
            palette.push(LauncherSection {
                kind: (*kind).into(),
                label: labels[i].into(),
                x: 0,
                y: 0,
                w: d.w,
                h: d.h,
                active: false,
                help: helps[i].into(),
            });
        }
    }
    g.set_launcher_sections(ModelRc::new(slint::VecModel::from(sections)));
    g.set_launcher_palette(ModelRc::new(slint::VecModel::from(palette)));
    g.set_launcher_layout_custom(layout.custom);
    g.set_launcher_panel_names(strings(crate::config::launcher_panel_names().into_iter()));
    g.set_current_launcher_panel(
        crate::config::current_launcher_panel()
            .unwrap_or_default()
            .into(),
    );
    // The panel preset choices: Automatic first, then the built-in styles.
    let mut preset_options = vec!["Automatic".to_string()];
    preset_options.extend(
        crate::config::LAUNCHER_PANEL_PRESETS
            .iter()
            .map(|preset| preset.label.to_string()),
    );
    let preset = crate::config::launcher_preset_index(&cfg.launcher);
    g.set_launcher_preset_options(strings(preset_options.into_iter()));
    g.set_launcher_preset(preset);
    let preset_name = if preset > 0 {
        crate::config::LAUNCHER_PANEL_PRESETS[(preset - 1) as usize]
            .label
            .to_string()
    } else if preset == 0 {
        "Automatic".to_string()
    } else {
        "Custom".to_string()
    };
    g.set_launcher_preset_name(preset_name.into());
    let cols: Vec<i32> = (0..LAUNCHER_GRID_COLS).collect();
    let rows: Vec<i32> = (0..LAUNCHER_GRID_ROWS).collect();
    g.set_launcher_grid_columns(ModelRc::new(slint::VecModel::from(cols)));
    g.set_launcher_grid_rows(ModelRc::new(slint::VecModel::from(rows)));
    g.set_clock_format(if cfg.clock.format.is_24h() { 1 } else { 0 });
    if let Some(c) = current_calendar() {
        set_calendar_clock(&c.ui, cfg.clock.format.is_24h());
    }
    g.set_clock_sunken(if cfg.clock.sunken { 1 } else { 0 });
    g.set_clock_date(cfg.clock.date.code());
    g.set_showdesktop_icon(cfg.showdesktop.icon.code());
    // The colour of each module's own cell. A clear colour means the bar's
    // colour shows through.
    let tint = |text: &str| -> slint::Color {
        crate::config::parse_color(text)
            .map(|(r, g, b)| slint::Color::from_rgb_u8(r, g, b))
            .unwrap_or_else(|| slint::Color::from_argb_u8(0, 0, 0, 0))
    };
    g.set_launcher_background(tint(&cfg.launcher.background));
    g.set_tasks_background(tint(&cfg.tasks.background));
    g.set_tray_background(tint(&cfg.tray.background));
    g.set_clock_background(tint(&cfg.clock.background));
    g.set_system_background(tint(&cfg.system.background));
    g.set_title_background(tint(&cfg.title.background));
    g.set_title_show_icon(cfg.title.show_icon);
    g.set_tray_style(cfg.tray.style.code());
    g.set_system_style(cfg.system.style.code());
    g.set_volume_style(cfg.volume.style.code());
    g.set_volume_background(tint(&cfg.volume.background));
    g.set_media_source(cfg.media.source.choice());
    g.set_media_style(cfg.media.style.code());
    g.set_media_background(tint(&cfg.media.background));
    g.set_clipboard_items(all.clipboard.items);
    g.set_clipboard_pins(all.clipboard.pins);
    g.set_clipboard_save_recent(all.clipboard.save_recent);
    g.set_alerts_sound(all.alerts.sound);
    g.set_alerts_toast(all.alerts.toast);
    g.set_alerts_snooze(all.alerts.snooze);
    g.set_pet_kind(cfg.pet.kind.code());
    g.set_pet_kinds(strings(
        crate::config::PetKind::ALL
            .iter()
            .map(|kind| kind.label().to_string()),
    ));
    g.set_pet_name(cfg.pet.name.clone().into());
    g.set_pet_size(cfg.pet.size.code());
    g.set_pet_needs(if cfg.pet.needs { 1 } else { 0 });
    g.set_pet_style(cfg.pet.style.code());
    g.set_pet_background(tint(&cfg.pet.background));
    g.set_showdesktop_background(tint(&cfg.showdesktop.background));
    g.set_desktops_names(cfg.desktops.names.join(", ").into());
    g.set_weather_city(cfg.weather.city.clone().into());
    g.set_weather_locations(strings(cfg.weather.locations.iter().cloned()));
    g.set_weather_units(if cfg.weather.units.is_metric() { 1 } else { 0 });
    g.set_weather_provider(cfg.weather.provider.choice());
    g.set_weather_alerts(cfg.weather.alerts);
    g.set_weather_auto_location(cfg.weather.auto_location);
    g.set_weather_refresh(match cfg.weather.refresh {
        ..=15 => 0,
        16..=30 => 1,
        31..=60 => 2,
        _ => 3,
    });
    g.set_weather_style(cfg.weather.style.code());
    g.set_weather_background(tint(&cfg.weather.background));
    g.set_monitor_cpu(cfg.monitor.cpu);
    g.set_monitor_memory(cfg.monitor.memory);
    g.set_monitor_disk(cfg.monitor.disk);
    g.set_monitor_network(cfg.monitor.network);
    g.set_monitor_gpu(cfg.monitor.gpu);
    g.set_monitor_battery(cfg.monitor.battery);
    fill_module_cell(&g, &cfg);
    // The layout the config came from: its row shows the Save button. The
    // Layouts page names the layout in use and marks unsaved changes.
    g.set_current_layout(crate::config::current_layout().unwrap_or_default().into());
    g.set_layout_in_use(crate::config::current_layout_label().into());
    // The Windows mode of the layout in use. A layout based on a pair can
    // follow Windows; a layout with one look picks dark or light. Unchanged
    // built-in layouts set their own mode, so the row shows only when the
    // layout is saved, custom, or a built-in with changes.
    let mut mode_options = vec!["Dark", "Light"];
    if !all.theme.pair.is_empty() {
        mode_options.push("Follow");
    }
    let layout_mode_index = if all.theme.follows_pair() {
        2
    } else if all.layout_windows_mode() == Some(true) {
        1
    } else {
        0
    };
    g.set_layout_mode_options(strings(mode_options.into_iter().map(str::to_string)));
    g.set_layout_mode(layout_mode_index);
    g.set_layout_mode_row(crate::config::layout_customizing());
    g.set_tasks_text(if cfg.tasks.text == crate::config::TasksText::Running {
        0
    } else {
        1
    });
    g.set_tasks_preview(if cfg.tasks.preview == crate::config::TaskPreview::Live {
        1
    } else {
        0
    });
    g.set_tasks_quick_launch(if cfg.tasks.quick_launch { 1 } else { 0 });
    g.set_tasks_style(if cfg.tasks.style == crate::config::TaskStyle::Raised {
        1
    } else {
        0
    });
    g.set_tasks_spacing(cfg.tasks.spacing);
    g.set_tasks_centered(if cfg.tasks.centered { 1 } else { 0 });
    g.set_tasks_zoom(if cfg.tasks.zoom { 1 } else { 0 });
    g.set_tasks_group(if cfg.tasks.group { 1 } else { 0 });
    // The size the task icons show now: the chosen size, or half the bar when
    // the config leaves it automatic.
    g.set_tasks_icon_size(cfg.tasks.icon_logical(cfg.panel.thickness).round() as i32);
    g.set_tasks_only_screen(if cfg.tasks.only_this_screen { 1 } else { 0 });
    // The icon style and where it applies sit in the top-level `[icons]`
    // table. The preview and the looks that follow the bar use the colors of
    // the chosen bar.
    g.set_icons_style(all.icons.style.choice());
    g.set_icons_follow_text(all.icons.follow_text);
    g.set_icons_color(tint(&all.icons.color));
    g.set_icons_dark(tint(&all.icons.dark));
    g.set_icons_light(tint(&all.icons.light));
    g.set_icons_contrast(all.icons.contrast.clamp(
        crate::config::ICON_CONTRAST_MIN,
        crate::config::ICON_CONTRAST_MAX,
    ));
    g.set_icons_presets(strings(
        crate::config::ICON_PRESETS
            .iter()
            .map(|p| p.label.to_string()),
    ));
    g.set_icons_tasks(all.icons.tasks);
    g.set_icons_tray(all.icons.tray);
    g.set_icons_launcher(all.icons.launcher);
    g.set_icons_launcher_button(all.icons.launcher_button);
    let look = all.icons.look(&p.text_color, &p.background);
    let px = (36.0 * s.ui.window().scale_factor()).round() as i32;
    g.set_icons_preview(ModelRc::new(slint::VecModel::from(
        crate::modules::icons::preview_icons(look, px),
    )));
    g.set_icons_preview_bg(slint::Color::from_rgb_u8(r, gr, b));

    // Long lists belong to their pages. Build them only while one is open.
    let page = g.get_page();
    if page >= 10 && page <= g.get_modules().row_count() as i32 + 9 {
        fill_lists(&all);
    }
    if page == 5 {
        fill_wallpaper(&all.wallpaper);
    }
    if page == 4 {
        fill_cursor_list(false);
    }

    // The window's own colours follow the bar too.
    refresh_theme();
    // The bars read the file again, so a change shows at once. The watcher does
    // this too; this call makes sure our own saves are never missed.
    crate::request_reload();
}

/// Update the Windows mode controls of the settings window after Windows
/// changed its light or dark mode.
pub fn refresh_windows_mode_ui() {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    let cfg = crate::config::file_config();
    let mode = if crate::theme::system_light() { 1 } else { 0 };
    if g.get_follow_windows() == cfg.theme.follow_windows && g.get_windows_mode() == mode {
        return;
    }
    g.set_follow_windows(cfg.theme.follow_windows);
    g.set_windows_mode(mode);
    if s.surface.visible() {
        s.surface.queue_pump();
    }
}

/// Update the accent controls of the settings window after the accent color
/// changed: a new wallpaper color, or a layout switch.
pub fn refresh_accent_ui() {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    let cfg = crate::config::file_config();
    let source = crate::config::accent_source_index(cfg.theme.accent_source());
    let (r, gr, b) = crate::theme::accent_rgb();
    let color = slint::Color::from_rgb_u8(r, gr, b);
    if g.get_accent_source() == source && g.get_accent_color() == color {
        return;
    }
    g.set_accent_source(source);
    g.set_accent_color(color);
    if s.surface.visible() {
        s.surface.queue_pump();
    }
}

/// Switch Windows between its dark and light mode, like the Colors page of
/// Windows Settings. A failed switch opens that page instead.
fn switch_windows_mode(target: i32) {
    let want_light = target > 0;
    if want_light == crate::theme::system_light() && want_light == crate::theme::apps_light() {
        refresh_windows_mode_ui();
        return;
    }
    match crate::theme::switch_mode(want_light) {
        Ok(()) => {
            let cfg = crate::config::file_config();
            let follow = cfg.theme.follow_windows;
            let pair = cfg.theme.follows_pair();
            crate::follow_windows_mode();
            refresh_windows_mode_ui();
            let mode = if want_light { "light" } else { "dark" };
            let message = if follow && pair {
                format!("Windows is now in {mode} mode. The layout switched with it.")
            } else if pair {
                format!(
                    "Windows is now in {mode} mode. Turn on Follow Windows mode to switch the layout."
                )
            } else if follow {
                format!("Windows is now in {mode} mode. Load a paired layout to see it switch.")
            } else {
                format!("Windows is now in {mode} mode.")
            };
            note(&message);
        }
        Err(e) => {
            note(&format!(
                "Could not switch the Windows mode: {e} Opening Colors settings."
            ));
            crate::theme::open_color_settings();
        }
    }
}

/// A short line in the sidebar: why a change did not happen, or where a bar
/// moved. The next change clears it.
fn note(text: &str) {
    if let Some(s) = current_settings() {
        s.ui.global::<SettingsState>().set_bar_note(text.into());
        // Show the line before the next mouse move would.
        s.surface.pump();
        s.surface.paint_now();
    }
}

/// True when a bar other than `bar` holds the tray module. The tray works on
/// one bar only.
fn tray_on_other_bar(cfg: &Config, bar: usize) -> bool {
    cfg.bars.iter().enumerate().any(|(i, b)| {
        i != bar
            && b.layout
                .start
                .iter()
                .chain(&b.layout.center)
                .chain(&b.layout.end)
                .any(|item| item.module == "tray")
    })
}

/// The label of a title bar part.
fn titlebar_label(kind: &str) -> String {
    crate::config::TITLEBAR_PARTS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| kind.to_string())
}

/// One title bar part of the editor, in its zone order.
fn titlebar_items(words: &[String]) -> Vec<TitlebarItem> {
    words
        .iter()
        .enumerate()
        .map(|(i, word)| TitlebarItem {
            kind: word.clone().into(),
            label: titlebar_label(word).into(),
            index: i as i32,
        })
        .collect()
}

/// The placed title bar parts of the preview, in preview coordinates. The
/// preview is 426 logical pixels wide and its window body 100 pixels high.
fn preview_parts(custom: &crate::config::TitleBarCustomCfg) -> Vec<PreviewPart> {
    use desktailor_hook::shared;
    const PREVIEW_W: f32 = 426.0;
    const WIN_X: f32 = 16.0;
    const WIN_Y: f32 = 14.0;
    const WIN_W: f32 = PREVIEW_W - 32.0;
    const PAD: i32 = 8;
    let btn_w = custom.button_width.clamp(24, 80);
    let btn_gap = custom.button_gap.clamp(0, 16);
    let thick = custom.thickness.clamp(1, 4) as f32;
    let bar_h = custom.height.clamp(18, 48) as f32;
    let layout = custom.layout();
    let tab = custom.tab.code().clamp(0, 2);
    let tab_w = WIN_W.min(260.0);
    let (cap_x, cap_w) = if tab == 0 {
        (WIN_X, WIN_W)
    } else if tab == 1 {
        (WIN_X, tab_w)
    } else {
        (WIN_X + WIN_W - tab_w, tab_w)
    };
    let area = if tab == 0 {
        (
            WIN_X + thick,
            WIN_Y + thick,
            WIN_X + WIN_W - thick,
            WIN_Y + bar_h - thick,
        )
    } else {
        (cap_x, WIN_Y, cap_x + cap_w, WIN_Y + bar_h)
    };
    let area = (
        area.0.round() as i32,
        area.1.round() as i32,
        area.2.round() as i32,
        area.3.round() as i32,
    );
    let zone = |i: usize| shared::pack_zone(layout[i].iter().map(|s| s.as_str()));
    let (title, parts) =
        shared::layout_titlebar(zone(0), zone(1), zone(2), area, btn_w, btn_gap, PAD);
    let mut placed: Vec<shared::PartRect> = Vec::new();
    if let Some(r) = title {
        placed.push(r);
    }
    placed.extend(parts);
    let mut out = Vec::new();
    for (zone, words) in layout.iter().enumerate() {
        for (i, word) in words.iter().enumerate() {
            let code = shared::part_code(word);
            if let Some(r) = placed.iter().find(|r| r.part == code) {
                out.push(PreviewPart {
                    kind: word.clone().into(),
                    label: titlebar_label(word).into(),
                    x: r.left as f32,
                    y: r.top as f32,
                    width: (r.right - r.left) as f32,
                    height: (r.bottom - r.top) as f32,
                    zone: zone as i32,
                    index: i as i32,
                });
            }
        }
    }
    out
}

/// Put a title bar part in one zone at a place, taking it out of its old place.
fn layout_part_drop(
    zones: &mut [Vec<String>; 3],
    kind: &str,
    zone: i32,
    at: i32,
    from_zone: i32,
    from_index: i32,
) {
    let kind = crate::config::clean_titlebar_part(kind);
    if kind.is_empty() {
        return;
    }
    let mut entry: Option<String> = None;
    if (0..3).contains(&from_zone) && from_index >= 0 {
        let list = &mut zones[from_zone as usize];
        let i = from_index as usize;
        if i < list.len() && list[i] == kind {
            entry = Some(list.remove(i));
        }
    }
    for z in zones.iter_mut() {
        z.retain(|p| p != kind);
    }
    let entry = entry.unwrap_or_else(|| kind.to_string());
    let z = zone.clamp(0, 2) as usize;
    let mut at = at.max(0) as usize;
    if from_zone == z as i32 && from_index >= 0 && (from_index as usize) < at {
        at -= 1;
    }
    let list = &mut zones[z];
    let at = at.min(list.len());
    list.insert(at, entry);
}

/// A title bar part was dropped on the preview: its zone, the place in that
/// zone, and where it came from (zone -1 for a part from the row below).
fn titlebar_layout_drop(kind: &str, zone: i32, at: i32, from_zone: i32, from_index: i32) {
    let cfg = file_config().titlebar.custom;
    let mut zones = cfg.layout();
    layout_part_drop(&mut zones, kind, zone, at, from_zone, from_index);
    let clean = crate::config::clean_titlebar_layout(&zones[0], &zones[1], &zones[2]);
    let path = config_path();
    if let Err(e) = crate::config::set_titlebar_layout(&path, &clean[0], &clean[1], &clean[2]) {
        note(&format!("Could not save the title bar layout: {e}"));
        return;
    }
    push_values();
}

/// A title bar part was dragged off the preview. The close button always stays.
fn titlebar_layout_remove(zone: i32, index: i32) {
    let cfg = file_config().titlebar.custom;
    let mut zones = cfg.layout();
    if !(0..3).contains(&zone) || index < 0 {
        return;
    }
    let list = &mut zones[zone as usize];
    let i = index as usize;
    if i >= list.len() || list[i] == "close" {
        return;
    }
    list.remove(i);
    let clean = crate::config::clean_titlebar_layout(&zones[0], &zones[1], &zones[2]);
    let path = config_path();
    if let Err(e) = crate::config::set_titlebar_layout(&path, &clean[0], &clean[1], &clean[2]) {
        note(&format!("Could not save the title bar layout: {e}"));
        return;
    }
    push_values();
}

/// One module on the mini bar, or in the list of modules to add. `index` is the
/// place in its region, so a spacer is known apart from other spacers.
fn mini_items(items: &[ItemCfg]) -> Vec<MiniItem> {
    items
        .iter()
        .enumerate()
        .map(|(i, item)| MiniItem {
            kind: item.module.clone().into(),
            label: mini_label(item).into(),
            index: i as i32,
        })
        .collect()
}

/// The name a module block shows. A spacer shows its size too, because several
/// spacers can be on the bar.
fn mini_label(item: &ItemCfg) -> String {
    let title = module_title(&item.module);
    if item.module != "spacer" {
        return title;
    }
    match item.resolved_size() {
        crate::layout::Size::Fixed(v) => format!("{title} {v}"),
        crate::layout::Size::Fill => format!("{title} fill"),
    }
}

/// The three module lists of the config file, as the file writes them.
type Tables = (
    Vec<(String, String)>,
    Vec<(String, String)>,
    Vec<(String, String)>,
);

fn layout_tables(cfg: &BarCfg) -> Tables {
    let conv = |items: &Vec<ItemCfg>| {
        items
            .iter()
            .map(|item| (item.module.clone(), size_literal(item)))
            .collect()
    };
    (
        conv(&cfg.layout.start),
        conv(&cfg.layout.center),
        conv(&cfg.layout.end),
    )
}

/// A module's size as the config file writes it.
fn size_literal(item: &ItemCfg) -> String {
    match &item.size {
        Some(SizeSpec::Px(v)) => v.to_string(),
        Some(SizeSpec::Keyword(k)) => quoted(k),
        None => "48".to_string(),
    }
}

/// A module that is new to the bar: a size that suits it.
fn default_item(kind: &str) -> (String, String) {
    (
        kind.to_string(),
        crate::modules::default_size(kind).to_string(),
    )
}

/// Take a module out of one region.
fn take_out(list: &mut Vec<(String, String)>, kind: &str) {
    list.retain(|(name, _)| name != kind);
}

/// A module was dropped on the mini bar: 0 start, 1 middle, 2 end, at the
/// place `at` in that region. A module that was already on the bar moves; a
/// new one keeps its own size.
fn layout_drop(kind: &str, zone: i32, at: i32, from_zone: i32, from_index: i32) {
    let all = file_config();
    if kind == "tray" && tray_on_other_bar(&all, settings_bar()) {
        note("The tray can be on one bar only.");
        return;
    }
    let cfg = settings_bar_cfg(&all);
    let (mut start, mut center, mut end) = layout_tables(&cfg);
    drop_into(
        &mut start,
        &mut center,
        &mut end,
        kind,
        zone,
        at,
        from_zone,
        from_index,
    );
    save_layout(&start, &center, &end);
}

/// Scroll a settings page by a few lines. The arrows of the page's scroll bar
/// call this: the page moves with the wheel and with a drag, and Slint offers
/// no other way to move it. The point is inside the page, right of the sidebar.
fn scroll_page(lines: i32) {
    let Some(s) = current_settings() else {
        return;
    };
    let scale = s.surface.dpi().max(96) as f32 / 96.0;
    let x = ((150.0 + SETTINGS_W as f32) / 2.0 * scale) as i32;
    let y = (SETTINGS_H as f32 / 2.0 * scale) as i32;
    // A positive count scrolls up, as the wheel does.
    s.surface.pointer_scrolled(x, y, lines);
}

/// Scroll the sidebar list by a few lines. The arrows of its scroll bar call
/// this. The point is in the list below the search box, inside the sidebar.
fn scroll_side(lines: i32) {
    let Some(s) = current_settings() else {
        return;
    };
    let scale = s.surface.dpi().max(96) as f32 / 96.0;
    let x = (75.0 * scale) as i32;
    let y = ((40.0 + (SETTINGS_H as f32 - 40.0) / 2.0) * scale) as i32;
    s.surface.pointer_scrolled(x, y, lines);
}

/// Copy another bar onto the one the page shows: its modules, and every setting
/// that its look depends on, but not its edge. The buttons of "Copy bar from"
/// list the other bars, in file order.
fn copy_bar_from(source: i32) {
    let all = file_config();
    let to = settings_bar();
    let others: Vec<usize> = (0..all.bars.len()).filter(|i| *i != to).collect();
    let Some(&from) = others.get(source.max(0) as usize) else {
        return;
    };
    let path = config_path();
    match crate::config::copy_bar(&path, from, to) {
        Ok(tray_left) => {
            push_values();
            if tray_left {
                note("Bar copied. The tray stays on one bar, so it was not copied.");
            }
        }
        Err(e) => crate::warn!("settings: could not copy the bar: {e}"),
    }
}

/// True when the Layouts page asks for a copy of the layout on every screen.
fn layout_all_screens() -> bool {
    current_settings()
        .map(|s| s.ui.global::<SettingsState>().get_layout_all_screens())
        .unwrap_or(false)
}

/// Put copies of a just-loaded layout on the other screens when the box is on.
/// Returns how many bars were added.
fn spread_layout() -> usize {
    if !layout_all_screens() {
        return 0;
    }
    let screens = crate::monitor_count().max(1);
    if screens <= 1 {
        return 0;
    }
    match crate::config::spread_bars_to_screens(screens) {
        Ok(n) => n,
        Err(e) => {
            crate::warn!("settings: could not copy the layout to the other screens: {e}");
            0
        }
    }
}

/// Save the whole setup under the name typed in the box.
/// The word beside the launcher icon. Kept out of `write_option`: the box can
/// hold quotes or spaces, and the file needs a proper string.
fn launcher_label(text: &str) {
    let label = text.trim().to_string();
    let path = config_path();
    let value = quoted(&label);
    if let Err(e) = crate::config::set_value(&path, settings_bar(), "launcher", "label", &value) {
        crate::warn!("settings: could not save the launcher word: {e}");
        return;
    }
    push_values();
}

/// Save the current setup back into the layout it came from. The settings
/// window shows this button on that layout only.
fn layout_save_over(index: i32) {
    let names = crate::config::layout_names();
    let Some(name) = names.get(index.max(0) as usize) else {
        return;
    };
    if crate::config::current_layout().as_deref() != Some(name.as_str()) {
        note("A change is saved only into the layout in use.");
        return;
    }
    match crate::config::save_layout(name) {
        Ok(clean) => {
            push_values();
            note(&format!("Saved the layout \"{clean}\"."));
        }
        Err(e) => note(&format!("Could not save the layout: {e}")),
    }
}

/// Save the desktops names typed in the box (comma separated).
fn desktops_names(text: &str) {
    let names: Vec<String> = text.split(',').map(|s| s.trim().to_string()).collect();
    let cfg = settings_bar_cfg(&file_config());
    if names == cfg.desktops.names {
        return;
    }
    let path = config_path();
    if let Err(e) = crate::config::set_bar_list(&path, settings_bar(), "desktops", "names", &names)
    {
        note(&format!("Could not save the desktop names: {e}"));
        return;
    }
    push_values();
}

/// The place the weather comes from. Saved when Enter is pressed in the box:
/// a name, or a zip code in the United States. The place is shared, so every
/// weather module changes to it.
fn weather_city(text: &str) {
    let city = text.trim();
    let city = if city.is_empty() { "New York" } else { city };
    write_weather("city", &quoted(city));
}

/// The pet's name typed in the box. Enter saves it, and every pet module on
/// every bar shows the same pet.
fn pet_name(text: &str) {
    let name: String = text
        .trim()
        .chars()
        .take(crate::config::PET_NAME_MAX)
        .collect();
    let name = if name.is_empty() {
        crate::config::file_config()
            .pet
            .kind
            .default_name()
            .to_string()
    } else {
        name
    };
    write_pet("name", &quoted(&name));
}

/// Use a saved place, from the settings page or the module's menu. Every
/// weather module changes to it.
pub fn use_weather_place(city: &str) -> Result<(), String> {
    let city = city.trim();
    if city.is_empty() {
        return Ok(());
    }
    crate::config::set_weather_value(&config_path(), "city", &quoted(city))?;
    // The settings window can be open behind the module's menu: show the new
    // place in its box too.
    if current_settings().is_some() {
        push_values();
    }
    Ok(())
}

/// Add the place in the box to the saved places.
fn save_weather_location() {
    let cfg = file_config();
    let city = cfg.weather.city.trim().to_string();
    if city.is_empty() {
        return;
    }
    let mut places = cfg.weather.locations.clone();
    if places.iter().any(|p| p.eq_ignore_ascii_case(&city)) {
        return;
    }
    if places.len() >= crate::config::WEATHER_LOCATIONS_MAX {
        note("The saved places are full. Forget one first.");
        return;
    }
    places.push(city);
    match crate::config::set_weather_places(&config_path(), &places) {
        Ok(()) => push_values(),
        Err(e) => note(&format!("Could not save the place: {e}")),
    }
}

/// Use one of the saved places.
fn use_saved_weather_location(index: i32) {
    let cfg = file_config();
    let Some(city) = cfg.weather.locations.get(index.max(0) as usize).cloned() else {
        return;
    };
    if let Err(e) = use_weather_place(&city) {
        note(&format!("Could not change the place: {e}"));
    }
}

/// Forget one of the saved places. The place in use stays.
fn forget_weather_location(index: i32) {
    let cfg = file_config();
    let mut places = cfg.weather.locations.clone();
    if index < 0 || index as usize >= places.len() {
        return;
    }
    places.remove(index as usize);
    match crate::config::set_weather_places(&config_path(), &places) {
        Ok(()) => push_values(),
        Err(e) => note(&format!("Could not save the places: {e}")),
    }
}

/// Write the shared wallpaper settings, then show them.
fn save_wallpaper(cfg: &WallpaperCfg) {
    if let Err(e) = crate::config::set_wallpaper(&config_path(), cfg) {
        note(&format!("Could not save the wallpaper: {e}"));
        return;
    }
    // The wallpaper belongs to the program, not to a bar: the next reload
    // needs no bar setup.
    crate::mark_program_save();
    push_values();
}

/// Which screen the wallpaper page is changing: 0 is all screens, 1 and up are
/// one screen's own setting.
fn wallpaper_target() -> i32 {
    current_settings()
        .map(|s| s.ui.global::<SettingsState>().get_wallpaper_target())
        .unwrap_or(0)
        .max(0)
}

/// A change to one screen's picture, built-in preset, color or mode.
enum WallpaperChange {
    Mode(WallpaperMode),
    /// Setting a picture also switches the screen to Picture mode.
    Picture(String),
    /// Setting a built-in wallpaper also switches to Picture mode.
    Preset(String),
    /// Setting a color also switches the screen to Solid color mode.
    Color(String),
    /// One screen's own style. Span belongs to all screens.
    Style(WallpaperStyle),
}

/// Per-screen settings offer Picture and Solid color; Slideshow belongs to
/// all screens.
fn screen_mode(mode: WallpaperMode) -> WallpaperMode {
    match mode {
        WallpaperMode::Slideshow => WallpaperMode::Picture,
        other => other,
    }
}

/// Per-screen settings offer every style except Span, which belongs to all
/// screens.
fn screen_style(style: WallpaperStyle) -> WallpaperStyle {
    match style {
        WallpaperStyle::Span => WallpaperStyle::Fill,
        other => other,
    }
}

fn set_wallpaper_field(target: i32, change: WallpaperChange) {
    let mut cfg = file_config().wallpaper;
    if target <= 0 {
        match &change {
            WallpaperChange::Mode(mode) => cfg.mode = *mode,
            WallpaperChange::Picture(picture) => {
                cfg.picture = picture.clone();
                cfg.preset.clear();
                cfg.mode = WallpaperMode::Picture;
            }
            WallpaperChange::Preset(preset) => {
                cfg.preset = preset.clone();
                cfg.picture.clear();
                cfg.mode = WallpaperMode::Picture;
            }
            WallpaperChange::Color(color) => {
                cfg.color = color.clone();
                cfg.mode = WallpaperMode::Solid;
            }
            WallpaperChange::Style(style) => cfg.style = *style,
        }
    } else {
        if !cfg.monitors.iter().any(|m| m.monitor == target) {
            cfg.monitors.push(WallpaperMonitorCfg {
                monitor: target,
                mode: screen_mode(cfg.mode),
                picture: cfg.picture.clone(),
                preset: cfg.preset.clone(),
                color: cfg.color.clone(),
                style: screen_style(cfg.style),
            });
        }
        if let Some(own) = cfg.monitors.iter_mut().find(|m| m.monitor == target) {
            match &change {
                WallpaperChange::Mode(mode) => own.mode = screen_mode(*mode),
                WallpaperChange::Picture(picture) => {
                    own.picture = picture.clone();
                    own.preset.clear();
                    own.mode = WallpaperMode::Picture;
                }
                WallpaperChange::Preset(preset) => {
                    own.preset = preset.clone();
                    own.picture.clear();
                    own.mode = WallpaperMode::Picture;
                }
                WallpaperChange::Color(color) => {
                    own.color = color.clone();
                    own.mode = WallpaperMode::Solid;
                }
                WallpaperChange::Style(style) => own.style = screen_style(*style),
            }
        }
    }
    save_wallpaper(&cfg);
}

/// One cached folder listing of pictures.
struct FolderEntry {
    folder: String,
    at: std::time::Instant,
    files: Vec<PathBuf>,
}

/// Folder listings kept for the wallpaper page. The page never reads a folder
/// on the UI thread; a short-lived list is reused and a new one is read in the
/// background.
static FOLDER_LIST: Mutex<Vec<FolderEntry>> = Mutex::new(Vec::new());
static FOLDER_LOADING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static FOLDER_ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const FOLDER_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(5);

thread_local! {
    static FOLDER_POLL: RefCell<slint::Timer> = RefCell::new(slint::Timer::default());
}

/// The pictures in a folder, from the cache when it is fresh. On a miss it
/// starts a background read and gives None; the poll timer calls the page
/// again when the read is done. A stale list is given at once and refreshed.
fn folder_files(folder: &str) -> Option<Vec<PathBuf>> {
    let key = folder.trim().to_string();
    if key.is_empty() {
        return Some(Vec::new());
    }
    let stale = {
        let list = FOLDER_LIST.lock().unwrap_or_else(|e| e.into_inner());
        match list.iter().find(|entry| entry.folder == key) {
            Some(entry) if entry.at.elapsed() < FOLDER_MAX_AGE => return Some(entry.files.clone()),
            Some(entry) => Some(entry.files.clone()),
            None => None,
        }
    };
    let mut loading = FOLDER_LOADING.lock().unwrap_or_else(|e| e.into_inner());
    if !loading.contains(&key) {
        loading.push(key.clone());
        drop(loading);
        FOLDER_ACTIVE.fetch_add(1, Ordering::SeqCst);
        FOLDER_POLL.with(|timer| {
            timer.borrow().start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(40),
                poll_folder_list,
            );
        });
        let worker_key = key.clone();
        std::thread::spawn(move || {
            let files = crate::modules::wallpaper::list_pictures(&worker_key);
            {
                let mut list = FOLDER_LIST.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = list.iter_mut().find(|e| e.folder == worker_key) {
                    entry.at = std::time::Instant::now();
                    entry.files = files;
                } else {
                    if list.len() >= 4 {
                        list.remove(0);
                    }
                    list.push(FolderEntry {
                        folder: worker_key.clone(),
                        at: std::time::Instant::now(),
                        files,
                    });
                }
            }
            FOLDER_LOADING
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|f| *f != worker_key);
            FOLDER_ACTIVE.fetch_sub(1, Ordering::SeqCst);
        });
    }
    stale
}

/// A folder read finished: show the new picture rows when the wallpaper page
/// is open, and stop the timer when no read is left.
fn poll_folder_list() {
    if FOLDER_ACTIVE.load(Ordering::SeqCst) > 0 {
        return;
    }
    FOLDER_POLL.with(|timer| timer.borrow().stop());
    let Some(s) = current_settings() else {
        return;
    };
    // A read that ends after the window closes must not fill the grids again.
    if !s.surface.visible() || s.ui.global::<SettingsState>().get_page() != 5 {
        return;
    }
    let cfg = file_config().wallpaper;
    fill_wallpaper(&cfg);
}

/// The wallpaper page shows the shared settings, or the chosen screen's own
/// setting when it has one. The thumbnail grids are built only while the page
/// is open.
fn fill_wallpaper(cfg: &WallpaperCfg) {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    let screens = crate::monitor_count().max(1);
    // One screen has only the shared setting: there is no per-screen choice.
    let target = if screens > 1 {
        g.get_wallpaper_target().clamp(0, screens)
    } else {
        0
    };
    g.set_wallpaper_target(target);
    let mut targets = vec!["All screens".to_string()];
    targets.extend(crate::monitor_names());
    g.set_wallpaper_targets(strings(targets.into_iter()));
    let own = if target > 0 {
        cfg.monitors.iter().find(|m| m.monitor == target)
    } else {
        None
    };
    let (mode, picture, preset, color, style) = match own {
        Some(m) => (
            screen_mode(m.mode),
            m.picture.as_str(),
            m.preset.as_str(),
            m.color.as_str(),
            screen_style(m.style),
        ),
        None if target == 0 => (
            cfg.mode,
            cfg.picture.as_str(),
            cfg.preset.as_str(),
            cfg.color.as_str(),
            cfg.style,
        ),
        None => (
            screen_mode(cfg.mode),
            cfg.picture.as_str(),
            cfg.preset.as_str(),
            cfg.color.as_str(),
            screen_style(cfg.style),
        ),
    };
    g.set_wallpaper_custom(own.is_some());
    g.set_wallpaper_mode(mode.choice());
    g.set_wallpaper_picture(picture.to_string().into());
    let tint = crate::config::parse_color(color)
        .map(|(r, gr, b)| slint::Color::from_rgb_u8(r, gr, b))
        .unwrap_or_else(|| slint::Color::from_rgb_u8(0x2B, 0x4C, 0x7E));
    g.set_wallpaper_color(tint);
    g.set_wallpaper_style(style.choice());
    g.set_wallpaper_folder(cfg.folder.clone().into());
    g.set_wallpaper_picture_folder(cfg.picture_folder.clone().into());
    g.set_wallpaper_include_presets(cfg.include_presets);
    g.set_wallpaper_interval(cfg.interval);
    g.set_wallpaper_random(if cfg.random { 1 } else { 0 });

    if g.get_page() != 5 {
        return;
    }
    let mut preset_rows: Vec<WallpaperChoice> = Vec::new();
    let mut thumb_rows: Vec<WallpaperChoice> = Vec::new();
    let mut sources: Vec<(u8, usize, ThumbSource)> = Vec::new();
    let mut status = String::new();
    let builtin_count = crate::modules::wallpaper::PRESETS.len();
    match mode {
        WallpaperMode::Picture => {
            // Make the full built-in images in the background, so applying one
            // from the grid does not wait for its drawing.
            crate::modules::wallpaper::warm_presets();
            for (slug, name) in crate::modules::wallpaper::PRESETS {
                let index = preset_rows.len();
                preset_rows.push(WallpaperChoice {
                    name: (*name).into(),
                    image: slint::Image::default(),
                    selected: preset == *slug,
                });
                sources.push((0, index, ThumbSource::Preset((*slug).to_string())));
            }
            let folder = cfg.picture_folder.trim();
            let loaded = folder_files(folder);
            let files = loaded.clone().unwrap_or_default();
            if folder.is_empty() {
                status = "Choose a folder to show its pictures here.".to_string();
            } else if loaded.is_none() {
                status = "Reading pictures...".to_string();
            } else if files.is_empty() {
                status = "No pictures in this folder.".to_string();
            } else {
                let current = std::path::Path::new(picture.trim());
                for file in files.iter().take(60) {
                    let selected = !picture.trim().is_empty() && file == current;
                    let name = file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let index = thumb_rows.len();
                    thumb_rows.push(WallpaperChoice {
                        name: name.into(),
                        image: slint::Image::default(),
                        selected,
                    });
                    sources.push((1, index, ThumbSource::Picture(file.clone())));
                }
                status = format!(
                    "{} pictures{}",
                    files.len(),
                    if files.len() > 60 {
                        ", showing the first 60"
                    } else {
                        ""
                    }
                );
            }
        }
        WallpaperMode::Slideshow => {
            let folder = cfg.folder.trim();
            let loaded = folder_files(folder);
            let files = loaded.clone().unwrap_or_default();
            if folder.is_empty() && !cfg.include_presets {
                status = "Choose a folder for the slideshow.".to_string();
            } else if folder.is_empty() {
                status = format!("{builtin_count} built-in wallpapers");
            } else if loaded.is_none() {
                status = "Reading pictures...".to_string();
            } else if files.is_empty() {
                status = if cfg.include_presets {
                    format!("No pictures in this folder. {builtin_count} built-in wallpapers are included.")
                } else {
                    "No pictures in this folder.".to_string()
                };
            } else {
                for file in files.iter().take(60) {
                    let name = file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let index = thumb_rows.len();
                    thumb_rows.push(WallpaperChoice {
                        name: name.into(),
                        image: slint::Image::default(),
                        selected: false,
                    });
                    sources.push((1, index, ThumbSource::Picture(file.clone())));
                }
                let mut text = format!(
                    "{} pictures{}",
                    files.len(),
                    if files.len() > 60 {
                        ", showing the first 60"
                    } else {
                        ""
                    }
                );
                if cfg.include_presets {
                    text.push_str(&format!(" and {builtin_count} built-in wallpapers"));
                }
                status = text;
            }
            if cfg.include_presets {
                for (slug, name) in crate::modules::wallpaper::PRESETS {
                    let index = thumb_rows.len();
                    thumb_rows.push(WallpaperChoice {
                        name: (*name).into(),
                        image: slint::Image::default(),
                        selected: false,
                    });
                    sources.push((1, index, ThumbSource::Preset((*slug).to_string())));
                }
            }
        }
        WallpaperMode::Solid => {}
    }
    g.set_wallpaper_presets(ModelRc::new(slint::VecModel::from(preset_rows.clone())));
    g.set_wallpaper_thumbs(ModelRc::new(slint::VecModel::from(thumb_rows.clone())));
    g.set_wallpaper_status(status.into());
    start_thumbnail_job(preset_rows, thumb_rows, sources);
}

/// Where a thumbnail image comes from: a built-in drawing or a folder picture.
enum ThumbSource {
    Preset(String),
    Picture(PathBuf),
}

struct ThumbShared {
    queue: Mutex<ThumbQueue>,
}

struct ThumbQueue {
    done: bool,
    items: Vec<(u8, usize, Option<PathBuf>)>,
}

/// The newest thumbnail job. Older jobs stop when a new one starts.
static THUMB_GENERATION: AtomicU64 = AtomicU64::new(0);

struct WallpaperThumbs {
    timer: slint::Timer,
    shared: Option<Arc<ThumbShared>>,
    presets: Vec<WallpaperChoice>,
    thumbs: Vec<WallpaperChoice>,
}

thread_local! {
    static WALLPAPER_THUMBS: RefCell<WallpaperThumbs> = RefCell::new(WallpaperThumbs {
        timer: slint::Timer::default(),
        shared: None,
        presets: Vec::new(),
        thumbs: Vec::new(),
    });
}

/// Stop the thumbnail job and drop the rows it fills. Called when the settings
/// window closes, so no timer or late picture fills the grids again.
fn stop_thumbnail_job() {
    THUMB_GENERATION.fetch_add(1, Ordering::Relaxed);
    WALLPAPER_THUMBS.with(|cell| {
        let mut job = cell.borrow_mut();
        job.timer.stop();
        job.shared = None;
        job.presets.clear();
        job.thumbs.clear();
    });
}

/// Stop the old job and make the thumbnails on a background thread. The page
/// shows the tiles at once and fills their images a few at a time, so the
/// window keeps moving while pictures are prepared.
fn start_thumbnail_job(
    presets: Vec<WallpaperChoice>,
    thumbs: Vec<WallpaperChoice>,
    sources: Vec<(u8, usize, ThumbSource)>,
) {
    let generation = THUMB_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    WALLPAPER_THUMBS.with(|cell| {
        let mut job = cell.borrow_mut();
        job.presets = presets;
        job.thumbs = thumbs;
        job.timer.stop();
        job.shared = None;
    });
    if sources.is_empty() {
        return;
    }
    let shared = Arc::new(ThumbShared {
        queue: Mutex::new(ThumbQueue {
            done: false,
            items: Vec::new(),
        }),
    });
    WALLPAPER_THUMBS.with(|cell| {
        let mut job = cell.borrow_mut();
        job.shared = Some(shared.clone());
        job.timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(15),
            poll_thumbnails,
        );
    });
    std::thread::spawn(move || {
        for (grid, index, source) in sources {
            if THUMB_GENERATION.load(Ordering::Relaxed) != generation {
                break;
            }
            let path = match source {
                ThumbSource::Preset(slug) => crate::modules::wallpaper::preset_thumb_file(&slug),
                ThumbSource::Picture(path) => crate::modules::wallpaper::picture_thumb_file(&path),
            };
            shared
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .items
                .push((grid, index, path));
        }
        shared.queue.lock().unwrap_or_else(|e| e.into_inner()).done = true;
    });
}

/// Take a few ready thumbnails and put them into the grids.
fn poll_thumbnails() {
    let mut preset_rows: Option<Vec<WallpaperChoice>> = None;
    let mut thumb_rows: Option<Vec<WallpaperChoice>> = None;
    WALLPAPER_THUMBS.with(|cell| {
        let mut job = cell.borrow_mut();
        let Some(shared) = job.shared.clone() else {
            job.timer.stop();
            return;
        };
        let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        let done = queue.done && queue.items.is_empty();
        let take = queue.items.len().min(6);
        let items: Vec<(u8, usize, Option<PathBuf>)> = queue.items.drain(..take).collect();
        drop(queue);
        let mut p_changed = false;
        let mut t_changed = false;
        for (grid, index, path) in items {
            let image = match path {
                Some(path) => crate::modules::wallpaper::thumb_image(&path),
                None => slint::Image::default(),
            };
            if grid == 0 {
                if let Some(row) = job.presets.get_mut(index) {
                    row.image = image;
                    p_changed = true;
                }
            } else if let Some(row) = job.thumbs.get_mut(index) {
                row.image = image;
                t_changed = true;
            }
        }
        if p_changed {
            preset_rows = Some(job.presets.clone());
        }
        if t_changed {
            thumb_rows = Some(job.thumbs.clone());
        }
        if done {
            job.timer.stop();
            job.shared = None;
        }
    });
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    if let Some(rows) = preset_rows {
        g.set_wallpaper_presets(ModelRc::new(slint::VecModel::from(rows)));
    }
    if let Some(rows) = thumb_rows {
        g.set_wallpaper_thumbs(ModelRc::new(slint::VecModel::from(rows)));
    }
}

fn wallpaper_color(text: &str) {
    let target = wallpaper_target();
    set_wallpaper_field(target, WallpaperChange::Color(text.to_string()));
}

fn wallpaper_folder(text: &str) {
    let mut cfg = file_config().wallpaper;
    cfg.folder = text.trim().to_string();
    save_wallpaper(&cfg);
}

fn wallpaper_picture_folder(text: &str) {
    let mut cfg = file_config().wallpaper;
    cfg.picture_folder = text.trim().to_string();
    save_wallpaper(&cfg);
}

/// Slideshow mode also plays the built-in wallpapers.
fn wallpaper_include_presets(on: bool) {
    let mut cfg = file_config().wallpaper;
    if cfg.include_presets == on {
        return;
    }
    cfg.include_presets = on;
    save_wallpaper(&cfg);
}

/// Browse for the folder whose thumbnails Picture mode shows.
fn wallpaper_browse_picture_folder() {
    let Some(s) = current_settings() else {
        return;
    };
    if let Some(path) = pick_paths(s.surface.hwnd, true).into_iter().next() {
        wallpaper_picture_folder(&path.to_string_lossy());
    }
}

/// Browse for a slideshow folder.
fn wallpaper_browse_folder() {
    let Some(s) = current_settings() else {
        return;
    };
    if let Some(path) = pick_paths(s.surface.hwnd, true).into_iter().next() {
        wallpaper_folder(&path.to_string_lossy());
    }
}

/// Click one of the built-in wallpaper thumbnails.
fn wallpaper_choose_preset(index: i32) {
    let Some((slug, _)) = crate::modules::wallpaper::PRESETS.get(index.max(0) as usize) else {
        return;
    };
    let target = wallpaper_target();
    set_wallpaper_field(target, WallpaperChange::Preset((*slug).to_string()));
}

/// Click one of the picture thumbnails. In Slideshow mode the grid is only a
/// look at the folder, so a click changes nothing.
fn wallpaper_choose_thumb(index: i32) {
    let cfg = file_config().wallpaper;
    let target = wallpaper_target();
    let mode = if target == 0 {
        cfg.mode
    } else {
        cfg.monitors
            .iter()
            .find(|m| m.monitor == target)
            .map(|m| screen_mode(m.mode))
            .unwrap_or_else(|| screen_mode(cfg.mode))
    };
    if mode != WallpaperMode::Picture || !(0..60).contains(&index) {
        return;
    }
    let files = crate::modules::wallpaper::list_pictures(&cfg.picture_folder);
    let Some(path) = files.get(index as usize) else {
        return;
    };
    set_wallpaper_field(
        target,
        WallpaperChange::Picture(path.to_string_lossy().into_owned()),
    );
}

/// Make the chosen screen follow the all-screens setting again.
fn wallpaper_clear_override() {
    let target = wallpaper_target();
    if target <= 0 {
        return;
    }
    let mut cfg = file_config().wallpaper;
    cfg.monitors.retain(|m| m.monitor != target);
    save_wallpaper(&cfg);
}

fn cursor_preview_image(pixels: &crate::cursor::PreviewPixels) -> slint::Image {
    let mut buffer =
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(pixels.width, pixels.height);
    buffer.make_mut_bytes().copy_from_slice(&pixels.rgba);
    slint::Image::from_rgba8(buffer)
}

/// One cursor row as a background job found it, before it becomes a Slint
/// image on the UI thread.
struct CursorRawRow {
    name: String,
    preview: Option<Arc<crate::cursor::PreviewPixels>>,
}

struct CursorResult {
    generation: u64,
    builtin: Vec<CursorRawRow>,
    installed: Vec<CursorRawRow>,
    current: String,
}

static CURSOR_GENERATION: AtomicU64 = AtomicU64::new(0);
static CURSOR_RESULT: Mutex<Option<CursorResult>> = Mutex::new(None);

thread_local! {
    static CURSOR_JOB: RefCell<slint::Timer> = RefCell::new(slint::Timer::default());
}

/// The cursor page: the built-in sets, the schemes installed on this computer
/// and the scheme in use. The registry read, cursor parsing and PNG decoding
/// happen on a background thread, so the page never pauses while it loads.
fn fill_cursor_list(refresh: bool) {
    let Some(s) = current_settings() else {
        return;
    };
    if s.ui.global::<SettingsState>().get_page() != 4 {
        return;
    }
    let generation = CURSOR_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    CURSOR_JOB.with(|timer| {
        timer.borrow().start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(30),
            poll_cursor_job,
        );
    });
    std::thread::spawn(move || {
        if refresh {
            crate::cursor::refresh();
        }
        if CURSOR_GENERATION.load(Ordering::Relaxed) != generation {
            return;
        }
        let rows = |list: Vec<crate::cursor::Scheme>| -> Vec<CursorRawRow> {
            list.into_iter()
                .map(|scheme| CursorRawRow {
                    name: scheme.name,
                    preview: scheme
                        .preview
                        .as_deref()
                        .and_then(crate::cursor::preview_pixels),
                })
                .collect()
        };
        let builtin = rows(crate::cursor::builtins());
        let installed = rows(crate::cursor::installed());
        let current = crate::cursor::current_name();
        if CURSOR_GENERATION.load(Ordering::Relaxed) != generation {
            return;
        }
        *CURSOR_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(CursorResult {
            generation,
            builtin,
            installed,
            current,
        });
    });
}

/// Put a finished cursor job into the page.
fn poll_cursor_job() {
    let Some(result) = CURSOR_RESULT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    else {
        return;
    };
    if result.generation != CURSOR_GENERATION.load(Ordering::Relaxed) {
        return; // a newer job is on its way
    }
    CURSOR_JOB.with(|timer| timer.borrow().stop());
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    if g.get_page() != 4 {
        return;
    }
    let rows = |rows: Vec<CursorRawRow>| -> Vec<CursorRow> {
        rows.into_iter()
            .map(|row| CursorRow {
                name: row.name.into(),
                preview: row
                    .preview
                    .as_deref()
                    .map(cursor_preview_image)
                    .unwrap_or_default(),
            })
            .collect()
    };
    let builtin = rows(result.builtin);
    let installed = rows(result.installed);
    g.set_cursor_builtin(ModelRc::new(slint::VecModel::from(builtin)));
    g.set_cursor_installed(ModelRc::new(slint::VecModel::from(installed)));
    g.set_cursor_current(result.current.into());
    s.surface.pump();
}

/// Apply one cursor scheme from the page. Windows changes every pointer at
/// once, and the choice is saved with the layout.
fn apply_cursor(name: &str) {
    let clean = name.trim().to_string();
    match crate::cursor::apply_named(&clean) {
        Ok(()) => {
            if let Err(e) = crate::config::set_cursors_value(&config_path(), &clean) {
                note(&format!("Could not save the cursor choice: {e}"));
            }
            fill_cursor_list(false);
            if let Some(s) = current_settings() {
                s.surface.pump();
                s.surface.paint_now();
            }
        }
        Err(e) => {
            fill_cursor_list(false);
            note(&format!("Could not change the cursor: {e}"));
        }
    }
}

/// Read the list of schemes again.
fn refresh_cursors() {
    fill_cursor_list(true);
    if let Some(s) = current_settings() {
        s.surface.pump();
        s.surface.paint_now();
    }
}

/// Open the log file from the About page.
fn open_log() {
    if let Err(e) = crate::log::open_log() {
        crate::warn!("could not open the log: {e}");
    }
}

/// Copy the short system info block for a bug report, and say so on the
/// About page.
fn copy_system_info() {
    let info = crate::log::system_info();
    crate::modules::clipboard::copy_text(&info);
    if let Some(s) = current_settings() {
        s.ui.global::<SettingsState>()
            .set_about_note("System info copied to the clipboard.".into());
        s.surface.pump();
    }
}

/// Put the About page's version and update state into the window.
fn push_about() {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    g.set_app_version(format!("Version {}", crate::update::current_version()).into());
    if UPDATE_CHECKING.load(Ordering::SeqCst) {
        g.set_update_status("Checking for updates...".into());
    } else {
        g.set_update_status(crate::update::status_text().into());
    }
    g.set_update_ready(crate::update::available().is_some());
}

/// The result of a background update check, once it is done.
static UPDATE_CHECK: Mutex<Option<String>> = Mutex::new(None);
/// True while a background update check runs, so a second click waits.
static UPDATE_CHECKING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static UPDATE_CHECK_POLL: RefCell<slint::Timer> = RefCell::new(slint::Timer::default());
}

/// The Check for updates button on the About page: ask GitHub in the
/// background, so the settings window keeps working while it waits.
fn check_updates() {
    if UPDATE_CHECKING.swap(true, Ordering::SeqCst) {
        return;
    }
    *UPDATE_CHECK.lock().unwrap_or_else(|e| e.into_inner()) = None;
    push_about();
    if let Some(s) = current_settings() {
        s.surface.pump();
        s.surface.paint_now();
    }
    std::thread::spawn(|| {
        let text = crate::update::check_now();
        *UPDATE_CHECK.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    });
    UPDATE_CHECK_POLL.with(|timer| {
        timer.borrow().start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            poll_update_check,
        );
    });
}

/// Show the result of the background update check when it is ready.
fn poll_update_check() {
    let result = UPDATE_CHECK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if result.is_none() {
        return;
    }
    UPDATE_CHECKING.store(false, Ordering::SeqCst);
    UPDATE_CHECK_POLL.with(|timer| timer.borrow().stop());
    push_about();
    if let Some(s) = current_settings() {
        s.surface.pump();
        s.surface.paint_now();
    }
}

/// The result of a background update download, once it is done.
static UPDATE_INSTALL: Mutex<Option<Result<(), String>>> = Mutex::new(None);
/// True while a background update download runs, so a second click waits.
static UPDATE_INSTALLING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static UPDATE_INSTALL_POLL: RefCell<slint::Timer> = RefCell::new(slint::Timer::default());
}

/// The Download and install button: fetch the release in the background, so
/// the settings window does not freeze while a startup download holds the
/// update files. A small helper restarts the program after this one exits.
fn install_update() {
    if UPDATE_INSTALLING.swap(true, Ordering::SeqCst) {
        return;
    }
    *UPDATE_INSTALL.lock().unwrap_or_else(|e| e.into_inner()) = None;
    note("Downloading the update. The program starts again when it is ready.");
    std::thread::spawn(|| {
        let result = crate::update::install();
        *UPDATE_INSTALL.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
    });
    UPDATE_INSTALL_POLL.with(|timer| {
        timer.borrow().start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            poll_update_install,
        );
    });
}

/// Show the result of the background update download when it is ready.
fn poll_update_install() {
    let result = UPDATE_INSTALL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    let Some(result) = result else {
        return;
    };
    UPDATE_INSTALLING.store(false, Ordering::SeqCst);
    UPDATE_INSTALL_POLL.with(|timer| timer.borrow().stop());
    match result {
        Ok(()) => crate::quit_for_update(),
        Err(e) => note(&format!("Could not install the update: {e}")),
    }
}

fn layout_save(name: &str) {
    match crate::config::save_layout(name) {
        Ok(clean) => {
            // The name stays in the box, so it is clear what was saved.
            push_values();
            note(&format!("Saved the layout \"{clean}\"."));
        }
        Err(e) => note(&format!("Could not save the layout: {e}")),
    }
}

/// Export the layout in use, the saved layouts, panel layouts, title bars,
/// wallpapers and pointer sets into one pack file the user picks.
fn export_pack() {
    let Some(s) = current_settings() else {
        return;
    };
    let Some(path) = pick_pack_save(s.surface.hwnd) else {
        return;
    };
    // The layout in use goes in as it is now, also when it has changes that
    // were never saved into a layout file.
    let name = crate::config::layout_in_use_name();
    let current = std::fs::read(crate::config::config_path()).ok();
    let active = current.as_deref().map(|text| (name.as_str(), text));
    match crate::pack::export_file(&crate::config::config_dir(), &path, active) {
        Ok(count) => note(&format!("Exported {count} file(s) into the layout pack.")),
        Err(e) => note(&format!("Could not export the layout pack: {e}")),
    }
}

/// Add the items of a layout pack file the user picks to the saved items,
/// then show the new lists.
fn import_pack() {
    let Some(s) = current_settings() else {
        return;
    };
    let Some(path) = pick_pack_open(s.surface.hwnd) else {
        return;
    };
    match crate::pack::import_file(&crate::config::config_dir(), &path) {
        Ok(summary) => {
            push_values();
            refresh_cursors();
            let mut text = format!("Imported {} file(s) from the layout pack.", summary.files);
            if summary.skipped > 0 {
                text.push_str(&format!(" {} file(s) were skipped.", summary.skipped));
            }
            note(&text);
        }
        Err(e) => note(&format!("Could not import the layout pack: {e}")),
    }
}

fn export_backup() {
    let Some(s) = current_settings() else {
        return;
    };
    let Some(path) = pick_backup_save(s.surface.hwnd) else {
        return;
    };
    // Save a playlist change that still waits on the saver thread.
    crate::player::flush();
    match crate::pack::export_backup(&crate::config::config_dir(), &path) {
        Ok(count) => note(&format!("Backed up {count} file(s) into the settings backup.")),
        Err(e) => note(&format!("Could not back up the settings: {e}")),
    }
}

fn import_backup() {
    let Some(s) = current_settings() else {
        return;
    };
    let Some(path) = pick_backup_open(s.surface.hwnd) else {
        return;
    };
    // Finish any playlist save first, so the restored files stay in place.
    crate::player::flush();
    match crate::pack::import_backup(&crate::config::config_dir(), &path) {
        Ok(summary) => {
            crate::player::reload_saved();
            crate::config::refresh_baseline();
            crate::request_reload();
            let mut text = format!("Restored {} file(s) from the settings backup.", summary.files);
            if summary.skipped > 0 {
                text.push_str(&format!(" {} file(s) were skipped.", summary.skipped));
            }
            layout_applied(&text);
        }
        Err(e) => note(&format!("Could not restore the settings backup: {e}")),
    }
}

fn layout_load(index: i32) {
    let names = crate::config::layout_names();
    let Some(name) = names.get(index.max(0) as usize) else {
        return;
    };
    match crate::config::load_layout(name) {
        Ok(clean) => {
            let copied = spread_layout();
            // A layout with one look puts Windows in the mode it is for, the
            // same as a built-in layout of that mode. A paired layout has no
            // mode of its own and follows Windows.
            if let Some(light) = crate::config::file_config().layout_windows_mode() {
                apply_layout_windows_mode(&clean, light);
            }
            let message = if copied > 0 {
                format!("Loaded the layout \"{clean}\" on every screen.")
            } else {
                format!("Loaded the layout \"{clean}\".")
            };
            layout_applied(&message);
        }
        Err(e) => note(&format!("Could not load the layout: {e}")),
    }
}

/// Put Windows in the mode a layout is for when it is not there yet: dark for
/// a dark look, light for a light look. A paired layout has no mode of its own
/// and follows Windows.
pub(crate) fn apply_layout_windows_mode(name: &str, light: bool) {
    if crate::theme::system_light() == light && crate::theme::apps_light() == light {
        return;
    }
    if let Err(e) = crate::theme::switch_mode(light) {
        crate::warn!("could not switch the Windows mode for layout {name}: {e}");
    }
}

fn layout_builtin(index: i32) {
    match crate::config::load_builtin(index.max(0) as usize) {
        Ok(name) => {
            if let Some(light) = crate::config::builtin_layout_mode(&name) {
                apply_layout_windows_mode(&name, light);
            }
            let copied = spread_layout();
            let message = if copied > 0 {
                format!("Loaded \"{name}\" on every screen. Your pins and tray lists stayed.")
            } else {
                format!("Loaded \"{name}\". Your pins and tray lists stayed.")
            };
            layout_applied(&message);
        }
        Err(e) => note(&format!("Could not load the layout: {e}")),
    }
}

/// Save the time-of-day schedule and show the rows the file now holds.
fn save_schedule_rows(rows: &[ScheduleEntry]) {
    let path = config_path();
    let result = crate::config::set_schedule(&path, rows);
    push_values();
    if let Err(e) = result {
        note(&format!("Could not save the schedule: {e}"));
    }
}

/// Add a schedule row from the clock-like add row: hour (0..23), minute
/// (0..59), the place of the layout in the layout list, and the mode choice
/// (0 dark, 1 light, 2 Windows, 3 layout).
fn schedule_add(hour: i32, minute: i32, target: i32, mode: i32) {
    let targets = crate::schedule::targets();
    let Some(pick) = targets
        .get(target.max(0) as usize)
        .cloned()
        .or_else(crate::schedule::default_target)
    else {
        return;
    };
    let time = crate::config::format_schedule_time(
        hour.clamp(0, 23) as u8,
        minute.clamp(0, 59) as u8,
    );
    let mut rows = file_config().schedule;
    rows.push(ScheduleEntry {
        time,
        layout: pick.layout,
        builtin: pick.builtin,
        mode: crate::config::schedule_mode_word(mode).to_string(),
    });
    save_schedule_rows(&rows);
}

/// Give one schedule row a Windows mode choice: 0 dark, 1 light, 2 Windows
/// (the mode Windows has now), 3 layout (the mode the layout asks for).
fn schedule_set_mode(index: i32, mode: i32) {
    let mut rows = file_config().schedule;
    let i = index.max(0) as usize;
    let Some(row) = rows.get_mut(i) else {
        return;
    };
    row.mode = crate::config::schedule_mode_word(mode).to_string();
    save_schedule_rows(&rows);
}

fn schedule_remove(index: i32) {
    let mut rows = file_config().schedule;
    let index = index.max(0) as usize;
    if index >= rows.len() {
        return;
    }
    rows.remove(index);
    save_schedule_rows(&rows);
}

/// Open the time editor of one schedule row with its time filled in, or
/// close it when it is already open.
fn schedule_begin_edit(index: i32) {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    if g.get_schedule_edit() == index {
        g.set_schedule_edit(-1);
        g.set_schedule_edit_menu(0);
        if s.surface.visible() {
            s.surface.pump();
        }
        return;
    }
    let rows = file_config().schedule;
    let Some(row) = rows.get(index.max(0) as usize) else {
        return;
    };
    let Some((h, m)) = crate::config::parse_schedule_time(&row.time) else {
        return;
    };
    g.set_schedule_edit(index);
    g.set_schedule_edit_hour(h as i32);
    g.set_schedule_edit_minute(m as i32);
    g.set_schedule_edit_menu(0);
    g.set_schedule_layout_open(-1);
    if s.surface.visible() {
        s.surface.pump();
    }
}

/// Set the time of one schedule row from its time editor. The rows sort
/// again by time after the save.
fn schedule_set_time(index: i32, hour: i32, minute: i32) {
    let mut rows = file_config().schedule;
    let i = index.max(0) as usize;
    let Some(row) = rows.get_mut(i) else {
        return;
    };
    row.time = crate::config::format_schedule_time(
        hour.clamp(0, 23) as u8,
        minute.clamp(0, 59) as u8,
    );
    save_schedule_rows(&rows);
}

/// Give one schedule row the layout at `target` in the layout list.
fn schedule_set_layout(index: i32, target: i32) {
    let mut rows = file_config().schedule;
    let i = index.max(0) as usize;
    let targets = crate::schedule::targets();
    let Some(pick) = targets.get(target.max(0) as usize).cloned() else {
        return;
    };
    let Some(row) = rows.get_mut(i) else {
        return;
    };
    row.layout = pick.layout;
    row.builtin = pick.builtin;
    save_schedule_rows(&rows);
}

/// Pick the Windows mode of the layout in use. Dark and Light set Windows to
/// that mode when the layout is loaded. Follow Windows switches between the
/// dark and light halves of the paired layout it is based on.
fn layout_mode(index: i32) {
    let cfg = crate::config::file_config();
    let has_pair = !cfg.theme.pair.is_empty();
    let mode = match index {
        0 => "dark",
        1 => "light",
        2 if has_pair => "follow",
        _ => return,
    };
    let path = config_path();
    if let Err(e) = crate::config::set_layout_windows_mode(&path, mode) {
        note(&format!("Could not save the Windows mode: {e}"));
        return;
    }
    // Following Windows takes the half of the Windows mode set now. The layout
    // stays marked as changed until it is saved.
    if mode == "follow" && cfg.theme.follow_windows {
        let (system_light, apps_light) = crate::theme::modes();
        if let Err(e) = crate::config::set_pair_side(&path, system_light, apps_light) {
            crate::warn!("settings: could not set the paired layout look: {e}");
        }
    }
    push_values();
}

fn layout_file_remove(index: i32) {
    let names = crate::config::layout_names();
    let Some(name) = names.get(index.max(0) as usize) else {
        return;
    };
    match crate::config::remove_layout(name) {
        Ok(clean) => {
            push_values();
            note(&format!("Removed the layout \"{clean}\"."));
        }
        Err(e) => note(&format!("Could not remove the layout: {e}")),
    }
}

/// A layout put another set of bars in the file: the pages of the old bars are
/// gone, so the window forgets the chosen bar and stays on the Options page,
/// where the layout was picked. The bars start again from the file.
pub(crate) fn layout_applied(message: &str) {
    layout_applied_to(message, true);
}

/// The same as `layout_applied` for a layout that the schedule loaded: the
/// settings window stays on the page the user has open, and keeps the chosen
/// bar (clamped to the bars of the new layout). A page that no longer exists
/// goes back to the bar page in `push_values`.
pub(crate) fn schedule_layout_applied(message: &str) {
    layout_applied_to(message, false);
}

fn layout_applied_to(message: &str, show_layouts: bool) {
    if let Some(s) = current_settings() {
        let g = s.ui.global::<SettingsState>();
        if show_layouts {
            g.set_bar(0);
            g.set_page(2);
            g.set_spacer_zone(-1);
            g.set_spacer_index(-1);
        }
    }
    // The layout names its own mouse pointer set: apply it now. An empty or
    // unknown name puts the Windows default cursors back.
    let scheme = crate::config::file_config().cursors.scheme;
    if let Err(e) = crate::cursor::apply_named(&scheme) {
        crate::warn!("settings: could not apply the layout's cursor set: {e}");
    }
    // The menus and the open lists showed the old bars.
    hide();
    push_values();
    note(message);
}

/// Open the settings window on the page of a module, for the bar that was in
/// use: the module's right-click menu asks for it.
pub fn show_module_page(kind: &str) {
    select_bar(crate::active_bar() as i32);
    show_settings();
    open_module(kind);
    // Show the new page before the pointer moves again.
    if let Some(s) = current_settings() {
        s.surface.pump();
    }
}

/// Show the settings page of a module the user clicked on the mini bar.
fn open_module(kind: &str) {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    // The wallpaper module shares the program's wallpaper page.
    if kind == "wallpaper" {
        g.set_page(5);
        refresh_lists();
        return;
    }
    let kinds = g.get_module_kinds();
    for i in 0..kinds.row_count() {
        if kinds.row_data(i).is_some_and(|k| k.as_str() == kind) {
            g.set_page(i as i32 + 10);
            refresh_lists();
            return;
        }
    }
}

/// Every app the launcher knows, loaded once. The launcher reads them at
/// startup, so the settings window does not read the Start menu again.
fn all_apps() -> Vec<apps::App> {
    APP_LIST.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache
            .get_or_insert_with(|| {
                crate::modules::launcher::apps_for_settings().unwrap_or_else(apps::all_apps)
            })
            .clone()
    })
}

/// A pinned entry or a tray key as a list shows it: its file name.
fn short_label(entry: &str) -> String {
    let name = entry.rsplit(['\\', '/']).next().unwrap_or(entry);
    let name = name
        .strip_suffix(".lnk")
        .or_else(|| name.strip_suffix(".exe"))
        .unwrap_or(name);
    name.to_string()
}

fn strings(items: impl Iterator<Item = String>) -> ModelRc<slint::SharedString> {
    ModelRc::new(slint::VecModel::from(
        items
            .map(|s| s.into())
            .collect::<Vec<slint::SharedString>>(),
    ))
}

/// The config as the file holds it now, so a quick series of changes does not
/// lose one.
fn file_config() -> Config {
    crate::config::file_config()
}

/// The bar the settings window shows. Clamped to the bars the file holds.
fn settings_bar() -> usize {
    let last = file_config().bars.len().saturating_sub(1);
    let chosen = current_settings()
        .map(|s| s.ui.global::<SettingsState>().get_bar())
        .unwrap_or(0)
        .max(0) as usize;
    chosen.min(last)
}

/// The settings of that bar.
fn settings_bar_cfg(cfg: &Config) -> BarCfg {
    cfg.bars.get(settings_bar()).cloned().unwrap_or_default()
}

/// Fill the launcher page: the pinned apps, and every app.
fn fill_launcher_lists(cfg: &BarCfg) {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    let pinned = cfg.launcher.pinned.clone();
    // A pinned entry shows its app name: a Store app is saved by an id, which
    // is not a name.
    let apps = all_apps();
    let label = |entry: &String| -> String {
        let entry = entry.trim();
        if entry == "-" || entry == "---" {
            return "— separator —".to_string();
        }
        if let Some(rest) = entry.strip_prefix('@') {
            if let Some((name, _)) = rest.split_once('|') {
                return format!("@{} (folder)", name.trim());
            }
        }
        if let Some((title, _)) = entry.split_once('|') {
            if !title.trim().is_empty() {
                return title.trim().to_string();
            }
        }
        apps.iter()
            .find(|app| app.path.to_string_lossy() == entry)
            .map(|app| app.title.clone())
            .unwrap_or_else(|| short_label(entry))
    };
    g.set_pinned(strings(pinned.iter().map(label)));
    PINNED.with(|p| *p.borrow_mut() = pinned.clone());
    fill_app_rows(&g, cfg);
}

/// The app list: every app, kept to the search text. Hidden items (readme
/// and uninstaller files) are left out.
fn fill_app_rows(g: &SettingsState, cfg: &BarCfg) {
    let query = APP_FILTER.with(|f| f.borrow().clone());
    let query = query.trim().to_lowercase();
    let pinned = &cfg.launcher.pinned;
    let mut rows: Vec<apps::App> = Vec::new();
    for app in all_apps() {
        if app.hidden {
            continue;
        }
        if !query.is_empty() && !app.title.to_lowercase().contains(&query) {
            continue;
        }
        rows.push(app);
    }
    g.set_app_rows(strings(rows.iter().map(|app| app.title.clone())));
    let flags: Vec<bool> = rows
        .iter()
        .map(|app| pinned.iter().any(|p| *p == app.path.to_string_lossy()))
        .collect();
    g.set_app_pinned(ModelRc::new(slint::VecModel::from(flags)));
    APP_ROWS.with(|r| *r.borrow_mut() = rows);
}

/// Fill the tray page: every icon the tray holds, and whether it is hidden.
fn fill_tray_rows(cfg: &BarCfg) {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    let mut labels: Vec<String> = Vec::new();
    let mut hidden: Vec<bool> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for (label, key, _) in crate::modules::tray::icons_for_settings() {
        hidden.push(cfg.tray.hidden.contains(&key));
        labels.push(label);
        keys.push(key);
    }
    // A key that is hidden in the file but not in the tray right now still
    // gets a row, so it can come back.
    for key in &cfg.tray.hidden {
        if keys.iter().any(|k| k == key) {
            continue;
        }
        labels.push(short_label(key));
        hidden.push(true);
        keys.push(key.clone());
    }
    // Sort by name, so hiding an icon does not move the rows around.
    let mut rows: Vec<(String, bool, String)> = labels
        .into_iter()
        .zip(hidden)
        .zip(keys)
        .map(|((label, hidden), key)| (label, hidden, key))
        .collect();
    rows.sort_by_key(|(label, _, _)| label.to_lowercase());
    let labels: Vec<String> = rows.iter().map(|(label, _, _)| label.clone()).collect();
    let hidden: Vec<bool> = rows.iter().map(|(_, hidden, _)| *hidden).collect();
    let keys: Vec<String> = rows.into_iter().map(|(_, _, key)| key).collect();
    g.set_tray_rows(strings(labels.into_iter()));
    g.set_tray_hidden(ModelRc::new(slint::VecModel::from(hidden)));
    TRAY_KEYS.with(|k| *k.borrow_mut() = keys);
}

/// Fill every module list from one config.
fn fill_lists(cfg: &Config) {
    // The module pages belong to the chosen bar.
    let bar = settings_bar_cfg(cfg);
    fill_launcher_lists(&bar);
    fill_tray_rows(&bar);
    fill_task_rows(&bar);
}

/// Refresh both lists. The sidebar and the mini bar call this when a module
/// page opens, because the tray icons change while the window is open.
fn refresh_lists() {
    let cfg = file_config();
    // The module, cursor and wallpaper pages build their content only when open.
    if let Some(s) = current_settings() {
        let g = s.ui.global::<SettingsState>();
        match g.get_page() {
            4 => fill_cursor_list(false),
            5 => fill_wallpaper(&cfg.wallpaper),
            6 => push_about(),
            page if page >= 10 && page <= g.get_modules().row_count() as i32 + 9 => {
                fill_lists(&cfg);
                fill_module_cell(&g, &settings_bar_cfg(&cfg));
            }
            _ => {}
        }
    }
}

/// Fill the shared Style and Background rows of the open module page. The
/// rows show only for modules that have no rows of their own for these.
fn fill_module_cell(g: &SettingsState, cfg: &BarCfg) {
    let page = g.get_page();
    if page < 10 {
        return;
    }
    let kinds = g.get_module_kinds();
    let Some(kind) = kinds.row_data(page as usize - 10) else {
        return;
    };
    let kind = kind.as_str();
    let own = matches!(
        kind,
        "launcher" | "tasks" | "clock" | "tray" | "system" | "volume" | "weather" | "pet" | "media"
    );
    let shared = matches!(
        kind,
        "title"
            | "monitor"
            | "desktops"
            | "showdesktop"
            | "keyboard"
            | "calendar"
            | "recycle"
            | "stopwatch"
            | "notes"
            | "clipboard"
            | "keepawake"
    );
    g.set_module_has_frame(shared && !own);
    g.set_module_has_background(shared && kind != "title" && kind != "showdesktop");
    g.set_module_style(cfg.frame(kind).code());
    g.set_module_background(
        crate::config::parse_color(cfg.module_background(kind).unwrap_or(""))
            .map(|(r, gr, b)| slint::Color::from_rgb_u8(r, gr, b))
            .unwrap_or_else(|| slint::Color::from_argb_u8(0, 0, 0, 0)),
    );
}

/// True while the settings window is on screen.
fn settings_visible() -> bool {
    current_settings().is_some_and(|s| s.surface.visible())
}

/// Show a source picked from the media module's menu on an open settings
/// window.
pub fn refresh_media_source(source: crate::config::MediaSource) {
    if let Some(s) = current_settings() {
        s.ui.global::<SettingsState>()
            .set_media_source(source.choice());
        s.surface.pump();
    }
}

/// Refresh the module pages after a change outside the settings window: a pin
/// from the app list or the task list, a tray drag.
pub fn refresh_module_lists() {
    if !settings_visible() {
        return;
    }
    // The page shows the chosen bar, whatever bar made the change.
    fill_lists(&file_config());
    // Draw the new rows at once: the mouse is on the bar or the list that made
    // the change, so no move over the settings window would follow.
    if let Some(s) = current_settings() {
        s.surface.pump();
        s.surface.paint_now();
    }
}

/// Fill the tasks page: the pinned task buttons.
fn fill_task_rows(cfg: &BarCfg) {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    let pinned = cfg.tasks.pinned.clone();
    g.set_task_pinned(strings(pinned.iter().map(|entry| short_label(entry))));
    TASK_PINNED.with(|p| *p.borrow_mut() = pinned);
}

/// Take one pinned program off the task list.
fn unpin_task(index: i32) {
    let entry = TASK_PINNED.with(|p| p.borrow().get(index.max(0) as usize).cloned());
    let Some(entry) = entry else {
        return;
    };
    let cfg = settings_bar_cfg(&file_config());
    let mut pinned = cfg.tasks.pinned.clone();
    pinned.retain(|p| *p != entry);
    let path = config_path();
    // The task list's pins are shared by every bar.
    if let Err(e) = crate::config::set_task_pins(&path, &pinned) {
        crate::warn!("settings: could not save the pinned task buttons: {e}");
        return;
    }
    push_values();
}

/// Pin or unpin one of the apps the page lists.
fn toggle_pin(index: i32) {
    let Some(app) = APP_ROWS.with(|r| r.borrow().get(index.max(0) as usize).cloned()) else {
        return;
    };
    let path = app.path.to_string_lossy().into_owned();
    let cfg = settings_bar_cfg(&file_config());
    let mut pinned = cfg.launcher.pinned.clone();
    if let Some(at) = pinned.iter().position(|p| *p == path) {
        pinned.remove(at);
    } else {
        pinned.push(path);
    }
    save_launcher_list("pinned", &pinned);
}

/// Take one pinned app off the bar.
fn unpin_app(index: i32) {
    let entry = PINNED.with(|p| p.borrow().get(index.max(0) as usize).cloned());
    let Some(entry) = entry else {
        return;
    };
    let cfg = settings_bar_cfg(&file_config());
    let mut pinned = cfg.launcher.pinned.clone();
    pinned.retain(|p| *p != entry);
    save_launcher_list("pinned", &pinned);
}

/// The text the app list is filtered by.
fn filter_apps(query: &str) {
    APP_FILTER.with(|f| *f.borrow_mut() = query.to_string());
    refresh_apps();
}

/// Show the app list again, after a search or the "hidden only" switch.
fn refresh_apps() {
    let Some(s) = current_settings() else {
        return;
    };
    let cfg = settings_bar_cfg(&file_config());
    fill_app_rows(&s.ui.global::<SettingsState>(), &cfg);
}

/// Hide or show one tray icon.
fn toggle_tray(index: i32) {
    let key = TRAY_KEYS.with(|k| k.borrow().get(index.max(0) as usize).cloned());
    let Some(key) = key else {
        return;
    };
    let cfg = settings_bar_cfg(&file_config());
    let mut hidden = cfg.tray.hidden.clone();
    if hidden.contains(&key) {
        hidden.retain(|k| *k != key);
    } else {
        hidden.push(key);
    }
    let path = config_path();
    // The tray is one, so its hidden list is shared by the whole program.
    if let Err(e) = crate::config::set_shared_lists(&path, "tray", &[("hidden", hidden)]) {
        crate::warn!("settings: could not save the hidden icons: {e}");
        return;
    }
    push_values();
}

/// Save one `[launcher]` list, then show the values the file now holds.
fn save_launcher_list(key: &str, entries: &[String]) {
    let path = config_path();
    // The launcher's lists are shared by every bar.
    if let Err(e) = crate::config::set_launcher_list(&path, key, entries) {
        crate::warn!("settings: could not save the launcher {key}: {e}");
        return;
    }
    push_values();
}

/// One region of the bar.
fn region_mut<'a>(
    start: &'a mut Vec<(String, String)>,
    center: &'a mut Vec<(String, String)>,
    end: &'a mut Vec<(String, String)>,
    zone: i32,
) -> &'a mut Vec<(String, String)> {
    match zone {
        0 => start,
        1 => center,
        _ => end,
    }
}

/// Put a module in one region, taking it out of the others first. A module that
/// is already on the bar keeps its size; a new one gets a size that suits it.
/// Any region can hold a module that fills the bar.
// Nine values: the three regions, the module, its two places, and the two
// numbers that say where it came from. A struct would only move them about.
#[allow(clippy::too_many_arguments)]
fn drop_into(
    start: &mut Vec<(String, String)>,
    center: &mut Vec<(String, String)>,
    end: &mut Vec<(String, String)>,
    kind: &str,
    zone: i32,
    at: i32,
    from_zone: i32,
    from_index: i32,
) {
    // Take the module out of its old place. A spacer is known by its place,
    // because several can be on the bar; every other module by its name.
    let mut entry = None;
    if from_zone >= 0 && from_index >= 0 {
        let from = region_mut(&mut *start, &mut *center, &mut *end, from_zone);
        let at = from_index as usize;
        if at < from.len() && from[at].0 == kind {
            entry = Some(from.remove(at));
        }
    }
    if kind != "spacer" {
        for list in [&mut *start, &mut *center, &mut *end] {
            take_out(list, kind);
        }
    }
    let entry = entry.unwrap_or_else(|| default_item(kind));
    // The module lands where the pointer is, not at the end of the region. A
    // module that moves right inside its own region shifts one place left when
    // it leaves, so the place it was given moves with it.
    let mut at = at.max(0) as usize;
    if from_zone == zone && from_index >= 0 && (from_index as usize) < at {
        at -= 1;
    }
    let list = region_mut(start, center, end, zone);
    let at = at.min(list.len());
    list.insert(at, entry);
}

/// A module was dragged off the mini bar.
fn layout_remove(zone: i32, index: i32) {
    let all = file_config();
    let cfg = settings_bar_cfg(&all);
    let (mut start, mut center, mut end) = layout_tables(&cfg);
    let list = region_mut(&mut start, &mut center, &mut end, zone);
    let at = index.max(0) as usize;
    // The gear opens this window. The last one stays on a bar, or there would
    // be no way back to the settings.
    if list.get(at).is_some_and(|(name, _)| name == "system") && system_modules(&all) <= 1 {
        crate::warn!("settings: the last System module stays; it opens this window");
        return;
    }
    if at < list.len() {
        list.remove(at);
    }
    save_layout(&start, &center, &end);
}

/// How many gear (System) modules the bars show, all bars together. The
/// settings window opens from that module, so one must always stay.
fn system_modules(cfg: &Config) -> usize {
    cfg.bars
        .iter()
        .map(|bar| {
            bar.layout
                .start
                .iter()
                .chain(&bar.layout.center)
                .chain(&bar.layout.end)
                .filter(|item| item.module == "system")
                .count()
        })
        .sum()
}

/// The size of the spacer the user picked on the mini bar.
fn set_spacer_size(size: i32) {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    let (zone, index) = (g.get_spacer_zone(), g.get_spacer_index());
    let cfg = settings_bar_cfg(&file_config());
    let (mut start, mut center, mut end) = layout_tables(&cfg);
    let list = region_mut(&mut start, &mut center, &mut end, zone);
    if let Some(entry) = list.get_mut(index.max(0) as usize) {
        if entry.0 == "spacer" {
            entry.1 = size.clamp(0, 4000).to_string();
        }
    }
    save_layout(&start, &center, &end);
}

/// Write the three regions, then show what the file now holds. The bar reloads
/// the file on its own, so the change shows at once.
fn save_layout(start: &[(String, String)], center: &[(String, String)], end: &[(String, String)]) {
    let path = config_path();
    if let Err(e) = crate::config::set_layout(&path, settings_bar(), start, center, end) {
        crate::warn!("settings: could not save the layout: {e}");
        return;
    }
    push_values();
}

/// A module's name as the sidebar shows it. Unknown names are capitalised.
fn module_title(kind: &str) -> String {
    if let Some(title) = crate::modules::title(kind) {
        return title.to_string();
    }
    let mut title = kind.to_string();
    if let Some(first) = kind.get(0..1) {
        title.replace_range(0..1, &first.to_uppercase());
    }
    title
}

/// The settings window shows another bar.
fn select_bar(index: i32) {
    let last = file_config().bars.len().saturating_sub(1) as i32;
    if let Some(s) = current_settings() {
        s.ui.global::<SettingsState>().set_bar(index.clamp(0, last));
    }
    push_values();
}

/// Add a bar after the last one, on a screen edge no bar uses: a launcher, a
/// clock and a gear. Each screen has four edges, so four bars fit on a screen.
fn add_bar() {
    let all = file_config();
    let Some((screen, edge)) = all.free_spot(crate::monitor_count()) else {
        note("Every edge of every screen has a bar. Remove one to add another.");
        return;
    };
    // The first number no bar uses: a bar that was removed leaves its number
    // free, and two bars must never have the same name.
    let mut number = 1;
    while all
        .bars
        .iter()
        .any(|b| b.panel.name.trim() == format!("Bar {number}"))
    {
        number += 1;
    }
    let name = format!("Bar {number}");
    let path = config_path();
    // The taskbar choice belongs to the program: the new bar takes the one the
    // bars use now, so adding a bar never changes how the taskbar behaves.
    let taskbar = all
        .bars
        .iter()
        .map(|b| b.panel.hide_native_taskbar)
        .fold(TaskbarMode::Off, crate::strictest);
    if let Err(e) = crate::config::add_bar(&path, &name, edge, screen, taskbar) {
        crate::warn!("settings: could not add a bar: {e}");
        return;
    }
    // Show the new bar at once.
    if let Some(s) = current_settings() {
        s.ui.global::<SettingsState>()
            .set_bar(all.bars.len() as i32);
    }
    push_values();
    let where_ = if screen == 1 {
        format!("{name} is on the {}.", edge.title())
    } else {
        format!("{name} is on the {} of screen {screen}.", edge.title())
    };
    note(&where_);
}

/// Remove the bar the page shows. The last bar stays, and so does the bar that
/// holds the only gear.
fn remove_bar() {
    let all = file_config();
    if all.bars.len() <= 1 {
        return;
    }
    let index = settings_bar();
    let Some(bar) = all.bars.get(index) else {
        return;
    };
    let gear_here = bar
        .layout
        .start
        .iter()
        .chain(&bar.layout.center)
        .chain(&bar.layout.end)
        .any(|item| item.module == "system");
    if gear_here && system_modules(&all) <= 1 {
        crate::warn!("settings: the last System module stays; it opens this window");
        note("This bar keeps its gear: it is the only one. Put a System module on another bar first.");
        return;
    }
    let path = config_path();
    if let Err(e) = crate::config::remove_bar(&path, index) {
        crate::warn!("settings: could not remove the bar: {e}");
        return;
    }
    if let Some(s) = current_settings() {
        s.ui.global::<SettingsState>()
            .set_bar(index.saturating_sub(1) as i32);
    }
    push_values();
}

/// The bar's new name, from the name field. An empty name is not allowed.
fn rename_bar(name: &str) {
    // The name is saved as typed. Trimming it here would take the space away
    // as soon as it is typed at the end of the name, because the window is
    // filled from the file after every save.
    if name.trim().is_empty() {
        // A name of only spaces is no name: put the file's name back.
        push_values();
        return;
    }
    let path = config_path();
    if let Err(e) = crate::config::set_value(&path, settings_bar(), "panel", "name", &quoted(name))
    {
        crate::warn!("settings: could not save the name: {e}");
        return;
    }
    // Only the list of names in the sidebar changes. The name field keeps the
    // text as typed, spaces and all.
    if let Some(s) = current_settings() {
        let all = file_config();
        s.ui.global::<SettingsState>()
            .set_bar_names(strings(all.bars.iter().map(|b| b.panel.name.clone())));
    }
}

/// Pick the screen edge of the bar the page shows. Two bars on one screen may
/// not share an edge, so a bar on that screen that holds it moves to the edge
/// this one leaves. A bar on another screen keeps its edge.
fn choose_edge(value: i32) {
    let all = file_config();
    let index = settings_bar();
    let Some(bar) = all.bars.get(index) else {
        return;
    };
    let old = bar.panel.edge;
    let new = Edge::from_choice(value);
    if old == new {
        return;
    }
    let path = config_path();
    let other = all
        .bars
        .iter()
        .enumerate()
        .find(|(i, b)| {
            *i != index && b.panel.edge == new && b.panel.monitor.max(1) == bar.panel.monitor.max(1)
        })
        .map(|(i, b)| (i, b.panel.name.clone()));
    if let Some((other, _)) = &other {
        if let Err(e) =
            crate::config::set_value(&path, *other, "panel", "edge", &quoted(old.word()))
        {
            crate::warn!("settings: could not move the other bar: {e}");
            return;
        }
    }
    write_panel_option("edge", &quoted(new.word()));
    if let Some((_, name)) = other {
        note(&format!("{name} moved to the {}.", old.title()));
    }
}

/// The Windows taskbar belongs to the program: the choice goes into every bar,
/// so all bars hide it the same way.
fn choose_taskbar(value: i32) {
    let text = match value {
        0 => "off",
        1 => "autohide",
        _ => "full",
    };
    let value = quoted(text);
    let path = config_path();
    let count = file_config().bars.len();
    for bar in 0..count {
        if let Err(e) = crate::config::set_value(&path, bar, "panel", "hide_native_taskbar", &value)
        {
            crate::warn!("settings: could not save the taskbar setting: {e}");
            return;
        }
    }
    push_values();
}

/// A string as the config file writes it.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Save one value in one section, then show the values the file now holds.
fn write_option(section: &str, key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_value(&path, settings_bar(), section, key, value) {
        crate::warn!("settings: could not save {key}: {e}");
        return;
    }
    push_values();
}

/// Save one value of the shared weather settings, then show the values the
/// file now holds. Every bar's weather module follows.
fn write_weather(key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_weather_value(&path, key, value) {
        crate::warn!("settings: could not save the weather {key}: {e}");
        return;
    }
    push_values();
}

/// Save one value of the shared media settings, then show the values the
/// file now holds. Every bar's media module follows.
fn write_media(key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_media_value(&path, key, value) {
        crate::warn!("settings: could not save the media {key}: {e}");
        return;
    }
    push_values();
}

/// Save one value of the shared icon settings, then show the values the file
/// now holds. The task list and the tray follow.
fn write_icons(key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_icons_value(&path, key, value) {
        crate::warn!("settings: could not save the icon {key}: {e}");
        return;
    }
    push_values();
}

/// Save several values of the shared icon settings in one write, such as a
/// color preset, then show the values the file now holds.
fn write_icons_many(values: &[(&str, &str)]) {
    let path = config_path();
    if let Err(e) = crate::config::set_icons_values(&path, values) {
        crate::warn!("settings: could not save the icon settings: {e}");
        return;
    }
    push_values();
}

/// Save one value of the shared timer and alarm notice settings, then show the
/// values the file now holds.
fn write_alerts(key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_alerts_value(&path, key, value) {
        crate::warn!("settings: could not save the alert {key}: {e}");
        return;
    }
    push_values();
}

/// Save one value of the shared pet settings, then show the values the file
/// now holds. Every pet module follows.
fn write_pet(key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_pet_value(&path, key, value) {
        crate::warn!("settings: could not save the pet {key}: {e}");
        return;
    }
    push_values();
}

/// Save one value of the shared clipboard settings, then show the values the
/// file now holds. Every clipboard module follows.
fn write_clipboard(key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_clipboard_value(&path, key, value) {
        crate::warn!("settings: could not save the clipboard {key}: {e}");
        return;
    }
    push_values();
}

/// Pick island mode for the settings bar: a capsule close to the edge. The
/// modules that show a peek in the closed capsule (media, volume and
/// weather), the stopwatch and the monitor go in the middle by default; the
/// clock and the gear stay at the end. A monitor added here shows only the
/// battery.
fn choose_island() {
    let all = file_config();
    let index = settings_bar();
    let Some(bar) = all.bars.get(index) else {
        return;
    };
    write_panel_option("mode", "\"island\"");
    let d = crate::config::PanelCfg::default();
    if bar.panel.dock_margin == d.dock_margin {
        write_panel_option("dock_margin", &crate::config::ISLAND_MARGIN.to_string());
    }
    let missing_center: Vec<&str> = ["media", "volume", "weather", "stopwatch", "monitor"]
        .into_iter()
        .filter(|kind| !bar.shows(kind))
        .collect();
    let added_monitor = missing_center.contains(&"monitor");
    let clock_missing = !bar.shows("clock");
    if missing_center.is_empty() && !clock_missing {
        return;
    }
    let (start, mut center, mut end) = layout_tables(bar);
    for kind in missing_center {
        center.push(default_item(kind));
    }
    if clock_missing {
        end.push(default_item("clock"));
    }
    let path = config_path();
    if let Err(e) = crate::config::set_layout(&path, index, &start, &center, &end) {
        crate::warn!("settings: could not save the island modules: {e}");
    }
    if added_monitor {
        for part in ["cpu", "memory", "disk", "network", "gpu", "battery"] {
            let value = if part == "battery" { "true" } else { "false" };
            if let Err(e) = crate::config::set_value(&path, index, "monitor", part, value) {
                crate::warn!("settings: could not save the monitor {part}: {e}");
            }
        }
    }
    push_values();
}

/// Save one `[panel]` value, then show the values the file now holds.
fn write_panel_option(key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_value(&path, settings_bar(), "panel", key, value) {
        crate::warn!("settings: could not save {key}: {e}");
        return;
    }
    push_values();
}

/// The value a number option holds now. Keys that step_option does not handle
/// return None.
fn number_value(key: &str) -> Option<i32> {
    if matches!(
        key,
        "titlebar.height"
            | "titlebar.thickness"
            | "titlebar.button_width"
            | "titlebar.button_gap"
            | "titlebar.corner_radius"
            | "titlebar.corner_radius_top_left"
            | "titlebar.corner_radius_top_right"
            | "titlebar.corner_radius_bottom_left"
            | "titlebar.corner_radius_bottom_right"
    ) {
        let c = file_config().titlebar.custom;
        let radii = c.corner_radii();
        return Some(match key {
            "titlebar.height" => c.height,
            "titlebar.button_width" => c.button_width,
            "titlebar.button_gap" => c.button_gap,
            "titlebar.corner_radius" => c.corner_radius,
            "titlebar.corner_radius_top_left" => radii[0],
            "titlebar.corner_radius_top_right" => radii[1],
            "titlebar.corner_radius_bottom_left" => radii[2],
            "titlebar.corner_radius_bottom_right" => radii[3],
            _ => c.thickness,
        });
    }
    if key == "clipboard.items" {
        return Some(file_config().clipboard.items);
    }
    if key == "clipboard.pins" {
        return Some(file_config().clipboard.pins);
    }
    if key == "alerts.snooze" {
        return Some(file_config().alerts.snooze);
    }
    if key == "icons.contrast" {
        return Some(file_config().icons.contrast);
    }
    if key == "volume.steps" {
        return Some(file_config().volume.steps);
    }
    if key == "wallpaper.interval" {
        return Some(file_config().wallpaper.interval);
    }
    let cfg = settings_bar_cfg(&file_config());
    let radii = cfg.panel.radii();
    match key {
        "tasks.spacing" => Some(cfg.tasks.spacing),
        "launcher.max_rows" => Some(cfg.launcher.max_rows),
        "thickness" => Some(cfg.panel.thickness),
        "dock_max_length" => Some(cfg.panel.dock_max_length),
        "dock_margin" => Some(cfg.panel.dock_margin),
        "padding" => Some(cfg.panel.padding),
        "spacing" => Some(cfg.panel.spacing),
        "radius" => Some(cfg.panel.radius),
        "radius_top_left" => Some(radii[0]),
        "radius_top_right" => Some(radii[1]),
        "radius_bottom_left" => Some(radii[2]),
        "radius_bottom_right" => Some(radii[3]),
        "opacity" => Some(cfg.panel.opacity),
        _ => None,
    }
}

/// A number went up or down. The limits are the ones the bar clamps to.
fn step_option(key: &str, delta: i32) {
    // The custom title bar skin belongs to the program, not to a bar.
    if key == "titlebar.height"
        || key == "titlebar.thickness"
        || key == "titlebar.button_width"
        || key == "titlebar.button_gap"
        || key == "titlebar.corner_radius"
        || key == "titlebar.corner_radius_top_left"
        || key == "titlebar.corner_radius_top_right"
        || key == "titlebar.corner_radius_bottom_left"
        || key == "titlebar.corner_radius_bottom_right"
    {
        let c = file_config().titlebar.custom;
        let radii = c.corner_radii();
        let (value, min, max, field) = match key {
            "titlebar.height" => (c.height, 18, 48, "height"),
            "titlebar.button_width" => (c.button_width, 24, 80, "button_width"),
            "titlebar.button_gap" => (c.button_gap, 0, 16, "button_gap"),
            "titlebar.corner_radius" => (
                c.corner_radius,
                0,
                crate::config::TITLEBAR_RADIUS_MAX,
                "corner_radius",
            ),
            "titlebar.corner_radius_top_left" => (
                radii[0],
                0,
                crate::config::TITLEBAR_RADIUS_MAX,
                "corner_radius_top_left",
            ),
            "titlebar.corner_radius_top_right" => (
                radii[1],
                0,
                crate::config::TITLEBAR_RADIUS_MAX,
                "corner_radius_top_right",
            ),
            "titlebar.corner_radius_bottom_left" => (
                radii[2],
                0,
                crate::config::TITLEBAR_RADIUS_MAX,
                "corner_radius_bottom_left",
            ),
            "titlebar.corner_radius_bottom_right" => (
                radii[3],
                0,
                crate::config::TITLEBAR_RADIUS_MAX,
                "corner_radius_bottom_right",
            ),
            _ => (c.thickness, 1, 4, "thickness"),
        };
        let next = (value + delta).clamp(min, max);
        if next != value {
            write_titlebar_custom(field, &next.to_string());
        }
        return;
    }
    if key == "clipboard.items" || key == "clipboard.pins" {
        let clip = file_config().clipboard;
        let (value, min, max, field) = if key == "clipboard.items" {
            (
                clip.items,
                crate::config::CLIPBOARD_ITEMS_MIN,
                crate::config::CLIPBOARD_ITEMS_MAX,
                "items",
            )
        } else {
            (
                clip.pins,
                crate::config::CLIPBOARD_PINS_MIN,
                crate::config::CLIPBOARD_PINS_MAX,
                "pins",
            )
        };
        let next = (value + delta).clamp(min, max);
        if next != value {
            write_clipboard(field, &next.to_string());
        }
        return;
    }
    if key == "alerts.snooze" {
        let now = file_config().alerts.snooze;
        let next = (now + delta).clamp(1, 60);
        if next != now {
            write_alerts("snooze", &next.to_string());
        }
        return;
    }
    if key == "icons.contrast" {
        let now = file_config().icons.contrast;
        let next = (now + delta).clamp(
            crate::config::ICON_CONTRAST_MIN,
            crate::config::ICON_CONTRAST_MAX,
        );
        if next != now {
            write_icons("contrast", &next.to_string());
        }
        return;
    }
    let cfg = settings_bar_cfg(&file_config());
    // Module options: their own sections of the file.
    if key == "tasks.spacing" {
        let next = (cfg.tasks.spacing + delta).clamp(0, 24);
        if next != cfg.tasks.spacing {
            write_option("tasks", "spacing", &next.to_string());
        }
        return;
    }
    if key == "launcher.max_rows" {
        let next = (cfg.launcher.max_rows + delta).clamp(3, 40);
        if next != cfg.launcher.max_rows {
            write_option("launcher", "max_rows", &next.to_string());
        }
        return;
    }
    if key == "volume.steps" {
        let now = file_config().volume.steps;
        let next = (now + delta).clamp(1, 10);
        if next != now {
            let path = config_path();
            if let Err(e) = crate::config::set_volume_value(&path, "steps", &next.to_string()) {
                crate::warn!("settings: could not save the wheel step: {e}");
                return;
            }
            crate::mark_program_save();
            push_values();
        }
        return;
    }
    if key == "wallpaper.interval" {
        let mut wallpaper = file_config().wallpaper;
        let next = (wallpaper.interval + delta).clamp(1, 1440);
        if next != wallpaper.interval {
            wallpaper.interval = next;
            save_wallpaper(&wallpaper);
        }
        return;
    }
    let p = &cfg.panel;
    let radii = p.radii();
    let (value, min, max) = match key {
        "thickness" => (
            p.thickness,
            crate::config::THICKNESS_MIN,
            crate::config::THICKNESS_MAX,
        ),
        // 0 means "one third of the edge", which is also the smallest value.
        "dock_max_length" if p.dock_max_length == 0 && delta < 0 => return,
        "dock_max_length" => (p.dock_max_length, 0, 10_000),
        "dock_margin" => (p.dock_margin, 0, 200),
        "padding" => (p.padding, 0, 200),
        "spacing" => (p.spacing, 0, 200),
        "radius" => (p.radius, 0, crate::config::RADIUS_MAX),
        "radius_top_left" => (radii[0], 0, crate::config::RADIUS_MAX),
        "radius_top_right" => (radii[1], 0, crate::config::RADIUS_MAX),
        "radius_bottom_left" => (radii[2], 0, crate::config::RADIUS_MAX),
        "radius_bottom_right" => (radii[3], 0, crate::config::RADIUS_MAX),
        "opacity" => (p.opacity, 20, 100),
        _ => return,
    };
    let next = (value + delta).clamp(min, max);
    if next != value {
        write_panel_option(key, &next.to_string());
    }
}

/// Add the programs typed in the box to the title bar skin blacklist, then
/// show the clean list the file now holds.
fn titlebar_blacklist(text: &str) {
    let path = config_path();
    let cfg = Config::load(&path).unwrap_or_else(|_| file_config());
    let mut names = cfg.titlebar.blacklist.clone();
    let mut added = false;
    for name in text.split(',') {
        let name = crate::config::clean_exe_name(name);
        if name.is_empty() || names.contains(&name) {
            continue;
        }
        if names.len() >= 200 {
            break;
        }
        names.push(name);
        added = true;
    }
    if !added {
        push_values();
        if !text.trim().is_empty() {
            note("That program is already in the list.");
        }
        return;
    }
    let failure = crate::config::set_titlebar_blacklist(&path, &names).err();
    push_values();
    match failure {
        Some(e) => note(&format!("Could not save the title bar blacklist: {e}")),
        None => note("Saved the programs to leave alone."),
    }
}

/// Remove one program from the title bar blacklist.
fn remove_titlebar_blacklist(index: i32) {
    let path = config_path();
    let cfg = Config::load(&path).unwrap_or_else(|_| file_config());
    let mut names = cfg.titlebar.blacklist.clone();
    if index < 0 || index as usize >= names.len() {
        return;
    }
    names.remove(index as usize);
    match crate::config::set_titlebar_blacklist(&path, &names) {
        Ok(()) => push_values(),
        Err(e) => note(&format!("Could not save the title bar blacklist: {e}")),
    }
}

/// Save the current custom title bar look under the typed name.
fn titlebar_setup_save(name: &str) {
    let cfg = file_config().titlebar.custom;
    match crate::config::save_titlebar_setup(name, &cfg) {
        Ok(clean) => {
            push_values();
            note(&format!("Saved the title bar \"{clean}\"."));
        }
        Err(e) => note(&format!("Could not save the title bar: {e}")),
    }
}

/// Remove one saved custom title bar.
fn titlebar_setup_remove(index: i32) {
    let names = crate::config::titlebar_setup_names();
    let Some(name) = names.get(index.max(0) as usize) else {
        return;
    };
    match crate::config::remove_titlebar_setup(name) {
        Ok(clean) => {
            push_values();
            note(&format!("Removed the title bar \"{clean}\"."));
        }
        Err(e) => note(&format!("Could not remove the title bar: {e}")),
    }
}

/// Use a saved custom title bar: its look becomes the current custom look,
/// and the title bar skin switches to Custom. The layout keeps both, so a
/// saved layout brings the title bar it was saved with.
fn titlebar_setup_use(index: i32) {
    let names = crate::config::titlebar_setup_names();
    let Some(name) = names.get(index.max(0) as usize) else {
        return;
    };
    let cfg = match crate::config::titlebar_setup(name) {
        Ok(c) => c,
        Err(e) => {
            note(&format!("Could not use the title bar: {e}"));
            return;
        }
    };
    let path = config_path();
    if let Err(e) = crate::config::set_titlebar_custom(&path, &cfg) {
        note(&format!("Could not use the title bar: {e}"));
        return;
    }
    if let Err(e) = crate::config::set_titlebar_value(&path, "skin", "\"custom\"") {
        note(&format!("Could not use the title bar: {e}"));
        return;
    }
    crate::config::set_current_titlebar(Some(name));
    push_values();
    note(&format!("Using the title bar \"{name}\"."));
}

/// Save the current look back into the saved title bar it came from. The
/// settings window shows this button on that saved title bar only.
fn titlebar_setup_save_over(index: i32) {
    let names = crate::config::titlebar_setup_names();
    let Some(name) = names.get(index.max(0) as usize) else {
        return;
    };
    if crate::config::current_titlebar().as_deref() != Some(name.as_str()) {
        note("A change is saved only into the saved title bar in use.");
        return;
    }
    let cfg = file_config().titlebar.custom;
    match crate::config::save_titlebar_setup(name, &cfg) {
        Ok(clean) => {
            push_values();
            note(&format!("Saved the title bar \"{clean}\"."));
        }
        Err(e) => note(&format!("Could not save the title bar: {e}")),
    }
}

/// A choice was picked: write the key and the word the config file uses.
fn choose_option(key: &str, value: i32) {
    // A slider picks a number directly. The step function applies the same
    // limits and writes the value.
    if let Some(current) = number_value(key) {
        step_option(key, value - current);
        return;
    }
    if key == "module_style" {
        let word = crate::config::ModuleStyle::from_choice(value).word();
        write_panel_option("module_style", &format!("\"{word}\""));
        return;
    }
    if key == "dividers" {
        write_panel_option("dividers", if value == 0 { "false" } else { "true" });
        return;
    }
    // The title bar skin belongs to the program, not to a bar.
    if key == "titlebar.enabled" {
        let path = config_path();
        let on = if value == 0 { "false" } else { "true" };
        if let Err(e) = crate::config::set_titlebar_value(&path, "enabled", on) {
            note(&format!("Could not save the title bar option: {e}"));
        }
        push_values();
        return;
    }
    if key == "titlebar.skin" {
        let skin = crate::config::TitleBarSkin::from_choice(value);
        let value = format!("\"{}\"", skin.word());
        let path = config_path();
        if let Err(e) = crate::config::set_titlebar_value(&path, "skin", &value) {
            note(&format!("Could not save the title bar skin: {e}"));
        }
        push_values();
        // The Custom skin has its own page; picking it opens that page.
        if skin == crate::config::TitleBarSkin::Custom {
            if let Some(s) = current_settings() {
                s.ui.global::<SettingsState>().set_page(7);
            }
        }
        return;
    }
    if key == "titlebar.font" {
        let index = value.clamp(0, 3) as usize;
        let face = crate::config::TITLEBAR_FONTS[index];
        write_titlebar_custom("font", &format!("\"{face}\""));
        return;
    }
    if key == "titlebar.glyphs" {
        let glyphs = crate::config::TitleBarGlyphs::from_choice(value);
        write_titlebar_custom("glyphs", &format!("\"{}\"", glyphs.word()));
        return;
    }
    if key == "titlebar.glyph_mode" {
        let mode = crate::config::TitleBarGlyphMode::from_choice(value);
        write_titlebar_custom("glyph_mode", &format!("\"{}\"", mode.word()));
        return;
    }
    if key == "titlebar.bold" {
        write_titlebar_custom("bold", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "titlebar.title_shadow" {
        write_titlebar_custom("title_shadow", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "titlebar.icon_menu" {
        write_titlebar_custom("icon_menu", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "titlebar.accent_border" {
        write_titlebar_custom("accent_border", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "titlebar.accent_line" {
        write_titlebar_custom("accent_line", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "titlebar.accent_title" {
        write_titlebar_custom("accent_title", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "titlebar.accent_hover" {
        write_titlebar_custom("accent_hover", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "titlebar.double_click" {
        let d = crate::config::TitleBarDoubleClick::from_choice(value);
        let path = config_path();
        if let Err(e) =
            crate::config::set_titlebar_value(&path, "double_click", &format!("\"{}\"", d.word()))
        {
            note(&format!("Could not save the title bar option: {e}"));
        }
        push_values();
        return;
    }
    if key == "titlebar.button_style" {
        let style = crate::config::ButtonStyle::from_choice(value);
        write_titlebar_custom("button_style", &format!("\"{}\"", style.word()));
        return;
    }
    if key == "titlebar.button_bg" {
        write_titlebar_custom("button_bg", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "titlebar.gradient" {
        let gradient = crate::config::TitleBarGradient::from_choice(value);
        write_titlebar_custom("gradient", &format!("\"{}\"", gradient.word()));
        return;
    }
    if key == "titlebar.surface" {
        let surface = crate::config::TitleBarSurface::from_choice(value);
        write_titlebar_custom("surface", &format!("\"{}\"", surface.word()));
        return;
    }
    if key == "titlebar.tab" {
        let tab = crate::config::TitleBarTab::from_choice(value);
        write_titlebar_custom("tab", &format!("\"{}\"", tab.word()));
        return;
    }
    // The window drop areas belong to the program too.
    if key == "zones.enabled" {
        let on = value != 0;
        let path = config_path();
        let text = if on { "true" } else { "false" };
        if let Err(e) = crate::config::set_drop_zones_value(&path, "enabled", text) {
            note(&format!("Could not save the drop areas option: {e}"));
        } else {
            crate::mark_program_save();
            crate::zones::apply(&file_config(), crate::theme::accent_rgb());
            crate::request_reload();
        }
        push_values();
        return;
    }
    // The mouse wheel volume control belongs to the program too.
    if key == "volume.enabled" {
        let on = value != 0;
        let path = config_path();
        if let Err(e) = crate::config::set_volume_value(&path, "enabled", &on.to_string()) {
            note(&format!("Could not save the volume wheel option: {e}"));
        } else {
            crate::mark_program_save();
        }
        push_values();
        return;
    }
    // The volume display belongs to the program too.
    if key == "volume.osd" {
        let on = value != 0;
        let path = config_path();
        if let Err(e) = crate::config::set_volume_value(&path, "osd", &on.to_string()) {
            note(&format!("Could not save the volume display option: {e}"));
        } else {
            crate::mark_program_save();
            if !on {
                crate::volume_osd::hide();
            }
        }
        push_values();
        return;
    }
    if key == "volume.osd_position" {
        let word = crate::config::volume_osd_word(value);
        let path = config_path();
        if let Err(e) =
            crate::config::set_volume_value(&path, "osd_position", &format!("\"{word}\""))
        {
            note(&format!("Could not save the volume display place: {e}"));
        } else {
            crate::mark_program_save();
        }
        push_values();
        return;
    }
    // The Windows key choice belongs to the program, not to a bar.
    if key == "keys.windows_key" {
        let on = value != 0;
        let path = config_path();
        if let Err(e) = crate::config::set_keys_value(&path, "windows_key", &on.to_string()) {
            note(&format!("Could not save the Windows key option: {e}"));
        }
        // It works now, without waiting for the file watcher.
        crate::keys::apply(on);
        push_values();
        return;
    }
    // Automatic updates belong to the program too.
    if key == "update.automatic" {
        let on = value != 0;
        let path = config_path();
        if let Err(e) = crate::config::set_update_value(&path, "automatic", &on.to_string()) {
            note(&format!("Could not save the update option: {e}"));
        }
        push_values();
        return;
    }
    // World clocks belong to the program too.
    if key == "world_clocks.enabled" {
        let on = value != 0;
        let path = config_path();
        if let Err(e) = crate::config::set_world_clocks_value(
            &path,
            "enabled",
            if on { "true" } else { "false" },
        ) {
            note(&format!("Could not save the world clocks option: {e}"));
        } else {
            crate::mark_program_save();
        }
        push_values();
        if let Some(c) = current_calendar() {
            update_calendar_world(&c);
            c.surface.queue_pump();
        }
        return;
    }
    // The Windows mode option belongs to the program too.
    if key == "theme.follow_windows" {
        let on = value != 0;
        let path = config_path();
        let cfg = file_config();
        if let Err(e) =
            crate::config::set_theme(&path, on, &cfg.theme.pair, &cfg.theme.windows_mode)
        {
            note(&format!("Could not save the Windows mode option: {e}"));
        }
        push_values();
        if on {
            crate::follow_windows_mode();
        }
        return;
    }
    // The accent source belongs to the program too.
    if key == "theme.accent_source" {
        let started = std::time::Instant::now();
        let word = crate::config::accent_source_word(value);
        let path = config_path();
        if let Err(e) =
            crate::config::set_theme_value(&path, "accent_source", &format!("\"{word}\""))
        {
            note(&format!("Could not save the accent option: {e}"));
        } else {
            crate::mark_program_save();
        }
        push_values();
        let ms = started.elapsed().as_millis();
        if ms >= 30 {
            crate::warn!("accent: accent source change took {ms} ms");
        }
        return;
    }
    // The start with Windows switch lives in the registry, not the file.
    if key == "autostart" {
        crate::autostart::set_enabled(value != 0);
        // Show what Windows holds now: the change can fail.
        push_values();
        return;
    }
    // The wallpaper belongs to the program, not to one bar.
    if key == "wallpaper.target" {
        if let Some(s) = current_settings() {
            let screens = crate::monitor_count().max(1);
            s.ui.global::<SettingsState>()
                .set_wallpaper_target(value.clamp(0, screens));
        }
        push_values();
        return;
    }
    if key == "wallpaper.mode" {
        let mode = WallpaperMode::from_choice(value);
        set_wallpaper_field(wallpaper_target(), WallpaperChange::Mode(mode));
        return;
    }
    if key == "wallpaper.style" {
        let style = WallpaperStyle::from_choice(value);
        set_wallpaper_field(wallpaper_target(), WallpaperChange::Style(style));
        return;
    }
    if key == "wallpaper.random" {
        let mut cfg = file_config().wallpaper;
        cfg.random = value != 0;
        save_wallpaper(&cfg);
        return;
    }
    // Icon style and where it applies belong to the program, like the theme
    // options above.
    if key == "icons.style" {
        let word = crate::config::IconStyle::from_choice(value).word();
        write_icons("style", &format!("\"{word}\""));
        return;
    }
    if key == "icons.tasks"
        || key == "icons.tray"
        || key == "icons.launcher"
        || key == "icons.launcher_button"
        || key == "icons.follow_text"
    {
        let field = match key {
            "icons.tasks" => "tasks",
            "icons.tray" => "tray",
            "icons.launcher" => "launcher",
            "icons.launcher_button" => "launcher_button",
            _ => "follow_text",
        };
        write_icons(field, if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "icons.preset" {
        if let Some(preset) = crate::config::ICON_PRESETS.get(value.max(0) as usize) {
            let dark = format!("\"{}\"", preset.dark);
            let light = format!("\"{}\"", preset.light);
            write_icons_many(&[("follow_text", "false"), ("dark", &dark), ("light", &light)]);
        }
        return;
    }
    // Module options: their own sections of the file.
    if key == "tasks.text" {
        write_option(
            "tasks",
            "text",
            if value == 0 {
                "\"running\""
            } else {
                "\"never\""
            },
        );
        return;
    }
    if key == "tasks.preview" {
        write_option(
            "tasks",
            "preview",
            if value == 0 {
                "\"tooltip\""
            } else {
                "\"live\""
            },
        );
        return;
    }
    if key == "tasks.quick_launch" {
        write_option(
            "tasks",
            "quick_launch",
            if value == 0 { "false" } else { "true" },
        );
        return;
    }
    if key == "tasks.centered" {
        write_option(
            "tasks",
            "centered",
            if value == 0 { "false" } else { "true" },
        );
        return;
    }
    if key == "tasks.zoom" {
        write_option("tasks", "zoom", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "tasks.group" {
        write_option("tasks", "group", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "tasks.icon_size" {
        let size = value.clamp(12, 32);
        write_option("tasks", "icon_size", &size.to_string());
        return;
    }
    if key == "tasks.only_this_screen" {
        write_option(
            "tasks",
            "only_this_screen",
            if value == 0 { "false" } else { "true" },
        );
        return;
    }
    if key == "launcher.icon" {
        let icon = crate::config::LauncherIcon::from_choice(value);
        let word = format!("\"{}\"", icon.word());
        write_option("launcher", "icon", &word);
        return;
    }
    if key == "launcher.orb" {
        write_option("launcher", "orb", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "launcher.recent" {
        write_option(
            "launcher",
            "recent",
            if value == 0 { "false" } else { "true" },
        );
        return;
    }
    if key == "launcher.outline" {
        write_option("launcher", "outline", &value.clamp(0, 2).to_string());
        return;
    }
    if key == "launcher.preset" {
        launcher_panel_preset(value);
        return;
    }
    if let Some(part) = key.strip_prefix("launcher.show_") {
        if matches!(
            part,
            "user" | "search" | "pinned" | "shortcuts" | "apps" | "power"
        ) {
            write_option(
                "launcher",
                &format!("show_{part}"),
                if value == 0 { "false" } else { "true" },
            );
            return;
        }
    }
    if key == "clock.date" {
        let word = match value {
            0 => "\"off\"",
            2 => "\"beside\"",
            _ => "\"below\"",
        };
        write_option("clock", "date", word);
        return;
    }
    if key == "showdesktop.icon" {
        let word = crate::config::ShowDesktopIcon::from_choice(value).word();
        write_option("showdesktop", "icon", &format!("\"{word}\""));
        return;
    }
    if key == "transparency" {
        let word = match value {
            1 => "\"clear\"",
            2 => "\"glass\"",
            3 => "\"frosted\"",
            _ => "\"off\"",
        };
        write_panel_option("transparency", word);
        return;
    }
    // The system monitor parts: each one is on or off.
    if let Some(part) = key.strip_prefix("monitor.") {
        if matches!(
            part,
            "cpu" | "memory" | "disk" | "network" | "gpu" | "battery"
        ) {
            write_option("monitor", part, if value == 0 { "false" } else { "true" });
            return;
        }
    }
    if key == "launcher.raised" {
        write_option(
            "launcher",
            "raised",
            if value == 0 { "false" } else { "true" },
        );
        return;
    }
    if key == "weather.refresh" {
        let minutes = match value {
            0 => 15,
            2 => 60,
            3 => 120,
            _ => 30,
        };
        write_weather("refresh", &minutes.to_string());
        return;
    }
    // The pet's kind is shared by every pet module. A new kind takes its own
    // default name, unless the old name was the user's own.
    if key == "pet.kind" {
        let kind = crate::config::PetKind::from_choice(value);
        let old = file_config().pet.clone();
        let name = (old.name == old.kind.default_name()).then(|| kind.default_name().to_string());
        let path = config_path();
        if let Err(e) = crate::config::set_pet_kind(&path, kind, name.as_deref()) {
            note(&format!("Could not save the pet kind: {e}"));
        }
        push_values();
        return;
    }
    if key == "pet.size" {
        let word = crate::config::PetSize::from_choice(value).word();
        write_pet("size", &format!("\"{word}\""));
        return;
    }
    if key == "pet.needs" {
        write_pet("needs", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "media.source" {
        let word = crate::config::MediaSource::from_choice(value).word();
        write_media("source", &format!("\"{word}\""));
        return;
    }
    if key == "title.show_icon" {
        write_option(
            "title",
            "show_icon",
            if value == 0 { "false" } else { "true" },
        );
        return;
    }
    // A module's frame. The task list has a frame of its own, below.
    if let Some(section) = key.strip_suffix(".style") {
        if matches!(
            section,
            "tray"
                | "system"
                | "volume"
                | "weather"
                | "pet"
                | "media"
                | "title"
                | "monitor"
                | "desktops"
                | "showdesktop"
                | "keyboard"
                | "calendar"
                | "recycle"
                | "wallpaper"
                | "stopwatch"
                | "notes"
                | "clipboard"
                | "keepawake"
        ) {
            let word = match value {
                1 => "\"raised\"",
                2 => "\"sunken\"",
                _ => "\"flat\"",
            };
            write_option(section, "style", word);
            return;
        }
    }
    if key == "weather.units" {
        let word = if value == 0 {
            "\"imperial\""
        } else {
            "\"metric\""
        };
        // The units are shared by every weather module.
        write_weather("units", word);
        return;
    }
    if key == "weather.provider" {
        let word = format!(
            "\"{}\"",
            crate::config::WeatherProvider::from_choice(value).word()
        );
        // The provider is shared by every weather module.
        write_weather("provider", &word);
        return;
    }
    if key == "weather.alerts" {
        // The alert option is shared by every weather module.
        write_weather("alerts", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "weather.auto_location" {
        write_weather("auto_location", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "clipboard.save_recent" {
        // The save option is shared by every clipboard module.
        write_clipboard("save_recent", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "alerts.sound" || key == "alerts.toast" {
        let field = if key == "alerts.sound" {
            "sound"
        } else {
            "toast"
        };
        write_alerts(field, if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "clock.sunken" {
        write_option("clock", "sunken", if value == 0 { "false" } else { "true" });
        return;
    }
    if key == "tasks.style" {
        write_option(
            "tasks",
            "style",
            if value == 0 { "\"flat\"" } else { "\"raised\"" },
        );
        return;
    }
    if key == "clock.format" {
        write_option(
            "clock",
            "format",
            if value == 0 { "\"12h\"" } else { "\"24h\"" },
        );
        return;
    }
    // Two bars may not share an edge, so this one may have to move another.
    if key == "edge" {
        choose_edge(value);
        return;
    }
    // The taskbar belongs to the program, not to one bar.
    if key == "taskbar" {
        choose_taskbar(value);
        return;
    }
    // The screen the bar sits on: the list counts from 0, the file from 1.
    if key == "monitor" {
        write_panel_option("monitor", &(value.max(0) + 1).to_string());
        return;
    }
    // Island mode starts as a thin capsule with the peek modules, the
    // stopwatch and the monitor in the middle, and the clock at the end.
    if key == "mode" && value == 2 {
        choose_island();
        return;
    }
    let (name, text) = match (key, value) {
        ("mode", 0) => ("mode", "\"full\""),
        ("mode", 1) => ("mode", "\"dock\""),
        ("mode", 2) => ("mode", "\"island\""),
        ("autohide", 0) => ("autohide", "false"),
        ("autohide", 1) => ("autohide", "true"),
        ("accent_tasks", 0) => ("accent_tasks", "false"),
        ("accent_tasks", 1) => ("accent_tasks", "true"),
        ("accent_launcher", 0) => ("accent_launcher", "false"),
        ("accent_launcher", 1) => ("accent_launcher", "true"),
        ("accent_hover", 0) => ("accent_hover", "false"),
        ("accent_hover", 1) => ("accent_hover", "true"),
        ("font", 0) => ("font", "\"Segoe UI\""),
        ("font", 1) => ("font", "\"Arial\""),
        ("font", 2) => ("font", "\"Tahoma\""),
        ("font", 3) => ("font", "\"Verdana\""),
        _ => return,
    };
    write_panel_option(name, text);
}

/// Reset the bar the page shows to the built-in default bar: its look, modules
/// and module options. Shared lists (pins, task order, tray order) stay.
fn restore_defaults() {
    let path = config_path();
    if let Err(e) = crate::config::reset_bar(&path, settings_bar()) {
        crate::warn!("settings: could not reset the bar: {e}");
        note(&format!("Could not reset the bar: {e}"));
        return;
    }
    push_values();
    note("Bar reset to defaults.");
}

/// Put every Custom title bar setting back to the built-in default look.
fn reset_titlebar() {
    let cfg = crate::config::Config::builtin().titlebar.custom;
    let path = config_path();
    if let Err(e) = crate::config::set_titlebar_custom(&path, &cfg) {
        note(&format!("Could not reset the title bar: {e}"));
        return;
    }
    crate::config::set_current_titlebar(None);
    push_values();
    note("Custom title bar reset to defaults.");
}

/// Pick one colour with Windows' colour dialog. Returns `#RRGGBB`, or None
/// when the user cancels.
fn choose_color(owner: HWND, current: &str) -> Option<String> {
    let (r, g, b) = crate::config::parse_color(current).unwrap_or((255, 255, 255));
    let mut custom = [COLORREF(0); 16];
    let mut cc = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner,
        // A COLORREF is 0x00BBGGRR.
        rgbResult: COLORREF(((b as u32) << 16) | ((g as u32) << 8) | r as u32),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    if !unsafe { ChooseColorW(&mut cc).as_bool() } {
        return None;
    }
    let picked = cc.rgbResult.0;
    Some(format!(
        "#{:02X}{:02X}{:02X}",
        picked & 0xFF,
        (picked >> 8) & 0xFF,
        (picked >> 16) & 0xFF
    ))
}

/// Save one value of the shared custom title bar skin, then show the values
/// the file now holds.
fn write_titlebar_custom(key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_titlebar_custom_value(&path, key, value) {
        note(&format!("Could not save the title bar skin: {e}"));
        return;
    }
    push_values();
}

/// A colour from Windows' own colour picker, for the background, the text or
/// the wallpaper.
fn pick_color(key: &str) {
    let Some(s) = current_settings() else {
        return;
    };
    // "background" is the bar's color; "clock.background" is one module's.
    let (section, field) = match key.split_once('.') {
        Some((section, field)) => (section, field),
        None => ("panel", key),
    };
    if section == "theme" {
        if field != "accent" {
            return;
        }
        let (r, gr, b) = crate::theme::accent_rgb();
        let current = format!("#{r:02X}{gr:02X}{b:02X}");
        if let Some(picked) = choose_color(s.surface.hwnd, &current) {
            let path = config_path();
            if let Err(e) = crate::config::set_accent_color(&path, &picked) {
                note(&format!("Could not save the accent color: {e}"));
            } else {
                crate::mark_program_save();
                push_values();
            }
        }
        s.surface.pump();
        return;
    }
    if section == "titlebar" {
        let cfg = file_config().titlebar.custom;
        let current = match field {
            "caption" => cfg.caption,
            "caption_inactive" => cfg.caption_inactive,
            "text" => cfg.text,
            "text_inactive" => cfg.text_inactive,
            "border" => cfg.border,
            "button" => cfg.button,
            "glyph" => cfg.glyph,
            "close" => cfg.close,
            "close_glyph" => cfg.close_glyph,
            "caption_end" => cfg.caption_end,
            "caption_end_inactive" => cfg.caption_end_inactive,
            "light_min" => cfg.light_min,
            "light_max" => cfg.light_max,
            "light_close" => cfg.light_close,
            "hover" => cfg.hover,
            "pressed" => cfg.pressed,
            _ => return,
        };
        if let Some(picked) = choose_color(s.surface.hwnd, &current) {
            write_titlebar_custom(field, &format!("\"{picked}\""));
        }
        s.surface.pump();
        return;
    }
    if section == "icons" {
        let icons = file_config().icons;
        let current = match field {
            "color" => icons.color,
            "dark" => icons.dark,
            "light" => icons.light,
            _ => return,
        };
        if let Some(picked) = choose_color(s.surface.hwnd, &current) {
            write_icons(field, &format!("\"{picked}\""));
        }
        s.surface.pump();
        return;
    }
    if section == "wallpaper" {
        let cfg = file_config().wallpaper;
        let target = wallpaper_target();
        let current = if target > 0 {
            cfg.monitors
                .iter()
                .find(|m| m.monitor == target)
                .map(|m| m.color.clone())
                .unwrap_or_else(|| cfg.color.clone())
        } else {
            cfg.color.clone()
        };
        if let Some(picked) = choose_color(s.surface.hwnd, &current) {
            wallpaper_color(&picked);
        }
        s.surface.pump();
        return;
    }
    let cfg = settings_bar_cfg(&file_config());
    let current = if section == "panel" {
        match field {
            "background" => cfg.panel.background.clone(),
            "text_color" => cfg.panel.text_color.clone(),
            _ => return,
        }
    } else if field == "background" {
        // Every module with a color of its own is listed in one place on the
        // bar config, so the picker and the bar agree on which ones have one.
        match cfg.module_background(section) {
            Some(text) => text.to_string(),
            None => return,
        }
    } else {
        return;
    };
    let Some(picked) = choose_color(s.surface.hwnd, &current) else {
        return;
    };
    let text = format!("\"{picked}\"");
    if section == "panel" {
        write_panel_option(field, &text);
    } else {
        write_option(section, field, &text);
    }
    s.surface.pump();
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(s) = current_settings() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &s.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        // The title bar's X button: close the window, keep it for next time.
        WM_CLOSE => {
            hide_settings();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            surface.track_leave();
            let (x, y) = mouse_pos(lparam);
            // A module drag follows the real pointer, and the place is set
            // before the frame is drawn: the block's own touch area stops at
            // the block's edges, and a late set would draw the chip one move
            // behind the pointer.
            let g = s.ui.global::<SettingsState>();
            let launcher_drag = !g.get_launcher_drag_kind().is_empty();
            let dragging =
                !g.get_drag_kind().is_empty() || !g.get_tb_drag_kind().is_empty() || launcher_drag;
            let scrolling = g.get_page_scroll_drag() || g.get_side_scroll_drag();
            if dragging {
                let p = surface.logical(x, y);
                g.set_drag_x(p.x);
                g.set_drag_y(p.y);
                if launcher_drag {
                    g.set_launcher_drag_x(p.x);
                    g.set_launcher_drag_y(p.y);
                }
            }
            surface.pointer_moved(x, y);
            if dragging || scrolling {
                // A stream of mouse moves keeps WM_PAINT waiting, so draw the
                // frame at once: the chip and the scroll bar follow the pointer
                // without a jump.
                surface.paint_now();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            unhover_settings_tip(-1);
            surface.pointer_exited();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            unhover_settings_tip(-1);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            unhover_settings_tip(-1);
            let (x, y) = mouse_pos(lparam);
            // Hold the mouse while the button is down: a module drag must
            // still hear the release outside the window, or it never ends.
            SetCapture(hwnd);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        // Keys go to the text box that has focus (the bar name and the search
        // boxes). Printable characters arrive as WM_CHAR.
        WM_CHAR => {
            if let Some(c) = char::from_u32(wparam.0 as u32) {
                if !c.is_control() {
                    surface.key_pressed(c.to_string());
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_pressed(key);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_released(key);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            // The page starts 150 logical pixels in. A release over the
            // sidebar or outside the window puts the module back: the UI is
            // told the button came up over the sidebar, where it does
            // nothing. Then the drag ends as usual.
            let scale = surface.dpi().max(96) as f32 / 96.0;
            let page = (150.0 * scale).round() as i32;
            let g = s.ui.global::<SettingsState>();
            let dragging = !g.get_drag_kind().is_empty() || !g.get_tb_drag_kind().is_empty();
            if dragging && !(surface.inside(x, y) && x >= page) {
                let side = (6.0 * scale).round() as i32;
                surface.pointer_button(side, side, PointerEventButton::Left, false);
            } else {
                surface.pointer_button(x, y, PointerEventButton::Left, false);
            }
            s.ui.global::<SettingsState>().set_page_scroll_drag(false);
            s.ui.global::<SettingsState>().set_side_scroll_drag(false);
            surface.release_capture();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_QUEUE_DRAW => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_QUEUE_DRAW);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // The wheel scrolls the list under the pointer.
            let notches = ((wparam.0 >> 16) as u16 as i16 as i32) / 120;
            if notches != 0 {
                unhover_settings_tip(-1);
                let (sx, sy) = mouse_pos(lparam);
                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                surface.pointer_scrolled(pt.x, pt.y, notches);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            // Another window took the mouse (Alt+Tab, a system window): the
            // drag is over and the module stays where it was. A tooltip goes
            // away too.
            unhover_settings_tip(-1);
            if lparam.0 != 0 {
                if let Some(s) = current_settings() {
                    let g = s.ui.global::<SettingsState>();
                    g.set_drag_kind("".into());
                    g.set_drag_moved(false);
                    g.set_tb_drag_kind("".into());
                    g.set_tb_drag_moved(false);
                    g.set_page_scroll_drag(false);
                    g.set_side_scroll_drag(false);
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// -------------------------------------------------------------- playlist ---

/// The window style of the playlist window: a normal window with a title bar,
/// like the settings window.
const PLAYLIST_STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0);
const PLAYLIST_EX_STYLE: WINDOW_EX_STYLE = WS_EX_TOOLWINDOW;

/// Create the playlist window with the same frame and icon as the other tool
/// windows, such as the task manager and the notes.
fn create_playlist_window() -> Result<HWND, String> {
    create_tool_window(
        w!("OfficiumseraPlaylistWindow"),
        w!("Desktailor Playlist"),
        playlist_wnd_proc,
        PLAYLIST_W,
        PLAYLIST_H,
    )
}

/// The size of the player's error dialog, logical pixels.
const PLAY_ERROR_W: i32 = 420;
const PLAY_ERROR_H: i32 = 196;
/// The size of the update restart dialog, logical pixels.
const UPDATE_W: i32 = 420;
const UPDATE_H: i32 = 184;

fn create_play_error_window() -> Result<HWND, String> {
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(play_error_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("OfficiumseraPlayErrorWindow"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            PLAYLIST_EX_STYLE,
            w!("OfficiumseraPlayErrorWindow"),
            w!("Desktailor Player"),
            PLAYLIST_STYLE,
            0,
            0,
            PLAY_ERROR_W,
            PLAY_ERROR_H,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| e.to_string())
    }
}

fn create_update_window() -> Result<HWND, String> {
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(update_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("OfficiumseraUpdateWindow"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            PLAYLIST_EX_STYLE,
            w!("OfficiumseraUpdateWindow"),
            w!("Desktailor Update"),
            PLAYLIST_STYLE,
            0,
            0,
            UPDATE_W,
            UPDATE_H,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| e.to_string())
    }
}

/// The size of the weather alert dialog, logical pixels.
const ALERT_W: i32 = 440;
const ALERT_H: i32 = 360;

fn create_alert_window() -> Result<HWND, String> {
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(alert_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("OfficiumseraAlertWindow"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            PLAYLIST_EX_STYLE,
            w!("OfficiumseraAlertWindow"),
            w!("Desktailor Weather Alert"),
            PLAYLIST_STYLE,
            0,
            0,
            ALERT_W,
            ALERT_H,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| e.to_string())
    }
}

/// One option the settings search can find: its name, the page it is on, the
/// page number, and extra words that also match it.
struct SearchOption {
    title: String,
    page: String,
    target: i32,
    words: &'static str,
}

fn opt(title: &str, page: &str, target: i32, words: &'static str) -> SearchOption {
    SearchOption {
        title: title.to_string(),
        page: page.to_string(),
        target,
        words,
    }
}

/// The options of one module page, by module kind.
fn module_options(kind: &str) -> &'static [&'static str] {
    match kind {
        "clock" => &["Face", "Box", "Date", "Background", "World clocks"],
        "clipboard" => &[
            "Save recent items",
            "Recent items",
            "Pinned items",
            "Style",
            "Background",
        ],
        "stopwatch" => &["Sound", "Toast", "Snooze", "Style", "Background"],
        "keyboard" => &["Style", "Background"],
        "calendar" => &["Style", "Background", "World clocks"],
        "recycle" => &["Style", "Background"],
        "notes" => &["Style", "Background"],
        "pet" => &["Kind", "Name", "Size", "Needs", "Style", "Background"],
        "launcher" => &[
            "App rows",
            "Panel layout",
            "Section outline",
            "Button word",
            "Icon",
            "Circle",
            "Background",
            "Button",
        ],
        "tray" => &["Style", "Background", "Tray icons"],
        "tasks" => &[
            "Text",
            "Preview",
            "Quick Launch",
            "Style",
            "Spacing",
            "Center icons",
            "Dock zoom",
            "Group by app",
            "Icon size",
            "Only this screen",
            "Pinned task buttons",
            "Background",
        ],
        "system" => &["Style", "Background", "Quick actions"],
        "title" => &["Show app icon", "Style", "Background"],
        "volume" => &["Style", "Background"],
        "weather" => &[
            "City",
            "Saved places",
            "Provider",
            "Units",
            "Refresh",
            "Alerts",
            "Style",
            "Background",
        ],
        "monitor" => &[
            "CPU",
            "Memory",
            "Disk",
            "Network",
            "GPU",
            "Battery",
            "Style",
            "Background",
        ],
        "desktops" => &["Names", "Style", "Background"],
        "showdesktop" => &["Icon", "Style", "Background"],
        "keepawake" => &["Style", "Background"],
        "media" => &["Source", "Style", "Background"],
        "wallpaper" => &[
            "Screen",
            "Mode",
            "Picture",
            "Solid color",
            "Slideshow folder",
            "Interval",
            "Random order",
            "Style",
        ],
        _ => &[],
    }
}

/// The words of a module page that also match its options.
fn module_words(kind: &str) -> &'static str {
    match kind {
        "system" => "gear bell notifications menu settings power",
        "monitor" => "system monitor performance",
        "clock" => "time date 12h 24h world clocks time zone cities",
        "launcher" => "start menu apps pin recent documents folder separator label panel layout section outline chips drag shortcuts user",
        "tray" => "icons hidden chevron",
        "tasks" => "taskbar windows buttons dock zoom magnify grow",
        "title" => "window title",
        "volume" => "sound speaker mute",
        "weather" => "temperature forecast",
        "media" => "music player playlist source windows media session browser jango spotify",
        "wallpaper" => "desktop background picture slideshow solid color preset monitor screen",
        "desktops" => "virtual desktops workspaces names",
        "keyboard" => "language input layout",
        "calendar" => "date day calendar world clocks time zone cities",
        "recycle" => "trash bin",
        "notes" => "notepad memo text",
        "stopwatch" => "timer countdown alarm sound toast snooze",
        "clipboard" => "copy paste cut text history pin pinned",
        "pet" => "virtual pet cat dog robot bunny fox panda penguin companion mood feed play trick needs size level game",
        "showdesktop" => "desktop minimize windows show corner",
        "keepawake" => "awake sleep stay on screen coffee timer power",
        _ => "",
    }
}

/// Find the options that match the search text. Every word typed must match.
fn search_hits(g: &SettingsState, text: &str) -> Vec<SearchHit> {
    let needle = text.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let words: Vec<&str> = needle.split_whitespace().collect();
    let mut options: Vec<SearchOption> = vec![
        opt(
            "Start with Windows",
            "Program",
            0,
            "autostart startup login",
        ),
        opt(
            "About",
            "About",
            6,
            "about program version license trademark",
        ),
        opt(
            "Check for updates",
            "About",
            6,
            "update upgrade github release download self-update version",
        ),
        opt(
            "Automatic updates",
            "About",
            6,
            "update upgrade startup automatic download restart self-update",
        ),
        opt("Windows taskbar", "Program", 0, "hide auto-hide taskbar"),
        opt("Windows key", "Program", 0, "launcher start menu hotkey"),
        opt(
            "Volume wheel",
            "Program",
            0,
            "mouse wheel scroll volume sound speaker notch change",
        ),
        opt(
            "Wheel step",
            "Program",
            0,
            "mouse wheel volume sound speaker notch percent change",
        ),
        opt(
            "Volume display",
            "Program",
            0,
            "volume display panel popup wheel mute show hide",
        ),
        opt(
            "Volume display place",
            "Program",
            0,
            "volume display position screen monitor corner middle upper lower mouse",
        ),
        opt(
            "Follow Windows mode",
            "Program",
            0,
            "light dark mode theme windows follow switch paired",
        ),
        opt(
            "Windows mode",
            "Program",
            0,
            "light dark mode theme switch windows paired",
        ),
        opt(
            "Window title bars",
            "Title bars",
            3,
            "skin skinning frames titlebar border window",
        ),
        opt(
            "Title bar skin",
            "Title bars",
            3,
            "slate line default windows 9x 95 98 xp 7 10 dark light vista mac os x aqua system 7 elementary gnome gtk ubuntu mate beos nextstep 3.1 cde amiga kde platinum titlebar frame plate dock ink whistler watercolor longhorn plex windows 8 eight breeze ambiance radiance ubuntu os/2 os2 warp",
        ),
        opt(
            "Custom title bar",
            "Title bars",
            7,
            "custom colors border caption height font glyph buttons style titlebar preview gradient surface glass frosted tab corner rounded corners top left right bottom center lights bars vertical lines drag layout icon menu help below shadow spacing size double click hover pressed",
        ),
        opt(
            "Save custom title bar",
            "Title bars",
            7,
            "save name preset store custom titlebar skin",
        ),
        opt(
            "Leave title bars alone",
            "Title bars",
            3,
            "blacklist exclude ignore programs titlebar",
        ),
        opt("Bar name", "Bar", 1, "rename"),
        opt("Edge", "Bar", 1, "position top bottom left right"),
        opt("Mode", "Bar", 1, "whole edge dock island"),
        opt("Screen", "Bar", 1, "monitor display"),
        opt("Auto-hide", "Bar", 1, "hide edge"),
        opt("Bar thickness", "Bar", 1, "height size"),
        opt("Dock maximum", "Bar", 1, "length size"),
        opt("Dock margin", "Bar", 1, "gap"),
        opt("End padding", "Bar", 1, "space"),
        opt("Item spacing", "Bar", 1, "gap"),
        opt(
            "Module style",
            "Bar",
            1,
            "module pills underline shape background",
        ),
        opt("Dividers", "Bar", 1, "line separator between modules"),
        opt(
            "Corners",
            "Bar",
            1,
            "round radius top left right bottom corners each corner",
        ),
        opt("Opacity", "Bar", 1, "solid transparent"),
        opt("Transparency", "Bar", 1, "clear glass frosted"),
        opt("Background", "Bar", 1, "color"),
        opt("Text color", "Bar", 1, "color font text"),
        opt("Font", "Bar", 1, "typeface text"),
        opt("Mini bar", "Bar", 1, "modules layout drag add remove"),
        opt("Copy layout from", "Bar", 1, "copy bar"),
        opt("Restore defaults", "Bar", 1, "reset"),
        opt(
            "Drop areas",
            "Drop areas",
            32,
            "drop zones areas ctrl drag fit window snap custom layout",
        ),
        opt(
            "Enable drop areas",
            "Drop areas",
            32,
            "drop zones areas ctrl drag off on",
        ),
        opt(
            "Settings backup",
            "Program",
            0,
            "backup restore export import file move another pc copy playlist",
        ),
        opt(
            "Layout pack",
            "Layouts",
            2,
            "export import share pack layouts looks",
        ),
        opt("Save layout", "Layouts", 2, "preset theme"),
        opt("Load layout", "Layouts", 2, "preset theme"),
        opt("Built-in layouts", "Layouts", 2, "preset theme"),
        opt("Remove layout", "Layouts", 2, "delete"),
        opt(
            "Schedule",
            "Schedule",
            9,
            "time layout switch day automatic timer",
        ),
        opt(
            "Schedule time",
            "Schedule",
            9,
            "time layout switch hour minute am pm daily",
        ),
        opt(
            "Schedule layout",
            "Schedule",
            9,
            "layout switch time daily",
        ),
        opt(
            "Mouse cursors",
            "Mouse cursors",
            4,
            "pointer scheme arrow cursor mouse cursor",
        ),
        opt(
            "Mouse pointer scheme",
            "Mouse cursors",
            4,
            "pointer arrow cursor apply scheme preview",
        ),
        opt(
            "Wallpaper",
            "Wallpaper",
            5,
            "desktop background picture slideshow solid color monitor screen",
        ),
        opt(
            "Wallpaper mode",
            "Wallpaper",
            5,
            "picture solid color slideshow",
        ),
        opt(
            "Built-in wallpapers",
            "Wallpaper",
            5,
            "windows mac system 7 beos gnome amiga cde nextstep kde wallpaper preset",
        ),
        opt(
            "Wallpaper slideshow",
            "Wallpaper",
            5,
            "folder interval random order slideshow built-in include",
        ),
        opt(
            "Icon style",
            "Icons",
            8,
            "icon greyscale grayscale gray grey black white monochrome single tint two color duo dark light contrast preset",
        ),
        opt(
            "Greyscale icons",
            "Icons",
            8,
            "icon black white gray grey monochrome desaturate",
        ),
        opt(
            "Icon color",
            "Icons",
            8,
            "icon single tint color shade follow text",
        ),
        opt(
            "Two color icons",
            "Icons",
            8,
            "icon two color duo duotone dark light contrast preset black white follow bar",
        ),
        opt(
            "Task list icons",
            "Icons",
            8,
            "icon greyscale gray single two color tasks",
        ),
        opt(
            "Tray icons",
            "Icons",
            8,
            "icon greyscale gray single two color tray",
        ),
        opt(
            "Launcher panel icons",
            "Icons",
            8,
            "icon greyscale gray single two color launcher panel start menu apps tiles",
        ),
        opt(
            "Launcher button",
            "Icons",
            8,
            "icon greyscale gray single two color launcher button start",
        ),
    ];
    let kinds = g.get_module_kinds();
    for i in 0..kinds.row_count() {
        let Some(kind) = kinds.row_data(i) else {
            continue;
        };
        let kind = kind.as_str();
        let name = module_title(kind);
        let target = i as i32 + 10;
        let words = module_words(kind);
        // The page itself is a result too.
        options.push(opt(&name, &name, target, words));
        for label in module_options(kind) {
            options.push(opt(label, &name, target, words));
        }
    }
    options
        .into_iter()
        .filter(|item| {
            let hay = format!("{} {} {}", item.title, item.page, item.words).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .take(80)
        .map(|item| SearchHit {
            title: item.title.into(),
            page: item.page.into(),
            target: item.target,
        })
        .collect()
}

/// The search box changed: show the options that match.
fn search_changed(text: &str) {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    let hits = search_hits(&g, text);
    g.set_search_hits(ModelRc::new(slint::VecModel::from(hits)));
    s.surface.pump();
}

/// A search result was clicked: open its page and clear the search.
fn open_search_hit(target: i32) {
    let Some(s) = current_settings() else {
        return;
    };
    let g = s.ui.global::<SettingsState>();
    let last = (g.get_modules().row_count() as i32 + 9).max(ZONES_PAGE);
    g.set_page(target.clamp(0, last));
    g.set_search_text("".into());
    g.set_search_hits(ModelRc::new(slint::VecModel::from(Vec::<SearchHit>::new())));
    refresh_lists();
    s.surface.pump();
}

/// A time for the song's seek bar: `m:ss`, or `h:mm:ss` for a long song.
fn clock_text(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "0:00".to_string();
    }
    let total = seconds as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// Put the playlist and the current song into the playlist window.
pub fn sync_playlist() {
    sync_play_error();
    let Some(p) = current_playlist() else {
        return;
    };
    // A hidden window is filled again when it opens, so a long import does
    // not slow the bar down.
    if !p.surface.visible() {
        return;
    }
    sync_playlist_now(&p);
}

fn sync_playlist_now(p: &PlaylistPanel) {
    let view = crate::player::view();
    let current = view.current;
    let loading = crate::player::loading();
    let filter = p.filter.borrow().clone();

    // Rebuild the list model only when the songs or the search changed. A new
    // current song only changes two rows, so a large list stays fast.
    if p.list_version.get() != Some(view.list_version) || *p.synced_filter.borrow() != filter {
        let (tracks, _, _) = crate::player::tracks();
        let (rows, row_of_track) = playlist_rows(&tracks, current, &filter);
        let model = Rc::new(slint::VecModel::from(rows.clone()));
        p.ui.set_tracks(ModelRc::from(model.clone()));
        *p.rows.borrow_mut() = rows;
        *p.row_of_track.borrow_mut() = row_of_track;
        *p.model.borrow_mut() = Some(model);
        p.list_version.set(Some(view.list_version));
        p.synced_current.set(current);
        *p.synced_filter.borrow_mut() = filter;
    } else if p.synced_current.get() != current {
        let old = p.synced_current.get();
        if let Some(i) = old {
            if Some(i) != current {
                set_row_active(p, i, false);
            }
        }
        if let Some(i) = current {
            if Some(i) != old {
                set_row_active(p, i, true);
            }
        }
        p.synced_current.set(current);
    }
    let active_row = current
        .and_then(|i| p.row_of_track.borrow().get(i).copied())
        .filter(|&r| r != usize::MAX)
        .map(|r| r as i32)
        .unwrap_or(-1);
    if p.ui.get_active_row() != active_row {
        p.ui.set_active_row(active_row);
    }
    // The cover is read on a worker thread, so the window never waits on a
    // big picture.
    if p.cover.borrow_mut().update(&view.track) {
        let has_cover = p.cover.borrow().image().is_some();
        if p.ui.get_has_cover() != has_cover {
            p.ui.set_has_cover(has_cover);
        }
        if let Some(cover) = p.cover.borrow().image() {
            p.ui.set_cover(cover);
        }
    }
    let (artist, title, album) = view.fields();
    if p.ui.get_now_artist().as_str() != artist {
        p.ui.set_now_artist(artist.into());
    }
    if p.ui.get_now_title().as_str() != title {
        p.ui.set_now_title(title.into());
    }
    if p.ui.get_now_album().as_str() != album {
        p.ui.set_now_album(album.into());
    }
    if p.ui.get_playing() != view.playing {
        p.ui.set_playing(view.playing);
    }
    if p.ui.get_has_track() != view.has_track {
        p.ui.set_has_track(view.has_track);
    }
    // The seek bar and its time texts.
    let progress = if view.has_track && view.duration > 0.0 {
        (view.position / view.duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    if (p.ui.get_progress() - progress).abs() > 0.001 {
        p.ui.set_progress(progress);
    }
    let elapsed = if view.has_track {
        clock_text(view.position)
    } else {
        "0:00".to_string()
    };
    if p.ui.get_elapsed_text().as_str() != elapsed {
        p.ui.set_elapsed_text(elapsed.into());
    }
    let total = if view.has_track && view.duration > 0.0 {
        clock_text(view.duration)
    } else {
        "--:--".to_string()
    };
    if p.ui.get_total_text().as_str() != total {
        p.ui.set_total_text(total.into());
    }
    if p.ui.get_shuffling() != view.shuffle {
        p.ui.set_shuffling(view.shuffle);
    }
    if p.ui.get_repeat_mode() != view.repeat as i32 {
        p.ui.set_repeat_mode(view.repeat as i32);
    }
    let loading_text = match loading {
        Some(n) => format!("Loading {n}"),
        None => String::new(),
    };
    if p.ui.get_loading_text().as_str() != loading_text {
        p.ui.set_loading_text(loading_text.into());
    }
    if p.surface.visible() {
        p.surface.pump();
    }
}

/// Mark one song's row as playing or not in the window's list model.
fn set_row_active(p: &PlaylistPanel, track_index: usize, active: bool) {
    let Some(row) = p.row_of_track.borrow().get(track_index).copied() else {
        return;
    };
    if row == usize::MAX {
        return;
    }
    let mut rows = p.rows.borrow_mut();
    let Some(item) = rows.get_mut(row) else {
        return;
    };
    if item.active == active {
        return;
    }
    item.active = active;
    if let Some(model) = p.model.borrow().as_ref() {
        model.set_row_data(row, item.clone());
    }
}

/// The rows of the playlist window: one heading for each album in the order
/// the albums first appear, then the songs of that album, indented. Also
/// gives the row of each song.
fn playlist_rows(
    tracks: &[crate::player::Track],
    current: Option<usize>,
    query: &str,
) -> (Vec<TrackItem>, Vec<usize>) {
    let needle = query.trim().to_lowercase();
    let matches = |track: &crate::player::Track| {
        needle.is_empty()
            || track.title.to_lowercase().contains(&needle)
            || track.artist.to_lowercase().contains(&needle)
            || track.album.to_lowercase().contains(&needle)
    };
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, track) in tracks.iter().enumerate() {
        if !matches(track) {
            continue;
        }
        let key = track.album.trim().to_lowercase();
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups.entry(key).or_default().push(i);
    }
    let mut rows = Vec::new();
    let mut row_of_track = vec![usize::MAX; tracks.len()];
    for key in order {
        let members = groups.remove(&key).unwrap_or_default();
        let first = &tracks[members[0]];
        let artist = common_artist(tracks, &members);
        let album = first.album.trim();
        let header = match (artist.as_str(), album.is_empty()) {
            ("", true) => String::new(),
            ("", false) => album.to_string(),
            (a, true) => a.to_string(),
            (a, false) => format!("{a} \u{2014} {album}"),
        };
        if !header.is_empty() {
            rows.push(TrackItem {
                title: header.into(),
                header: true,
                active: false,
                index: -1,
            });
        }
        for i in members {
            row_of_track[i] = rows.len();
            rows.push(TrackItem {
                title: tracks[i].title.clone().into(),
                header: false,
                active: current == Some(i),
                index: i as i32,
            });
        }
    }
    (rows, row_of_track)
}

/// The artist that the songs of an album share. Different artists on one
/// album give "Various artists".
fn common_artist(tracks: &[crate::player::Track], members: &[usize]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for &i in members {
        let name = tracks[i].artist.trim();
        if !name.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            names.push(name);
        }
    }
    match names.len() {
        0 => String::new(),
        1 => names[0].to_string(),
        _ => "Various artists".to_string(),
    }
}

/// The player changed: update the playlist window and every bar.
fn playlist_changed() {
    sync_playlist();
    crate::host::request_pump();
}

/// Show the playlist beside the media module, or bring it to the front.
pub fn open_playlist(anchor: i32) {
    let Some(p) = current_playlist() else {
        return;
    };
    if p.surface.visible() {
        // A click on the media module toggles the playlist: close it when it
        // has the focus, otherwise bring it to the front.
        let focused = unsafe { GetForegroundWindow() == p.surface.hwnd };
        if focused {
            hide_playlist();
        } else {
            unsafe {
                let _ = SetForegroundWindow(p.surface.hwnd);
            }
        }
        return;
    }
    close_panels(&[Panel::Playlist]);
    let dpi = p.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let w = (PLAYLIST_W as f32 * scale).round() as i32;
    let h = (PLAYLIST_H as f32 * scale).round() as i32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            PLAYLIST_STYLE,
            BOOL(0),
            PLAYLIST_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let (x, y) = playlist_place(anchor, outer_w, outer_h);
    p.surface.resize(w, h, dpi);
    // Reset the active row first, so the list scrolls to the current song
    // again when the window opens.
    p.ui.set_active_row(-1);
    sync_playlist_now(&p);
    p.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            p.surface.hwnd,
            HWND_TOP,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(p.surface.hwnd);
    }
    // Scroll to the current song again now that the list has its real size,
    // and once more after the window has laid out on screen.
    p.surface.pump();
    p.ui.set_active_row(-1);
    sync_playlist_now(&p);
    p.surface.paint_now();
    p.scroll_pending.set(true);
    unsafe {
        SetTimer(p.surface.hwnd, TIMER_PLAYLIST_SCROLL, 60, None);
    }
}

/// Where the playlist opens: beside the media module, clear of the bar.
fn playlist_place(anchor: i32, w: i32, h: i32) -> (i32, i32) {
    let mon = crate::monitor_rect();
    let gap = 8;
    let Some(bar) = crate::bar_rect() else {
        return (
            mon.left + ((mon.right - mon.left) - w) / 2,
            mon.top + ((mon.bottom - mon.top) - h) / 3,
        );
    };
    let (x, y) = match crate::bar_edge() {
        Edge::Bottom => (bar.left + anchor - w / 2, bar.top - h - gap),
        Edge::Top => (bar.left + anchor - w / 2, bar.bottom + gap),
        Edge::Left => (bar.right + gap, bar.top + anchor - h / 2),
        Edge::Right => (bar.left - w - gap, bar.top + anchor - h / 2),
    };
    let free = crate::free_rect(mon);
    (
        x.clamp(free.left, (free.right - w).max(free.left)),
        y.clamp(free.top, (free.bottom - h).max(free.top)),
    )
}

/// Close the playlist window. It stays alive, so it opens at once next time.
pub fn hide_playlist() {
    if let Some(p) = current_playlist() {
        p.scroll_pending.set(false);
        unsafe {
            let _ = KillTimer(p.surface.hwnd, TIMER_PLAYLIST_SCROLL);
        }
        p.surface.hide();
    }
    crate::tooltip::hide();
    crate::host::request_pump();
}

/// Apply the user's choice in the player's error dialog.
fn finish_failure(action: FailAction) {
    crate::player::resolve_failure(action);
    sync_playlist();
    crate::host::request_pump();
}

/// "Restart now" in the update dialog: copy the downloaded files in place
/// and exit, so the helper can start the new version.
fn restart_for_update() {
    match crate::update::install() {
        Ok(()) => crate::quit_for_update(),
        Err(e) => {
            crate::warn!("update: could not install the update: {e}");
            if let Some(p) = current_update() {
                p.ui.set_detail(format!("Could not install the update: {e}").into());
                p.surface.pump();
                p.surface.paint_now();
            }
        }
    }
}

/// "Restart later" or the X button: keep working and do not ask again this run.
fn hide_update_later() {
    if let Some(p) = current_update() {
        p.dismissed.set(true);
        p.surface.hide();
    }
    crate::host::request_pump();
}

/// Show the update dialog when a newer version is downloaded and waits for a
/// restart.
fn sync_update_dialog() {
    let Some(p) = current_update() else {
        return;
    };
    let Some(version) = crate::update::restart_ready() else {
        if p.surface.visible() {
            p.surface.hide();
        }
        return;
    };
    // The button already asked for the restart: do not ask again.
    if UPDATE_INSTALLING.load(Ordering::SeqCst) {
        return;
    }
    if p.dismissed.get() {
        return;
    }
    if p.surface.visible() && p.shown.borrow().as_str() == version {
        return;
    }
    *p.shown.borrow_mut() = version.clone();
    p.ui.set_heading("Update ready".into());
    p.ui.set_detail(
        format!(
            "Desktailor {version} has been downloaded. Restart the program now to use the new version, or later to keep working."
        )
        .into(),
    );
    if p.surface.visible() {
        p.surface.pump();
        p.surface.paint_now();
    } else {
        show_update_dialog(&p);
    }
}

/// Place the update dialog on the screen and show it.
fn show_update_dialog(p: &UpdatePanel) {
    let dpi = p.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let w = (UPDATE_W as f32 * scale).round() as i32;
    let h = (UPDATE_H as f32 * scale).round() as i32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            PLAYLIST_STYLE,
            BOOL(0),
            PLAYLIST_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let mon = crate::monitor_rect();
    let x = mon.left + ((mon.right - mon.left) - outer_w) / 2;
    let y = mon.top + ((mon.bottom - mon.top) - outer_h) / 3;
    p.surface.resize(w, h, dpi);
    p.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            p.surface.hwnd,
            HWND_TOPMOST,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(p.surface.hwnd);
    }
    p.surface.pump();
    p.surface.paint_now();
}

/// Show, update or close the player's error dialog.
fn sync_play_error() {
    let Some(p) = current_play_error() else {
        return;
    };
    let Some(f) = crate::player::failure() else {
        if p.surface.visible() {
            p.shown.set(0);
            p.surface.hide();
        }
        return;
    };
    if p.shown.get() == f.id && p.surface.visible() {
        return;
    }
    p.shown.set(f.id);
    let title = if f.title.trim().is_empty() {
        crate::player::title_from_path(&f.path)
    } else {
        f.title.clone()
    };
    let heading = format!("Cannot play \"{title}\".");
    p.ui.set_heading(heading.into());
    p.ui.set_detail(f.reason.into());
    p.ui.set_path(f.path.display().to_string().into());
    if p.surface.visible() {
        p.surface.pump();
        p.surface.paint_now();
    } else {
        show_play_error(&p);
    }
}

/// Place the player's error dialog on the screen and show it.
fn show_play_error(p: &PlayErrorPanel) {
    let dpi = p.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let w = (PLAY_ERROR_W as f32 * scale).round() as i32;
    let h = (PLAY_ERROR_H as f32 * scale).round() as i32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            PLAYLIST_STYLE,
            BOOL(0),
            PLAYLIST_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let mon = crate::monitor_rect();
    let x = mon.left + ((mon.right - mon.left) - outer_w) / 2;
    let y = mon.top + ((mon.bottom - mon.top) - outer_h) / 3;
    p.surface.resize(w, h, dpi);
    p.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            p.surface.hwnd,
            HWND_TOPMOST,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(p.surface.hwnd);
    }
    p.surface.pump();
    p.surface.paint_now();
}

unsafe extern "system" fn play_error_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(p) = current_play_error() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &p.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        // The title bar's X button: stop playback and close the dialog.
        WM_CLOSE => {
            finish_failure(FailAction::Stop);
            LRESULT(0)
        }
        WM_TIMER => {
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            surface.track_leave();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            surface.pointer_exited();
            LRESULT(0)
        }
        WM_SETFOCUS => {
            surface.active(true);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            surface.active(false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn update_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(p) = current_update() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &p.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        // The title bar's X button: keep working and do not ask again now.
        WM_CLOSE => {
            hide_update_later();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_UPDATE_POLL {
                sync_update_dialog();
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            surface.track_leave();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            surface.pointer_exited();
            LRESULT(0)
        }
        WM_SETFOCUS => {
            surface.active(true);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            surface.active(false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Show the tooltip of a playlist control. `lx`, `ly`, `lw`, `lh` are its place
/// in the window, in logical pixels, as the Slint layout puts it.
fn show_playlist_tip(id: i32, lx: f32, ly: f32, lw: f32, lh: f32) {
    let Some(p) = current_playlist() else {
        return;
    };
    if !p.surface.visible() {
        return;
    }
    let view = crate::player::view();
    let text = match id {
        0 => "Previous".to_string(),
        1 => if view.playing { "Pause" } else { "Play" }.to_string(),
        2 => "Stop".to_string(),
        3 => "Next".to_string(),
        4 => if view.shuffle {
            "Shuffle: on"
        } else {
            "Shuffle: off"
        }
        .to_string(),
        5 => if view.repeat == 1 {
            "Repeat all: on"
        } else {
            "Repeat all: off"
        }
        .to_string(),
        6 => if view.repeat == 2 {
            "Repeat one: on"
        } else {
            "Repeat one: off"
        }
        .to_string(),
        _ => return,
    };
    let scale = p.surface.dpi() as f32 / 96.0;
    let mut origin = POINT::default();
    unsafe {
        let _ = ClientToScreen(p.surface.hwnd, &mut origin);
    }
    let item = crate::tooltip::Item {
        x: origin.x + (lx * scale).round() as i32,
        y: origin.y + (ly * scale).round() as i32,
        width: (lw * scale).round() as i32,
        height: (lh * scale).round() as i32,
    };
    crate::tooltip::show_near(&text, item);
}

/// Ask Windows for files, or for one folder. Empty when the user cancels.
fn pick_paths(owner: HWND, folder: bool) -> Vec<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = match CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL) {
            Ok(d) => d,
            Err(e) => {
                crate::warn!("playlist: cannot open the file chooser: {e}");
                return Vec::new();
            }
        };
        if let Ok(options) = dialog.GetOptions() {
            let mut flags =
                options | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST;
            if folder {
                flags |= FOS_PICKFOLDERS;
            }
            let _ = dialog.SetOptions(flags);
        }
        if !folder {
            let filters = [
                COMDLG_FILTERSPEC {
                    pszName: w!("Audio and playlists"),
                    pszSpec: w!(
                        "*.mp3;*.flac;*.wav;*.ogg;*.oga;*.opus;*.m4a;*.aac;*.m3u;*.m3u8;*.pls"
                    ),
                },
                COMDLG_FILTERSPEC {
                    pszName: w!("All files"),
                    pszSpec: w!("*.*"),
                },
            ];
            let _ = dialog.SetFileTypes(&filters);
        }
        if dialog.Show(owner).is_err() {
            return Vec::new();
        }
        let Ok(items) = dialog.GetResults() else {
            return Vec::new();
        };
        let count = items.GetCount().unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..count {
            let Ok(item) = items.GetItemAt(i) else {
                continue;
            };
            let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) else {
                continue;
            };
            if name.0.is_null() {
                continue;
            }
            let text = name.to_string();
            CoTaskMemFree(Some(name.0 as *const c_void));
            if let Ok(text) = text {
                if !text.is_empty() {
                    out.push(PathBuf::from(text));
                }
            }
        }
        out
    }
}

/// Ask Windows where to save a layout pack. None when the user cancels.
fn pick_pack_save(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?;
        if let Ok(options) = dialog.GetOptions() {
            let _ = dialog.SetOptions(options | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM);
        }
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: w!("Desktailor layout pack"),
                pszSpec: w!("*.json"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All files"),
                pszSpec: w!("*.*"),
            },
        ];
        let _ = dialog.SetFileTypes(&filters);
        let _ = dialog.SetDefaultExtension(w!("json"));
        let _ = dialog.SetFileName(w!("desktailor-pack.json"));
        if dialog.Show(owner).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        path_from_item(&item)
    }
}

/// Ask Windows for the layout pack to import. None when the user cancels.
fn pick_pack_open(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        if let Ok(options) = dialog.GetOptions() {
            let _ = dialog.SetOptions(options | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST);
        }
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: w!("Desktailor layout pack"),
                pszSpec: w!("*.json"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All files"),
                pszSpec: w!("*.*"),
            },
        ];
        let _ = dialog.SetFileTypes(&filters);
        if dialog.Show(owner).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        path_from_item(&item)
    }
}

/// Ask Windows where to save a settings backup. None when the user cancels.
fn pick_backup_save(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?;
        if let Ok(options) = dialog.GetOptions() {
            let _ = dialog.SetOptions(options | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM);
        }
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: w!("Desktailor settings backup"),
                pszSpec: w!("*.json"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All files"),
                pszSpec: w!("*.*"),
            },
        ];
        let _ = dialog.SetFileTypes(&filters);
        let _ = dialog.SetDefaultExtension(w!("json"));
        let _ = dialog.SetFileName(w!("desktailor-backup.json"));
        if dialog.Show(owner).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        path_from_item(&item)
    }
}

/// Ask Windows for the settings backup to restore. None when the user cancels.
fn pick_backup_open(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        if let Ok(options) = dialog.GetOptions() {
            let _ = dialog.SetOptions(options | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST);
        }
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: w!("Desktailor settings backup"),
                pszSpec: w!("*.json"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All files"),
                pszSpec: w!("*.*"),
            },
        ];
        let _ = dialog.SetFileTypes(&filters);
        if dialog.Show(owner).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        path_from_item(&item)
    }
}

/// The file system path of a dialog result, when it has one.
unsafe fn path_from_item(item: &windows::Win32::UI::Shell::IShellItem) -> Option<PathBuf> {
    let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    if name.0.is_null() {
        return None;
    }
    let text = name.to_string();
    CoTaskMemFree(Some(name.0 as *const c_void));
    let text = text.ok()?;
    (!text.is_empty()).then(|| PathBuf::from(text))
}

/// Ask Windows where to save the playlist. None when the user cancels.
fn pick_save_path(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?;
        if let Ok(options) = dialog.GetOptions() {
            let _ = dialog.SetOptions(options | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM);
        }
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: w!("M3U playlist"),
                pszSpec: w!("*.m3u"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All files"),
                pszSpec: w!("*.*"),
            },
        ];
        let _ = dialog.SetFileTypes(&filters);
        let _ = dialog.SetDefaultExtension(w!("m3u"));
        let _ = dialog.SetFileName(w!("playlist.m3u"));
        if dialog.Show(owner).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        if name.0.is_null() {
            return None;
        }
        let text = name.to_string();
        CoTaskMemFree(Some(name.0 as *const c_void));
        let text = text.ok()?;
        if text.is_empty() {
            None
        } else {
            Some(PathBuf::from(text))
        }
    }
}

unsafe extern "system" fn playlist_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(p) = current_playlist() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &p.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        // The title bar's X button: close the window, keep it for next time.
        WM_CLOSE => {
            hide_playlist();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_PLAYLIST_SCROLL {
                let _ = KillTimer(hwnd, TIMER_PLAYLIST_SCROLL);
                if p.scroll_pending.replace(false) {
                    surface.pump();
                    p.ui.set_active_row(-1);
                    sync_playlist_now(&p);
                    surface.paint_now();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            p.surface.track_leave();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            if p.dragging.get() {
                // A stream of mouse moves keeps WM_PAINT waiting, so draw the
                // frame at once: the scroll bar follows the pointer smoothly.
                surface.paint_now();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            crate::tooltip::hide();
            p.surface.pointer_exited();
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wparam.0 as u32) {
                if !c.is_control() {
                    surface.key_pressed(c.to_string());
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_pressed(key);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_released(key);
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            surface.active(true);
            p.ui.invoke_focus_filter();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            surface.active(false);
            crate::tooltip::hide();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            crate::tooltip::hide();
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            p.dragging.set(true);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            p.dragging.set(false);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            p.dragging.set(false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as u16 as i16 as i32) / 120;
            if notches != 0 {
                let (sx, sy) = mouse_pos(lparam);
                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                surface.pointer_scrolled(pt.x, pt.y, notches);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ------------------------------------------------------------- calendar ---

/// The window style of the calendar window: a normal window with a title bar.
const CALENDAR_STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0);
const CALENDAR_EX_STYLE: WINDOW_EX_STYLE = WS_EX_TOOLWINDOW;

fn create_calendar_window() -> Result<HWND, String> {
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(calendar_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("OfficiumseraCalendarWindow"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            CALENDAR_EX_STYLE,
            w!("OfficiumseraCalendarWindow"),
            w!("Desktailor Calendar"),
            CALENDAR_STYLE,
            0,
            0,
            CALENDAR_W,
            CALENDAR_H,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| e.to_string())
    }
}

/// Put the shown month into the calendar window.
fn sync_calendar(c: &CalendarPanel) {
    let today = crate::calendar::today();
    let (y, m) = (c.year.get(), c.month.get());
    let selected = c.selected.get();
    let first = crate::calendar::weekday(y, m, 1) as i32;
    let (sy, sm, sd) = crate::calendar::add_days(y, m, 1, -first);
    let list = c.reminders.borrow().clone();
    let mut days: Vec<CalendarDay> = Vec::with_capacity(42);
    for i in 0..42 {
        let (dy, dm, dd) = crate::calendar::add_days(sy, sm, sd, i);
        let key = crate::calendar::date_key(dy, dm, dd);
        days.push(CalendarDay {
            day: dd as i32,
            in_month: dy == y && dm == m,
            today: (dy, dm, dd) == today,
            holiday: crate::calendar::is_holiday(dy, dm, dd),
            reminder: crate::calendar::has_reminder(&key, &list),
            selected: (dy, dm, dd) == selected,
        });
    }
    c.ui.set_month_title(crate::calendar::month_title(y, m).into());
    c.ui.set_days(ModelRc::new(slint::VecModel::from(days)));
    c.ui.set_selected_label(crate::calendar::long_date(selected.0, selected.1, selected.2).into());
    let holiday = crate::calendar::holiday_name(selected.0, selected.1, selected.2).unwrap_or("");
    c.ui.set_selected_holiday(holiday.into());
    let key = crate::calendar::date_key(selected.0, selected.1, selected.2);
    let items: Vec<slint::SharedString> = list
        .iter()
        .filter(|(d, _)| d == &key)
        .map(|(_, text)| slint::SharedString::from(text.as_str()))
        .collect();
    c.ui.set_reminders(ModelRc::new(slint::VecModel::from(items)));
    let is24 = calendar_is_24h();
    let alarms: Vec<slint::SharedString> = c
        .alarms
        .borrow()
        .iter()
        .map(|alarm| {
            let time = crate::calendar::format_alarm_time(&alarm.time, is24);
            let once = if alarm.daily { "" } else { " (once)" };
            slint::SharedString::from(format!("{time}  {}{once}", alarm.label))
        })
        .collect();
    c.ui.set_alarms(ModelRc::new(slint::VecModel::from(alarms)));
    update_calendar_world(c);
    if c.surface.visible() {
        c.surface.pump();
    }
}

/// Put the world clock column into the calendar window: the chosen cities,
/// their times now, and the cities that can still be added. Reads the config,
/// so a change in the settings window or the calendar is always current.
fn update_calendar_world(c: &CalendarPanel) {
    let wc = file_config().world_clocks;
    let is24 = calendar_is_24h();
    c.ui.set_world_enabled(wc.enabled);
    let items: Vec<WorldClockItem> = if wc.enabled {
        wc.clocks
            .iter()
            .filter_map(|name| {
                let city = crate::world_clock::city(name)?;
                let t = crate::world_clock::time_now(city, is24)?;
                Some(WorldClockItem {
                    city: city.name.into(),
                    time: t.time.into(),
                    day: t.day.into(),
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    c.ui
        .set_world_clocks(ModelRc::new(slint::VecModel::from(items)));
    let options: Vec<slint::SharedString> = if wc.enabled {
        crate::world_clock::CITIES
            .iter()
            .filter(|city| {
                !wc.clocks
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(city.name))
            })
            .map(|city| slint::SharedString::from(city.name))
            .collect()
    } else {
        Vec::new()
    };
    c.ui
        .set_world_options(ModelRc::new(slint::VecModel::from(options)));
    if !wc.enabled || wc.clocks.len() >= crate::world_clock::MAX_CLOCKS {
        c.ui.set_world_menu(false);
    }
}

/// Add a city to the world clock column.
fn add_calendar_world(name: slint::SharedString) {
    let mut cfg = file_config().world_clocks;
    cfg.clocks = crate::world_clock::clean_clocks(&cfg.clocks);
    let Some(city) = crate::world_clock::city(name.as_str()) else {
        return;
    };
    let shown = cfg
        .clocks
        .iter()
        .any(|n| n.eq_ignore_ascii_case(city.name));
    if !shown && cfg.clocks.len() < crate::world_clock::MAX_CLOCKS {
        cfg.clocks.push(city.name.to_string());
        if let Err(e) = crate::config::set_world_clocks(&config_path(), &cfg) {
            crate::warn!("calendar: could not save the world clocks: {e}");
        } else {
            crate::mark_program_save();
            push_values();
        }
    }
    if let Some(c) = current_calendar() {
        c.ui.set_world_menu(false);
        sync_calendar(&c);
    }
    crate::host::request_pump();
}

/// Remove one city from the world clock column.
fn remove_calendar_world(index: i32) {
    let mut cfg = file_config().world_clocks;
    cfg.clocks = crate::world_clock::clean_clocks(&cfg.clocks);
    let i = index.max(0) as usize;
    if i < cfg.clocks.len() {
        cfg.clocks.remove(i);
        if let Err(e) = crate::config::set_world_clocks(&config_path(), &cfg) {
            crate::warn!("calendar: could not save the world clocks: {e}");
        } else {
            crate::mark_program_save();
            push_values();
        }
    }
    if let Some(c) = current_calendar() {
        sync_calendar(&c);
    }
    crate::host::request_pump();
}

/// Move the shown month by `delta` months and select a day in it.
fn shift_calendar_month(delta: i32) {
    let Some(c) = current_calendar() else {
        return;
    };
    let mut y = c.year.get();
    let mut m = c.month.get() as i32 + delta;
    while m < 1 {
        m += 12;
        y -= 1;
    }
    while m > 12 {
        m -= 12;
        y += 1;
    }
    let m = m as u32;
    c.year.set(y);
    c.month.set(m);
    let today = crate::calendar::today();
    c.selected.set(if (y, m) == (today.0, today.1) {
        today
    } else {
        (y, m, 1)
    });
    sync_calendar(&c);
}

fn add_calendar_reminder() {
    let Some(c) = current_calendar() else {
        return;
    };
    let text = c.ui.get_reminder_input().trim().to_string();
    if text.is_empty() {
        return;
    }
    let (y, m, d) = c.selected.get();
    let key = crate::calendar::date_key(y, m, d);
    c.reminders.borrow_mut().push((key, text));
    save_calendar(&c);
    c.ui.set_reminder_input("".into());
    sync_calendar(&c);
    crate::host::request_pump();
}

fn remove_calendar_reminder(index: i32) {
    let Some(c) = current_calendar() else {
        return;
    };
    let (y, m, d) = c.selected.get();
    let key = crate::calendar::date_key(y, m, d);
    let mut list = c.reminders.borrow_mut();
    let mut seen = 0;
    let mut remove_at = None;
    for (i, (date, _)) in list.iter().enumerate() {
        if date == &key {
            if seen == index.max(0) as usize {
                remove_at = Some(i);
                break;
            }
            seen += 1;
        }
    }
    if let Some(i) = remove_at {
        list.remove(i);
    }
    drop(list);
    save_calendar(&c);
    sync_calendar(&c);
    crate::host::request_pump();
}

/// Whether the active bar's clock uses the 24-hour face.
fn calendar_is_24h() -> bool {
    crate::current_bar().clock.format.is_24h()
}

/// Give the calendar window the hour and minute lists for the clock's
/// 12/24-hour mode. The hour list is 0..23 or 1..12.
fn set_calendar_clock(ui: &CalendarWindow, is24: bool) {
    let hours: Vec<slint::SharedString> = if is24 {
        (0..24).map(|h| format!("{h:02}").into()).collect()
    } else {
        (1..=12).map(|h| h.to_string().into()).collect()
    };
    let minutes: Vec<slint::SharedString> = (0..60).map(|m| format!("{m:02}").into()).collect();
    ui.set_clock_24h(is24);
    ui.set_hour_options(ModelRc::new(slint::VecModel::from(hours)));
    ui.set_minute_options(ModelRc::new(slint::VecModel::from(minutes)));
}

fn add_calendar_alarm(hour: i32, minute: i32, once: bool) {
    let Some(c) = current_calendar() else {
        return;
    };
    let label = c.ui.get_alarm_input().trim().to_string();
    if label.is_empty() {
        return;
    }
    let time = format!("{:02}:{:02}", hour.clamp(0, 23), minute.clamp(0, 59));
    if !crate::calendar::valid_alarm_time(&time) {
        return;
    }
    c.alarms.borrow_mut().push(crate::calendar::Alarm {
        time,
        label,
        daily: !once,
    });
    save_calendar(&c);
    c.ui.set_alarm_input("".into());
    sync_calendar(&c);
    crate::host::request_pump();
}

fn remove_calendar_alarm(index: i32) {
    let Some(c) = current_calendar() else {
        return;
    };
    let mut list = c.alarms.borrow_mut();
    let i = index.max(0) as usize;
    if i < list.len() {
        list.remove(i);
    }
    drop(list);
    save_calendar(&c);
    sync_calendar(&c);
    crate::host::request_pump();
}

fn save_calendar(c: &CalendarPanel) {
    if let Err(e) = crate::calendar::save_reminders(&c.reminders.borrow()) {
        crate::warn!("calendar: could not save the reminders: {e}");
    }
    if let Err(e) = crate::calendar::save_alarms(&c.alarms.borrow()) {
        crate::warn!("calendar: could not save the alarms: {e}");
    }
}

/// True while the calendar window is on screen.
pub fn calendar_open() -> bool {
    match current_calendar() {
        Some(c) => c.surface.visible(),
        None => false,
    }
}

/// Show the calendar beside the clock, which starts at `offset` device pixels
/// along the bar and is `length` pixels long.
pub fn open_calendar(offset: i32, length: i32) {
    let Some(c) = current_calendar() else {
        return;
    };
    if c.surface.visible() {
        unsafe {
            let _ = SetForegroundWindow(c.surface.hwnd);
        }
        return;
    }
    close_panels(&[Panel::Calendar]);
    c.reminders.replace(crate::calendar::load_reminders());
    c.alarms.replace(crate::calendar::load_alarms());
    set_calendar_clock(&c.ui, calendar_is_24h());
    c.ui.set_alarm_menu(0);
    c.ui.set_alarm_once(false);
    c.ui.set_world_menu(false);
    let dpi = c.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let logical_w = CALENDAR_W + if file_config().world_clocks.enabled { WORLD_W } else { 0 };
    let w = (logical_w as f32 * scale).round() as i32;
    let h = (CALENDAR_H as f32 * scale).round() as i32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            CALENDAR_STYLE,
            BOOL(0),
            CALENDAR_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let anchor = offset + length / 2 - outer_w / 2;
    let (x, y) = place(anchor, outer_w, outer_h);
    c.surface.resize(w, h, dpi);
    sync_calendar(&c);
    c.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            c.surface.hwnd,
            HWND_TOP,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
    }
    activate(c.surface.hwnd);
    c.ui.invoke_focus_input();
    c.surface.pump();
    c.surface.paint_now();
    // The world clock times follow the minute while the window stays open.
    CALENDAR_TICK.with(|timer| {
        timer.borrow().start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(15),
            || {
                if let Some(c) = current_calendar() {
                    if c.surface.visible() {
                        update_calendar_world(&c);
                        c.surface.queue_pump();
                    }
                }
            },
        );
    });
}

/// Close the calendar window. It stays alive for next time.
pub fn hide_calendar() {
    CALENDAR_TICK.with(|timer| timer.borrow().stop());
    if let Some(c) = current_calendar() {
        c.surface.hide();
    }
    crate::tooltip::hide();
    crate::host::request_pump();
}

/// Read the alarm list again, after a one-time alarm rang and went away.
pub fn refresh_calendar_alarms() {
    if let Some(c) = current_calendar() {
        c.alarms.replace(crate::calendar::load_alarms());
        sync_calendar(&c);
    }
}

unsafe extern "system" fn calendar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(c) = current_calendar() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &c.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_CLOSE => {
            hide_calendar();
            LRESULT(0)
        }
        WM_TIMER => {
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            surface.track_leave();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            crate::tooltip::hide();
            surface.pointer_exited();
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                if !ch.is_control() {
                    surface.key_pressed(ch.to_string());
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_pressed(key);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_released(key);
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            surface.active(true);
            c.ui.invoke_focus_input();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            surface.active(false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ----------------------------------------------------------- task manager ---

/// The task manager window: a normal window with a title bar, like the notes
/// window.
fn create_task_manager_window() -> Result<HWND, String> {
    create_tool_window(
        w!("OfficiumseraTaskManagerWindow"),
        w!("Desktailor Task Manager"),
        task_manager_wnd_proc,
        TM_W,
        TM_H,
    )
}

/// The rows for the window from the sample, filtered and sorted.
fn task_manager_rows(p: &TaskManagerPanel) -> Vec<ProcRow> {
    let filter = p.filter.borrow().clone();
    let (col, desc) = p.sort.get();
    let rows = crate::processes::view(&p.procs.borrow(), &filter, col, desc);
    let out = rows
        .iter()
        .map(|proc| ProcRow {
            name: proc.name.as_str().into(),
            pid: proc.pid as i32,
            cpu: format!("{:.1}%", proc.cpu).into(),
            memory: crate::processes::format_memory(proc.memory).into(),
        })
        .collect::<Vec<_>>();
    *p.rows.borrow_mut() = rows;
    out
}

/// Put the newest rows, the selection and the summary into the window. When
/// the row count stays the same, the rows change in place, so the list keeps
/// its scroll place while the CPU values move.
fn refresh_task_manager(p: &TaskManagerPanel) {
    let rows = task_manager_rows(p);
    let mut shown = p.shown.borrow_mut();
    let model = p.model.borrow().clone();
    match model {
        Some(model) if shown.len() == rows.len() => {
            for (i, row) in rows.into_iter().enumerate() {
                let same = shown.get(i).is_some_and(|old| {
                    old.name == row.name
                        && old.pid == row.pid
                        && old.cpu == row.cpu
                        && old.memory == row.memory
                });
                if !same {
                    model.set_row_data(i, row.clone());
                    if let Some(slot) = shown.get_mut(i) {
                        *slot = row;
                    }
                }
            }
        }
        _ => {
            let model = Rc::new(slint::VecModel::from(rows.clone()));
            p.ui.set_procs(ModelRc::from(model.clone()));
            *p.model.borrow_mut() = Some(model);
            *shown = rows;
        }
    }
    drop(shown);
    let selected = p
        .selected_pid
        .get()
        .and_then(|pid| p.rows.borrow().iter().position(|r| r.pid == pid))
        .map(|i| i as i32)
        .unwrap_or(-1);
    if selected < 0 {
        p.selected_pid.set(None);
        if p.pending_end.get().is_some() {
            p.pending_end.set(None);
            p.ui.set_confirm_end(false);
        }
    }
    if p.ui.get_selected() != selected {
        p.ui.set_selected(selected);
    }
    let (col, desc) = p.sort.get();
    if p.ui.get_sort_col() != col as i32 {
        p.ui.set_sort_col(col as i32);
    }
    if p.ui.get_sort_desc() != desc {
        p.ui.set_sort_desc(desc);
    }
    let summary = crate::processes::summary(
        &p.procs.borrow(),
        crate::processes::memory_used_percent(),
    );
    if p.ui.get_summary().as_str() != summary {
        p.ui.set_summary(summary.into());
    }
}

/// The process the selected row stands for, when there is one.
fn task_manager_selected(p: &TaskManagerPanel) -> Option<crate::processes::ProcInfo> {
    let pid = p.selected_pid.get()?;
    p.rows.borrow().iter().find(|r| r.pid == pid).cloned()
}

/// A click on a row: select it and show its file path.
fn task_manager_pick(row: i32) {
    let Some(t) = current_task_manager() else {
        return;
    };
    let Some(proc) = t.rows.borrow().get(row.max(0) as usize).cloned() else {
        return;
    };
    t.selected_pid.set(Some(proc.pid));
    t.pending_end.set(None);
    t.ui.set_confirm_end(false);
    t.ui.set_selected(row);
    let path = crate::processes::path_of(proc.pid);
    let status = if path.is_empty() {
        proc.name.clone()
    } else {
        path
    };
    t.ui.set_status(status.into());
    t.surface.queue_pump();
}

/// End the selected process. Windows shows an error for a process that runs
/// as administrator.
fn task_manager_end() {
    let Some(t) = current_task_manager() else {
        return;
    };
    let Some(proc) = task_manager_selected(&t) else {
        return;
    };
    // A second click confirms, so a stray click cannot end a process (or
    // Desktailor itself).
    if t.pending_end.get() != Some(proc.pid) {
        t.pending_end.set(Some(proc.pid));
        t.ui.set_confirm_end(true);
        t.ui
            .set_status(format!("Click Confirm end? again to end {}.", proc.name).into());
        t.surface.queue_pump();
        return;
    }
    t.pending_end.set(None);
    t.ui.set_confirm_end(false);
    let status = match crate::processes::end(proc.pid) {
        Ok(()) => format!("Ended {}", proc.name),
        Err(e) => format!("Could not end {}: {e}", proc.name),
    };
    t.ui.set_status(status.into());
    t.surface.queue_pump();
}

/// Open File Explorer with the selected process's file marked.
fn task_manager_open_location() {
    let Some(t) = current_task_manager() else {
        return;
    };
    let Some(proc) = task_manager_selected(&t) else {
        return;
    };
    let path = crate::processes::path_of(proc.pid);
    if path.is_empty() {
        t.ui.set_status("This process has no file path.".into());
        t.surface.queue_pump();
        return;
    }
    if !std::path::Path::new(&path).exists() {
        t.ui.set_status("The file no longer exists.".into());
        t.surface.queue_pump();
        return;
    }
    use std::os::windows::process::CommandExt;
    let status = match std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path))
        .spawn()
    {
        Ok(_) => "Opened in File Explorer".to_string(),
        Err(e) => format!("Could not open File Explorer: {e}"),
    };
    t.ui.set_status(status.into());
    t.surface.queue_pump();
}

/// Copy the selected process's file path to the clipboard.
fn task_manager_copy_path() {
    let Some(t) = current_task_manager() else {
        return;
    };
    let Some(proc) = task_manager_selected(&t) else {
        return;
    };
    let path = crate::processes::path_of(proc.pid);
    if path.is_empty() {
        t.ui.set_status("This process has no file path.".into());
    } else {
        crate::modules::clipboard::copy_text(&path);
        t.ui.set_status("Copied the path.".into());
    }
    t.surface.queue_pump();
}

/// Show the task manager window in the middle of the bar's screen.
pub fn open_task_manager() {
    let Some(t) = current_task_manager() else {
        return;
    };
    if t.surface.visible() {
        unsafe {
            let _ = SetForegroundWindow(t.surface.hwnd);
        }
        return;
    }
    close_panels(&[]);
    let dpi = t.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let w = (TM_W as f32 * scale).round() as i32;
    let h = (TM_H as f32 * scale).round() as i32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            CALENDAR_STYLE,
            BOOL(0),
            CALENDAR_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let (x, y) = match t.last_pos.get() {
        Some((lx, ly)) => {
            let mon = crate::monitor_rect();
            let free = crate::free_rect(mon);
            (
                lx.clamp(free.left, (free.right - outer_w).max(free.left)),
                ly.clamp(free.top, (free.bottom - outer_h).max(free.top)),
            )
        }
        None => settings_place(outer_w, outer_h),
    };
    *t.filter.borrow_mut() = String::new();
    t.ui.set_filter_text("".into());
    t.ui.set_status("".into());
    t.selected_pid.set(None);
    t.pending_end.set(None);
    t.ui.set_confirm_end(false);
    t.serial.set(0);
    t.procs.borrow_mut().clear();
    t.rows.borrow_mut().clear();
    t.shown.borrow_mut().clear();
    *t.model.borrow_mut() = None;
    *t.sampler.borrow_mut() = Some(crate::processes::Sampler::start());
    t.surface.resize(w, h, dpi);
    refresh_task_manager(&t);
    t.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            t.surface.hwnd,
            HWND_TOP,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
    }
    activate(t.surface.hwnd);
    t.ui.invoke_focus_filter();
    t.surface.pump();
    t.surface.paint_now();
    unsafe {
        SetTimer(t.surface.hwnd, TIMER_TASKMGR_TICK, 250, None);
    }
}

/// Close the task manager window. It stays alive, so it opens at once next
/// time. The sampler thread stops too.
pub fn hide_task_manager() {
    if let Some(t) = current_task_manager() {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(t.surface.hwnd, &mut rc) }.is_ok() {
            t.last_pos.set(Some((rc.left, rc.top)));
        }
        unsafe {
            let _ = KillTimer(t.surface.hwnd, TIMER_TASKMGR_TICK);
        }
        *t.sampler.borrow_mut() = None;
        t.surface.hide();
    }
    crate::tooltip::hide();
    crate::host::request_pump();
}

/// Pull the newest process sample into the open window.
fn task_manager_tick(t: &TaskManagerPanel) {
    if !t.surface.visible() {
        return;
    }
    let sample = t.sampler.borrow().as_ref().and_then(|s| s.latest());
    let Some(sample) = sample else {
        return;
    };
    if sample.serial == t.serial.get() {
        return;
    }
    t.serial.set(sample.serial);
    *t.procs.borrow_mut() = sample.procs;
    refresh_task_manager(t);
    t.surface.pump();
}

unsafe extern "system" fn task_manager_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(m) = current_task_manager() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &m.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_CLOSE => {
            hide_task_manager();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_TASKMGR_TICK {
                task_manager_tick(&m);
                return LRESULT(0);
            }
            if wparam.0 == TIMER_QUEUE_DRAW {
                let _ = KillTimer(hwnd, TIMER_QUEUE_DRAW);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            surface.track_leave();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            crate::tooltip::hide();
            surface.pointer_exited();
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as u16 as i16 as i32) / 120;
            if notches != 0 {
                let (sx, sy) = mouse_pos(lparam);
                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                surface.pointer_scrolled(pt.x, pt.y, notches);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                if !ch.is_control() {
                    surface.key_pressed(ch.to_string());
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_pressed(key);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_released(key);
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            surface.active(true);
            m.ui.invoke_focus_filter();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            surface.active(false);
            crate::tooltip::hide();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// --------------------------------------------------------------- notes ---

fn create_tool_window(
    class: PCWSTR,
    title: PCWSTR,
    proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    w: i32,
    h: i32,
) -> Result<HWND, String> {
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(proc),
            hInstance: hinstance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // The gear the bar shows and the settings window use, so every
            // program window has the same icon in its title bar.
            hIcon: gear_icon(32).unwrap_or_default(),
            hIconSm: gear_icon(16).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            CALENDAR_EX_STYLE,
            class,
            title,
            CALENDAR_STYLE,
            0,
            0,
            w,
            h,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| e.to_string())
    }
}

/// The note list model the window shows, from the notes store.
fn notes_model() -> ModelRc<NoteItem> {
    let (list, current) = crate::modules::notes::snapshot();
    let items: Vec<NoteItem> = list
        .iter()
        .enumerate()
        .map(|(i, note)| NoteItem {
            title: crate::modules::notes::title_of(note).into(),
            current: i == current,
        })
        .collect();
    ModelRc::new(slint::VecModel::from(items))
}

/// Put the note list and the current index in the window. The text box is
/// left alone while the user types in it.
fn refresh_notes(n: &NotesPanel) {
    let (list, current) = crate::modules::notes::snapshot();
    n.ui.set_full(list.len() >= crate::modules::notes::NOTES_MAX);
    n.ui.set_notes(notes_model());
    n.ui.set_current(current as i32);
}

/// Open another note in the notes window: the list, the text and the caret.
fn select_note(index: i32) {
    let Some(n) = current_notes() else {
        return;
    };
    let index = index.max(0) as usize;
    crate::modules::notes::set_current(index);
    let note = crate::modules::notes::current_note();
    n.ui.set_text(note.text.into());
    refresh_notes(&n);
    n.ui.invoke_focus_note();
    n.surface.pump();
}

/// Add a note and open it. Nothing happens when the list is full.
fn add_note() {
    // The New button is greyed out at the limit; nothing to do if asked.
    if crate::modules::notes::new_note().is_none() {
        return;
    }
    let Some(n) = current_notes() else {
        return;
    };
    let note = crate::modules::notes::current_note();
    n.ui.set_text(note.text.into());
    refresh_notes(&n);
    n.ui.invoke_focus_note();
    n.surface.pump();
}

/// Delete the note at `index` and show the one that takes its place.
fn remove_note(index: usize) {
    crate::modules::notes::delete_note(index);
    let Some(n) = current_notes() else {
        return;
    };
    let note = crate::modules::notes::current_note();
    n.ui.set_text(note.text.into());
    refresh_notes(&n);
    n.surface.pump();
}

/// The saved text of the current note, for other modules that ask.
pub fn notes_text() -> String {
    crate::modules::notes::current_note().text
}

/// True while the notes window is on screen.
pub fn notes_open() -> bool {
    match current_notes() {
        Some(n) => n.surface.visible(),
        None => false,
    }
}

/// Show the notes window beside the module, which starts at `offset` device
/// pixels along the bar and is `length` pixels long.
pub fn open_notes(offset: i32, length: i32) {
    let Some(n) = current_notes() else {
        return;
    };
    if n.surface.visible() {
        unsafe {
            let _ = SetForegroundWindow(n.surface.hwnd);
        }
        return;
    }
    close_panels(&[Panel::Notes]);
    let dpi = n.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let w = (NOTES_W as f32 * scale).round() as i32;
    let h = (NOTES_H as f32 * scale).round() as i32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            CALENDAR_STYLE,
            BOOL(0),
            CALENDAR_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let anchor = offset + length / 2 - outer_w / 2;
    let (x, y) = place(anchor, outer_w, outer_h);
    n.surface.resize(w, h, dpi);
    n.ui.set_text(notes_text().into());
    refresh_notes(&n);
    n.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            n.surface.hwnd,
            HWND_TOP,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
    }
    activate(n.surface.hwnd);
    n.ui.invoke_focus_note();
    n.surface.pump();
    n.surface.paint_now();
}

/// Close the notes window. The text is saved as it is typed.
pub fn hide_notes() {
    if let Some(n) = current_notes() {
        n.surface.hide();
    }
    crate::host::request_pump();
}

unsafe extern "system" fn notes_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(n) = current_notes() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &n.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_CLOSE => {
            hide_notes();
            LRESULT(0)
        }
        WM_TIMER => {
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                if !ch.is_control() {
                    surface.key_pressed(ch.to_string());
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if vk == VK_RETURN.0 as u32 {
                surface.key_pressed("\n".to_string());
            } else if let Some(key) = special_key(vk) {
                surface.key_pressed(key);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_released(key);
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            surface.active(true);
            n.ui.invoke_focus_note();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            surface.active(false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ------------------------------------------------------------ pet panel ---

/// Put the pet's name, face, meters and level into the panel. A panel that is
/// on screen while the needs game is turned off hides itself.
pub fn refresh_pet_panel() {
    let Some(p) = current_pet_panel() else {
        return;
    };
    let Some(stats) = crate::modules::pet::stats() else {
        if p.surface.visible() {
            unsafe {
                let _ = KillTimer(p.surface.hwnd, TIMER_PET_TICK);
            }
            p.surface.hide();
            crate::host::request_pump();
        }
        return;
    };
    p.ui.set_pet_name(stats.name.into());
    p.ui.set_kind(stats.kind.code());
    p.ui.set_mood(stats.mood.into());
    p.ui.set_message(stats.message.into());
    p.ui.set_fullness(stats.fullness);
    p.ui.set_joy(stats.joy);
    p.ui.set_energy(stats.energy);
    p.ui.set_level(stats.level as i32);
    p.ui.set_to_next(stats.to_next as i32);
    p.ui.set_asleep(stats.asleep);
    // The panel pet blinks now and then while awake, and hops and shows its
    // badge when an action runs, like the pet on the bar. A sleeping pet keeps
    // its eyes shut.
    let now = std::time::Instant::now();
    if stats.asleep {
        p.blink_until.set(None);
    } else if now >= p.blink_at.get() {
        p.blink_until
            .set(Some(now + std::time::Duration::from_millis(130)));
        let n = p.blinks.get().wrapping_add(1);
        p.blinks.set(n);
        p.blink_at
            .set(now + std::time::Duration::from_millis(2200 + (n as u64 * 1370) % 2600));
    }
    let blink = !stats.asleep && p.blink_until.get().is_some_and(|until| now < until);
    let (trick, hop) = if stats.asleep {
        (0, 0)
    } else {
        crate::modules::pet::reaction_now()
    };
    p.ui.set_blink(blink);
    p.ui.set_trick(trick);
    p.ui.set_hop(hop as f32);
    if p.surface.visible() {
        p.surface.pump();
        arm_pet_tick(&p);
    }
}

/// Set the pet panel's next tick: often while the pet hops, otherwise for the
/// end of a blink, the start of the next blink or the next point of a nap.
fn arm_pet_tick(p: &PetPanel) {
    let now = std::time::Instant::now();
    let mut delay = std::time::Duration::from_millis(1000);
    if crate::modules::pet::reaction_now().0 > 0 {
        delay = std::time::Duration::from_millis(60);
    } else if let Some(until) = p.blink_until.get() {
        let left = until.saturating_duration_since(now);
        if !left.is_zero() {
            delay = delay.min(left);
        }
    } else if let Some(left) = p.blink_at.get().checked_duration_since(now) {
        delay = delay.min(left);
    }
    unsafe {
        let _ = KillTimer(p.surface.hwnd, TIMER_PET_TICK);
        SetTimer(
            p.surface.hwnd,
            TIMER_PET_TICK,
            delay.as_millis().max(10) as u32,
            None,
        );
    }
}

/// True while the pet panel is on screen.
pub fn pet_panel_open() -> bool {
    match current_pet_panel() {
        Some(p) => p.surface.visible(),
        None => false,
    }
}

/// Show the pet panel beside the pet module, which starts at `offset` device
/// pixels along the bar and is `length` pixels long.
pub fn open_pet_panel(offset: i32, length: i32) {
    let Some(p) = current_pet_panel() else {
        return;
    };
    if p.surface.visible() {
        unsafe {
            let _ = SetForegroundWindow(p.surface.hwnd);
        }
        return;
    }
    if crate::modules::pet::stats().is_none() {
        return;
    }
    close_panels(&[Panel::Pet]);
    let dpi = p.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let w = (PET_W as f32 * scale).round() as i32;
    let h = (PET_H as f32 * scale).round() as i32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            CALENDAR_STYLE,
            BOOL(0),
            CALENDAR_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let anchor = offset + length / 2 - outer_w / 2;
    let (x, y) = place(anchor, outer_w, outer_h);
    p.surface.resize(w, h, dpi);
    refresh_pet_panel();
    p.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            p.surface.hwnd,
            HWND_TOP,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
    }
    activate(p.surface.hwnd);
    p.surface.pump();
    p.surface.paint_now();
    arm_pet_tick(&p);
}

/// Close the pet panel.
pub fn hide_pet_panel() {
    if let Some(p) = current_pet_panel() {
        unsafe {
            let _ = KillTimer(p.surface.hwnd, TIMER_PET_TICK);
        }
        p.surface.hide();
    }
    crate::host::request_pump();
}

unsafe extern "system" fn pet_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(p) = current_pet_panel() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &p.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_CLOSE => {
            hide_pet_panel();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_PET_TICK {
                refresh_pet_panel();
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_SETFOCUS => {
            surface.active(true);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            surface.active(false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ----------------------------------------------------------- stopwatch ---

fn fmt_sw(ms: u64) -> String {
    let tenths = (ms / 100) % 10;
    let total = ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}.{tenths}")
    } else {
        format!("{m:02}:{s:02}.{tenths}")
    }
}

fn fmt_timer(ms: u64) -> String {
    let total = ms.div_ceil(1000);
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn fmt_bar(ms: u64) -> String {
    let total = ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn sw_ms(s: &StopwatchPanel) -> u64 {
    s.sw_base.get()
        + s.sw_started
            .get()
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0)
}

fn timer_left_now(s: &StopwatchPanel) -> u64 {
    match s.timer_end.get() {
        Some(end) => end
            .checked_duration_since(std::time::Instant::now())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        None => s.timer_left.get(),
    }
}

fn sync_stopwatch_tick(s: &StopwatchPanel) {
    let active = s.sw_running.get() || s.timer_running.get();
    unsafe {
        if active {
            SetTimer(s.surface.hwnd, TIMER_STOPWATCH_TICK, 50, None);
        } else {
            let _ = KillTimer(s.surface.hwnd, TIMER_STOPWATCH_TICK);
        }
    }
}

/// The lap rows the stopwatch window shows: the newest four, each with its
/// time on the clock and the time since the lap before.
fn lap_rows(s: &StopwatchPanel) -> Vec<String> {
    let laps = s.sw_laps.borrow();
    let mut rows = Vec::new();
    for (i, &total) in laps.iter().enumerate().rev().take(4) {
        let before = if i == 0 { 0 } else { laps[i - 1] };
        rows.push(format!(
            "Lap {}   {}   +{}",
            i + 1,
            fmt_sw(total),
            fmt_sw(total - before)
        ));
    }
    rows
}

fn refresh_stopwatch(s: &StopwatchPanel) {
    s.ui.set_sw_time(fmt_sw(sw_ms(s)).into());
    s.ui.set_sw_running(s.sw_running.get());
    let rows = lap_rows(s);
    if *s.laps_shown.borrow() != rows {
        *s.laps_shown.borrow_mut() = rows.clone();
        let model: Vec<slint::SharedString> = rows.iter().map(|row| row.as_str().into()).collect();
        s.ui.set_laps(ModelRc::new(slint::VecModel::from(model)));
    }
    s.ui.set_timer_time(fmt_timer(timer_left_now(s)).into());
    s.ui.set_timer_running(s.timer_running.get());
    if s.surface.visible() {
        s.surface.pump();
        s.surface.paint_now();
    }
}

fn tick_stopwatch() {
    let Some(s) = current_stopwatch() else {
        return;
    };
    if s.timer_running.get() && timer_left_now(&s) == 0 {
        s.timer_running.set(false);
        s.timer_end.set(None);
        s.timer_left.set(0);
        sync_stopwatch_tick(&s);
        timer_finished();
    }
    refresh_stopwatch(&s);
    crate::host::request_pump();
}

/// Tell the user that the countdown timer is done, in the way the alert
/// settings say.
fn timer_finished() {
    alert_ring("Desktailor timer", "The timer has finished.", None);
}

/// Tell the user that a timer or alarm is done. The alert settings choose a
/// message box or a toast that takes no focus; the sound plays when it is on.
/// `snooze_label` is the alarm's label when the notice is for an alarm, so
/// the toast can offer a Snooze button.
pub fn alert_ring(title: &str, text: &str, snooze_label: Option<String>) {
    let cfg = crate::config::file_config().alerts;
    if cfg.sound {
        play_alert_sound();
    }
    if cfg.toast && current_toast().is_some() {
        show_toast(title, text, snooze_label);
    } else {
        notice(title, text);
    }
}

/// Play the Windows exclamation sound, without waiting for it to end.
fn play_alert_sound() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    unsafe {
        let _ = PlaySoundW(
            w!("SystemExclamation"),
            None,
            SND_ALIAS | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

/// Show a toast in the corner of the screen for a finished timer or alarm.
/// The window takes no focus; it closes after a few seconds or on OK.
fn show_toast(title: &str, text: &str, snooze_label: Option<String>) {
    let Some(t) = current_toast() else {
        notice(title, text);
        return;
    };
    let minutes = crate::config::file_config().alerts.snooze.clamp(1, 60);
    t.ui.set_heading(title.into());
    t.ui.set_message(text.into());
    t.ui.set_can_snooze(snooze_label.is_some());
    t.ui.set_snooze_text(format!("Snooze {minutes} min").into());
    *t.snooze_label.borrow_mut() = snooze_label;
    let dpi = t.surface.dpi().max(96);
    let scale = dpi as f32 / 96.0;
    let w = (TOAST_W as f32 * scale).round() as i32;
    let h = (TOAST_H as f32 * scale).round() as i32;
    let mon = crate::monitor_rect();
    let margin = (24.0 * scale).round() as i32;
    let bottom = (72.0 * scale).round() as i32;
    let x = (mon.right - w - margin).max(mon.left);
    let y = (mon.bottom - h - bottom).max(mon.top);
    t.surface.resize(w, h, dpi);
    t.surface.pump();
    t.surface.show_at(x, y, w, h);
    t.surface.pump();
    t.surface.paint_now();
    unsafe {
        SetTimer(t.surface.hwnd, TIMER_TOAST_HIDE, TOAST_SHOW_MS, None);
    }
    crate::host::request_pump();
}

/// Show a desktop toast for a pet level-up, when the toast window exists.
pub fn show_pet_toast(title: &str, text: &str) {
    if current_toast().is_some() {
        show_toast(title, text, None);
    }
}

/// Close the toast.
pub fn hide_toast() {
    if let Some(t) = current_toast() {
        unsafe {
            let _ = KillTimer(t.surface.hwnd, TIMER_TOAST_HIDE);
        }
        t.surface.hide();
    }
    crate::host::request_pump();
}

/// The Snooze button: add a one-time alarm for the snooze time and close the
/// toast.
fn toast_snooze() {
    let label = current_toast().and_then(|t| t.snooze_label.borrow().clone());
    if let Some(label) = label {
        let minutes = crate::config::file_config().alerts.snooze.clamp(1, 60);
        crate::calendar::snooze_alarm(&label, minutes);
        refresh_calendar_alarms();
    }
    hide_toast();
}

unsafe extern "system" fn toast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(t) = current_toast() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &t.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_TOAST_HIDE {
                hide_toast();
            } else {
                surface.pump();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Show a message box on its own thread, then force that box to the front and
/// keep it above other windows, even if the user clicks another window as it
/// appears. Used by the timer and the alarm.
pub fn notice(title: &str, text: &str) {
    let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let title_find = title_w.clone();
    std::thread::spawn(move || unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
        };
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND,
        );
    });
    // A click on another window while the box is being made can put it behind.
    // Find the dialog once it exists and put it back on top.
    std::thread::spawn(move || unsafe {
        use windows::core::PCWSTR;
        let title_ptr = PCWSTR(title_find.as_ptr());
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let Ok(hwnd) = FindWindowW(w!("#32770"), title_ptr) else {
                continue;
            };
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            activate(hwnd);
            break;
        }
    });
}

fn toggle_stopwatch() {
    let Some(s) = current_stopwatch() else {
        return;
    };
    if s.sw_running.get() {
        let base = sw_ms(&s);
        s.sw_base.set(base);
        s.sw_started.set(None);
        s.sw_running.set(false);
    } else {
        s.sw_started.set(Some(std::time::Instant::now()));
        s.sw_running.set(true);
    }
    sync_stopwatch_tick(&s);
    refresh_stopwatch(&s);
    crate::host::request_pump();
}

/// Add a lap: the stopwatch time now, and the time since the lap before.
fn lap_stopwatch() {
    let Some(s) = current_stopwatch() else {
        return;
    };
    if !s.sw_running.get() {
        return;
    }
    let ms = sw_ms(&s);
    if ms == 0 {
        return;
    }
    let mut laps = s.sw_laps.borrow_mut();
    if laps.last().copied() == Some(ms) {
        return;
    }
    laps.push(ms);
    drop(laps);
    refresh_stopwatch(&s);
    crate::host::request_pump();
}

fn reset_stopwatch() {
    let Some(s) = current_stopwatch() else {
        return;
    };
    s.sw_base.set(0);
    s.sw_started.set(None);
    s.sw_running.set(false);
    s.sw_laps.borrow_mut().clear();
    sync_stopwatch_tick(&s);
    refresh_stopwatch(&s);
    crate::host::request_pump();
}

fn start_timer(text: slint::SharedString) {
    let Some(s) = current_stopwatch() else {
        return;
    };
    let minutes: u64 = text.trim().parse().unwrap_or(0);
    if minutes == 0 || minutes > 999 {
        return;
    }
    let ms = minutes * 60_000;
    s.timer_left.set(ms);
    s.timer_end.set(Some(
        std::time::Instant::now() + std::time::Duration::from_millis(ms),
    ));
    s.timer_running.set(true);
    sync_stopwatch_tick(&s);
    refresh_stopwatch(&s);
    crate::host::request_pump();
}

fn stop_timer() {
    let Some(s) = current_stopwatch() else {
        return;
    };
    if s.timer_running.get() {
        let left = timer_left_now(&s);
        s.timer_left.set(left);
        s.timer_end.set(None);
        s.timer_running.set(false);
    }
    sync_stopwatch_tick(&s);
    refresh_stopwatch(&s);
    crate::host::request_pump();
}

fn reset_timer() {
    let Some(s) = current_stopwatch() else {
        return;
    };
    s.timer_left.set(0);
    s.timer_end.set(None);
    s.timer_running.set(false);
    sync_stopwatch_tick(&s);
    refresh_stopwatch(&s);
    crate::host::request_pump();
}

/// What the bar module shows: the stopwatch if it is not zero, else the timer.
pub fn stopwatch_bar() -> (String, bool) {
    let Some(s) = current_stopwatch() else {
        return ("0:00".to_string(), false);
    };
    let sw = sw_ms(&s);
    if sw > 0 || s.sw_running.get() {
        return (fmt_bar(sw), s.sw_running.get());
    }
    let left = timer_left_now(&s);
    if left > 0 || s.timer_running.get() {
        return (fmt_bar(left), s.timer_running.get());
    }
    ("0:00".to_string(), false)
}

/// The running stopwatch or countdown timer: its time text and the word that
/// says which one. None when neither runs.
pub fn stopwatch_running() -> Option<(String, &'static str)> {
    let s = current_stopwatch()?;
    if s.sw_running.get() {
        Some((fmt_bar(sw_ms(&s)), "Stopwatch"))
    } else if s.timer_running.get() {
        Some((fmt_bar(timer_left_now(&s)), "Timer"))
    } else {
        None
    }
}

/// True while the stopwatch window is on screen.
pub fn stopwatch_open() -> bool {
    match current_stopwatch() {
        Some(s) => s.surface.visible(),
        None => false,
    }
}

pub fn open_stopwatch(offset: i32, length: i32) {
    let Some(s) = current_stopwatch() else {
        return;
    };
    if s.surface.visible() {
        unsafe {
            let _ = SetForegroundWindow(s.surface.hwnd);
        }
        return;
    }
    close_panels(&[Panel::Stopwatch]);
    let dpi = s.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let w = (STOPWATCH_W as f32 * scale).round() as i32;
    let h = (STOPWATCH_H as f32 * scale).round() as i32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            CALENDAR_STYLE,
            BOOL(0),
            CALENDAR_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let anchor = offset + length / 2 - outer_w / 2;
    let (x, y) = place(anchor, outer_w, outer_h);
    s.surface.resize(w, h, dpi);
    refresh_stopwatch(&s);
    s.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            s.surface.hwnd,
            HWND_TOP,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
    }
    activate(s.surface.hwnd);
    s.ui.invoke_select_timer_input();
    s.surface.pump();
    s.surface.paint_now();
}

pub fn hide_stopwatch() {
    if let Some(s) = current_stopwatch() {
        s.surface.hide();
    }
    crate::host::request_pump();
}

unsafe extern "system" fn stopwatch_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(s) = current_stopwatch() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &s.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_CLOSE => {
            hide_stopwatch();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_STOPWATCH_TICK {
                tick_stopwatch();
            } else {
                surface.pump();
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                if !ch.is_control() {
                    surface.key_pressed(ch.to_string());
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_pressed(key);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_released(key);
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            surface.active(true);
            s.ui.invoke_focus_timer_input();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            surface.active(false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// -------------------------------------------------------- notifications ---

fn notif_height(rows: i32, expanded: i32) -> i32 {
    let extra = if expanded >= 0 && expanded < rows {
        NOTIF_EXPANDED - 56
    } else {
        0
    };
    44 + rows.max(1) * NOTIF_ROW + extra
}

/// Put the current notifications into the panel. Gives the number of rows.
fn fill_notifications(n: &NotificationsPanel) -> i32 {
    let list = crate::notices::list();
    let shown: Vec<_> = list.into_iter().take(NOTIF_MAX_ROWS).collect();
    *n.ids.borrow_mut() = shown.iter().map(|item| item.id).collect();
    let items: Vec<NoticeItem> = shown
        .into_iter()
        .map(|item| NoticeItem {
            app: item.app.into(),
            title: item.title.into(),
            body: item.body.into(),
        })
        .collect();
    n.expanded.set(-1);
    n.ui.set_expanded(-1);
    let rows = items.len().max(1) as i32;
    n.ui.set_items(ModelRc::new(slint::VecModel::from(items)));
    n.seen.set(crate::notices::revision());
    rows
}

/// Set the panel to the size of its rows and the open row, beside the bell.
/// `stay` is the old screen area to keep under the pointer for a moment.
fn resize_notifications(n: &NotificationsPanel, rows: i32, stay: Option<RECT>) {
    let dpi = n.dpi.get().max(96);
    let scale = dpi as f32 / 96.0;
    let w = (NOTIF_W as f32 * scale).round() as i32;
    let h = (notif_height(rows, n.expanded.get()) as f32 * scale).round() as i32;
    let (x, y) = crate::with_bar(n.bar.get(), || place(n.anchor.get(), w, h));
    n.surface.resize(w, h, n.surface.dpi());
    n.surface.show_at(x, y, w, h);
    if let Some(old) = stay {
        n.stay.set(old);
    }
    n.outside.set(0);
}

/// True while the notification panel is on screen.
pub fn notifications_open() -> bool {
    match current_notifications() {
        Some(n) => n.surface.visible(),
        None => false,
    }
}

/// Show the notification panel beside the bell, which starts at `anchor`
/// device pixels along the bar.
pub fn show_notifications(anchor: i32, dpi: i32) {
    let Some(n) = current_notifications() else {
        return;
    };
    let bar = crate::active_bar();
    close_panels(&[Panel::Notifications]);
    let dpi = dpi.max(96);
    n.bar.set(bar);
    n.anchor.set(anchor);
    n.dpi.set(dpi);
    n.outside.set(0);
    n.keep
        .set(crate::with_bar(bar, || keep_rect(anchor, 28, dpi)));
    n.stay.set(RECT::default());
    let rows = fill_notifications(&n);
    resize_notifications(&n, rows, None);
    unsafe {
        SetTimer(n.surface.hwnd, TIMER_NOTIF_POLL, MENU_POLL_MS, None);
    }
    n.surface.pump();
}

/// Close the notification panel.
pub fn hide_notifications() {
    if let Some(n) = current_notifications() {
        unsafe {
            let _ = KillTimer(n.surface.hwnd, TIMER_NOTIF_POLL);
        }
        n.surface.hide();
    }
    crate::host::request_pump();
}

/// Has the pointer been away from the panel long enough to close it?
fn notifications_pointer_left(n: &NotificationsPanel) -> bool {
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let keep = n.keep.get();
    let on_bell = cursor.x >= keep.left
        && cursor.x <= keep.right
        && cursor.y >= keep.top
        && cursor.y <= keep.bottom;
    let stay = n.stay.get();
    let in_stay = stay.right > stay.left
        && cursor.x >= stay.left
        && cursor.x <= stay.right
        && cursor.y >= stay.top
        && cursor.y <= stay.bottom;
    let in_panel = n.surface.cursor_near(MENU_MARGIN);
    if on_bell || in_panel || in_stay {
        if in_panel {
            n.stay.set(RECT::default());
        }
        n.outside.set(0);
        return false;
    }
    let checks = n.outside.get().saturating_add(1);
    n.outside.set(checks);
    checks >= MENU_GRACE
}

unsafe extern "system" fn notifications_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(n) = current_notifications() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &n.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_NOTIF_POLL {
                if notifications_pointer_left(&n) {
                    hide_notifications();
                } else if n.seen.get() != crate::notices::revision() {
                    // A notification came or went: show the new list. Keep the
                    // old area under the pointer, because a shorter panel moves
                    // its top edge away from the row that was just clicked.
                    let mut old = RECT::default();
                    let _ = GetWindowRect(n.surface.hwnd, &mut old);
                    let rows = fill_notifications(&n);
                    resize_notifications(&n, rows, Some(old));
                    n.surface.pump();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            hide_notifications();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ------------------------------------------------------------ system panel ---

/// Open a Windows settings page. The shell owns those pages, so the bar only
/// asks for one; it does not draw them itself.
fn open_page(uri: &str) {
    hide_system();
    hide_cc();
    let mut wide: Vec<u16> = uri.encode_utf16().collect();
    wide.push(0);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn power(action: crate::power::Power) {
    hide_system();
    hide_cc();
    if let Err(e) = crate::power::run(action) {
        crate::warn!("power: {e}");
    }
}

/// Show the system panel next to the gear, which starts at `anchor` device
/// pixels along the bar and is `length` pixels long.
pub fn show_system(anchor: i32, length: i32, dpi: i32) {
    let Some(s) = current_system() else {
        return;
    };
    close_panels(&[Panel::System]);
    let scale = dpi.max(96) as f32 / 96.0;
    let w = (SYSTEM_W as f32 * scale).round() as i32;
    let h = ((SYSTEM_PAD * 2 + SYSTEM_ROWS * SYSTEM_ROW) as f32 * scale).round() as i32;
    s.surface.resize(w, h, s.surface.dpi());
    s.bar.set(crate::active_bar());
    s.outside.set(0);
    s.keep.set(keep_rect(anchor, length, dpi));
    let (x, y) = place(anchor, w, h);
    s.surface.show_at(x, y, w, h);
    unsafe {
        SetTimer(s.surface.hwnd, TIMER_SYSTEM_POLL, MENU_POLL_MS, None);
    }
}

/// The bar whose gear opened the system panel.
fn system_bar() -> usize {
    current_system().map(|s| s.bar.get()).unwrap_or(0)
}

pub fn hide_system() {
    if let Some(s) = current_system() {
        unsafe {
            let _ = KillTimer(s.surface.hwnd, TIMER_SYSTEM_POLL);
        }
        s.surface.hide();
    }
    crate::host::request_pump();
}

/// True while the system panel is on screen.
pub fn system_open() -> bool {
    match current_system() {
        Some(s) => s.surface.visible(),
        None => false,
    }
}

// ------------------------------------------------------- command center ---

/// The rows of the command center that can show or hide, and the open
/// sections, as the layout math needs them.
struct CcFlags {
    media: bool,
    brightness: bool,
    outputs_open: bool,
    output_rows: i32,
    wallpaper: bool,
    power_open: bool,
    empty_open: bool,
    layouts_open: bool,
}

/// Where each part of the command center sits, in logical pixels. Rows stack
/// from the top with an 8 pixel gap; a hidden row takes no space.
struct CcLayout {
    height: i32,
    media_y: i32,
    wifi_y: i32,
    theme_y: i32,
    volume_y: i32,
    brightness_y: i32,
    outputs_y: i32,
    output_head_y: i32,
    output_list_y: i32,
    output_list_h: i32,
    wallpaper_y: i32,
    settings_y: i32,
    power_y: i32,
    power_row_y: i32,
    empty_row_y: i32,
    layout_head_y: i32,
    layout_list_y: i32,
}

fn cc_layout(f: &CcFlags) -> CcLayout {
    const PAD: i32 = 8;
    const GAP: i32 = 8;
    let mut y = PAD;
    let media_y = y;
    if f.media {
        y += 72 + GAP;
    }
    let wifi_y = y;
    y += 52 + GAP;
    let theme_y = y;
    y += 42 + GAP;
    let volume_y = y;
    y += 28 + GAP;
    let brightness_y = y;
    if f.brightness {
        y += 28 + GAP;
    }
    // The output picker button sits in the volume row. The list opens here.
    let outputs_y = y;
    let mut output_head_y = -100;
    let mut output_list_y = -100;
    let mut output_list_h = 0;
    if f.outputs_open {
        output_head_y = y;
        y += 18;
        output_list_y = y;
        output_list_h = f.output_rows.clamp(1, 6) * 26;
        y += output_list_h + GAP;
    }
    let wallpaper_y = y;
    if f.wallpaper {
        y += 26 + GAP;
    }
    let settings_y = y;
    y += 28 + GAP;
    let power_y = y;
    y += 30;
    let mut power_row_y = -100;
    if f.power_open {
        y += 6;
        power_row_y = y;
        y += 26;
    }
    let mut empty_row_y = -100;
    if f.empty_open {
        y += 6;
        empty_row_y = y;
        y += 26;
    }
    let mut layout_head_y = -100;
    let mut layout_list_y = -100;
    if f.layouts_open {
        y += GAP;
        layout_head_y = y;
        y += 18;
        layout_list_y = y;
        y += 210;
    }
    CcLayout {
        height: y + PAD,
        media_y,
        wifi_y,
        theme_y,
        volume_y,
        brightness_y,
        outputs_y,
        output_head_y,
        output_list_y,
        output_list_h,
        wallpaper_y,
        settings_y,
        power_y,
        power_row_y,
        empty_row_y,
        layout_head_y,
        layout_list_y,
    }
}

/// Put the row positions into the panel and return the window height in
/// logical pixels.
fn cc_apply_layout(cc: &CommandCenterPanel) -> i32 {
    let layout = cc_layout(&CcFlags {
        media: cc.ui.get_has_media(),
        brightness: cc.ui.get_has_brightness(),
        outputs_open: cc.outputs_open.get(),
        output_rows: cc.outputs.borrow().len() as i32,
        wallpaper: cc.ui.get_has_wallpaper(),
        power_open: cc.power_open.get(),
        empty_open: cc.empty_open.get(),
        layouts_open: cc.layouts_open.get(),
    });
    let ui = &cc.ui;
    ui.set_y_media(layout.media_y as f32);
    ui.set_y_wifi(layout.wifi_y as f32);
    ui.set_y_theme(layout.theme_y as f32);
    ui.set_y_volume(layout.volume_y as f32);
    ui.set_y_brightness(layout.brightness_y as f32);
    ui.set_y_outputs(layout.outputs_y as f32);
    ui.set_y_output_head(layout.output_head_y as f32);
    ui.set_y_output_list(layout.output_list_y as f32);
    ui.set_output_list_h(layout.output_list_h as f32);
    ui.set_y_wallpaper(layout.wallpaper_y as f32);
    ui.set_y_settings(layout.settings_y as f32);
    ui.set_y_power(layout.power_y as f32);
    ui.set_y_power_row(layout.power_row_y as f32);
    ui.set_y_empty_row(layout.empty_row_y as f32);
    ui.set_y_layout_head(layout.layout_head_y as f32);
    ui.set_y_layout_list(layout.layout_list_y as f32);
    layout.height
}

/// Show the command center next to the gear, which starts at `anchor` device
/// pixels along the bar and is `length` pixels long.
pub fn show_command_center(anchor: i32, length: i32, dpi: i32) {
    let Some(cc) = current_cc() else {
        return;
    };
    close_panels(&[Panel::CommandCenter]);
    crate::radio::start();
    crate::brightness::start();
    crate::session::start();
    let dpi = dpi.max(96);
    let scale = dpi as f32 / 96.0;
    let w = (CC_W as f32 * scale).round() as i32;
    let bar = crate::active_bar();
    cc.bar.set(bar);
    cc.anchor.set(anchor);
    cc.dpi.set(dpi);
    cc.stay.set(RECT::default());
    cc.power_open.set(false);
    cc.ui.set_power_open(false);
    cc.empty_open.set(false);
    cc.ui.set_empty_open(false);
    cc.layouts_open.set(false);
    cc.ui.set_layouts_open(false);
    cc.ui.set_layouts_view_y(0.0);
    cc.outputs_open.set(false);
    cc.ui.set_outputs_open(false);
    cc.ui.set_outputs_view_y(0.0);
    cc.outside.set(0);
    cc.ticks.set(0);
    cc.keep
        .set(crate::with_bar(bar, || keep_rect(anchor, length, dpi)));
    cc.ui
        .set_layout_label(crate::config::current_layout_label().into());
    sync_cc_volume(&cc);
    sync_cc_theme(&cc);
    sync_cc_keep_awake(&cc);
    sync_cc_radio(&cc, true);
    sync_cc_media(&cc, true);
    sync_cc_brightness(&cc, true);
    sync_cc_wallpaper(&cc);
    refresh_cc_outputs(&cc);
    let h = (cc_apply_layout(&cc) as f32 * scale).round() as i32;
    cc.surface.resize(w, h, cc.surface.dpi());
    let (x, y) = crate::with_bar(bar, || place(anchor, w, h));
    cc.surface.show_at(x, y, w, h);
    cc.surface.pump();
    unsafe {
        SetTimer(cc.surface.hwnd, TIMER_CC_POLL, MENU_POLL_MS, None);
    }
    crate::radio::refresh();
    crate::brightness::refresh();
}

/// The bar whose gear opened the command center.
fn cc_bar() -> usize {
    current_cc().map(|c| c.bar.get()).unwrap_or(0)
}

/// Close the command center panel.
pub fn hide_cc() {
    if let Some(cc) = current_cc() {
        unsafe {
            let _ = KillTimer(cc.surface.hwnd, TIMER_CC_POLL);
        }
        cc.surface.hide();
    }
    crate::tooltip::hide();
    crate::host::request_pump();
}

/// True while the command center panel is on screen.
pub fn command_center_open() -> bool {
    match current_cc() {
        Some(c) => c.surface.visible(),
        None => false,
    }
}

/// Put the volume and mute state into the panel. Returns true when something
/// changed.
fn sync_cc_volume(cc: &CommandCenterPanel) -> bool {
    let volume = crate::volume::percent().unwrap_or(0).clamp(0, 100);
    let muted = crate::volume::muted().unwrap_or(false);
    let mut changed = false;
    if cc.ui.get_volume() != volume {
        cc.ui.set_volume(volume);
        changed = true;
    }
    if cc.ui.get_muted() != muted {
        cc.ui.set_muted(muted);
        changed = true;
    }
    changed
}

/// Read the volume into the panel at once, after a click on the slider or the
/// mute button.
fn cc_sync_volume_now() {
    if let Some(cc) = current_cc() {
        if sync_cc_volume(&cc) {
            cc.surface.pump();
        }
    }
}

/// Put the Wi-Fi and Bluetooth state into the panel. `force` reads the state
/// even when its version did not change, for a panel that just opened.
fn sync_cc_radio(cc: &CommandCenterPanel, force: bool) -> bool {
    let version = crate::radio::version();
    if !force && cc.radio_seen.get() == version {
        return false;
    }
    cc.radio_seen.set(version);
    let state = crate::radio::state();
    let (wifi, wifi_status) = match state.wifi {
        Some(true) => (
            1,
            crate::monitor::wifi_name().unwrap_or_else(|| "On".to_string()),
        ),
        Some(false) => (0, "Off".to_string()),
        None => (2, "Unavailable".to_string()),
    };
    let (bluetooth, bluetooth_status) = match state.bluetooth {
        Some(true) => (1, "On".to_string()),
        Some(false) => (0, "Off".to_string()),
        None => (2, "Unavailable".to_string()),
    };
    let mut changed = false;
    if cc.ui.get_wifi() != wifi {
        cc.ui.set_wifi(wifi);
        changed = true;
    }
    if cc.ui.get_wifi_status() != wifi_status {
        cc.ui.set_wifi_status(wifi_status.into());
        changed = true;
    }
    if cc.ui.get_bluetooth() != bluetooth {
        cc.ui.set_bluetooth(bluetooth);
        changed = true;
    }
    if cc.ui.get_bluetooth_status() != bluetooth_status {
        cc.ui.set_bluetooth_status(bluetooth_status.into());
        changed = true;
    }
    changed
}

/// A click on a radio tile: switch the radio, or open its Windows settings
/// page when there is no radio to switch.
fn toggle_radio(kind: crate::radio::Kind) {
    let state = crate::radio::state();
    let now = match kind {
        crate::radio::Kind::Wifi => state.wifi,
        crate::radio::Kind::Bluetooth => state.bluetooth,
    };
    match now {
        Some(_) => crate::radio::toggle(kind),
        None => {
            let page = match kind {
                crate::radio::Kind::Wifi => "ms-settings:network-wifi",
                crate::radio::Kind::Bluetooth => "ms-settings:bluetooth",
            };
            open_page(page);
        }
    }
}

/// Fit the command center window to its open sections and keep it next to the
/// gear.
fn cc_resize(cc: &CommandCenterPanel) {
    let height = cc_apply_layout(cc);
    let dpi = cc.dpi.get().max(96);
    let scale = dpi as f32 / 96.0;
    let w = (CC_W as f32 * scale).round() as i32;
    let h = (height as f32 * scale).round() as i32;
    let mut old = RECT::default();
    unsafe {
        let _ = GetWindowRect(cc.surface.hwnd, &mut old);
    }
    cc.surface.resize(w, h, cc.surface.dpi());
    let bar = cc.bar.get();
    let anchor = cc.anchor.get();
    let (x, y) = crate::with_bar(bar, || place(anchor, w, h));
    cc.surface.show_at(x, y, w, h);
    // A section opening or closing moves the panel's edges. Keep it open
    // while the pointer rests in the old area.
    if old.right > old.left && old.bottom > old.top {
        cc.stay.set(old);
    }
    cc.outside.set(0);
}

/// Put Windows in its other light or dark mode, then show the new mode on the
/// Dark mode tile.
fn toggle_cc_theme() {
    // 0 puts Windows in dark mode, 1 in light mode.
    let target = if crate::theme::system_light() { 0 } else { 1 };
    switch_windows_mode(target);
    if let Some(cc) = current_cc() {
        if sync_cc_theme(&cc) {
            cc.surface.pump();
        }
    }
}

/// Put the Windows light or dark mode on the Dark mode tile. Returns true when
/// something changed.
fn sync_cc_theme(cc: &CommandCenterPanel) -> bool {
    let dark = !crate::theme::system_light();
    if cc.ui.get_dark() == dark {
        return false;
    }
    cc.ui.set_dark(dark);
    true
}

/// Open or close the layout list in the command center.
fn toggle_cc_layouts() {
    let Some(cc) = current_cc() else {
        return;
    };
    if !cc.surface.visible() {
        return;
    }
    let open = !cc.layouts_open.get();
    cc.layouts_open.set(open);
    cc.power_open.set(false);
    cc.ui.set_power_open(false);
    cc.empty_open.set(false);
    cc.ui.set_empty_open(false);
    cc.outputs_open.set(false);
    cc.ui.set_outputs_open(false);
    cc.ui.set_outputs_view_y(0.0);
    cc.ui.set_layouts_open(open);
    if open {
        fill_cc_layouts(&cc);
        cc.ui.set_layouts_view_y(0.0);
    }
    cc_resize(&cc);
    cc.surface.pump();
}

/// Put the saved and built-in layouts into the open layout list.
fn fill_cc_layouts(cc: &CommandCenterPanel) {
    const ROW: i32 = 26;
    let saved_now = crate::config::current_layout();
    let label = crate::config::current_layout_label();
    let base = label.strip_suffix(" [Unsaved]").unwrap_or(&label).to_string();
    let mut rows: Vec<LayoutChoice> = Vec::new();
    let mut y = 0i32;
    let saved = crate::config::layout_names();
    if !saved.is_empty() {
        rows.push(LayoutChoice {
            label: "Saved layouts".into(),
            kind: 2,
            index: -1,
            current: false,
            y: y as f32,
        });
        y += ROW;
        for (i, name) in saved.iter().enumerate() {
            rows.push(LayoutChoice {
                label: name.clone().into(),
                kind: 0,
                index: i as i32,
                current: saved_now.as_deref() == Some(name.as_str()),
                y: y as f32,
            });
            y += ROW;
        }
        y += 4;
    }
    rows.push(LayoutChoice {
        label: "Built-in layouts".into(),
        kind: 2,
        index: -1,
        current: false,
        y: y as f32,
    });
    y += ROW;
    for (i, (name, _)) in crate::config::BUILTIN_LAYOUTS.iter().enumerate() {
        rows.push(LayoutChoice {
            label: (*name).into(),
            kind: 1,
            index: i as i32,
            current: saved_now.is_none() && base == *name,
            y: y as f32,
        });
        y += ROW;
    }
    cc.ui
        .set_layouts(ModelRc::new(slint::VecModel::from(rows)));
    cc.ui.set_layouts_content_h(y as f32);
}

/// Recycle bin quick action: open the Recycle Bin and close the panel.
fn quick_recycle_bin() {
    hide_cc();
    crate::modules::recycle::open_bin();
}

/// Right click on the Recycle bin quick action: ask in the panel, near the
/// button, instead of Windows' dialog in the middle of the screen.
fn quick_empty_recycle_bin() {
    let Some(cc) = current_cc() else {
        return;
    };
    if !cc.surface.visible() {
        return;
    }
    crate::tooltip::hide();
    cc.empty_open.set(true);
    cc.ui.set_empty_open(true);
    cc.power_open.set(false);
    cc.ui.set_power_open(false);
    cc.layouts_open.set(false);
    cc.ui.set_layouts_open(false);
    cc.outputs_open.set(false);
    cc.ui.set_outputs_open(false);
    cc.ui.set_outputs_view_y(0.0);
    cc_resize(&cc);
    cc.surface.pump();
}

/// A click on the Recycle bin empty question: 0 empties the bin, 1 cancels.
fn empty_action(id: i32) {
    if id == 0 {
        // Close the panel first: emptying a large bin can take a while, and
        // the bar must stay responsive.
        hide_cc();
        crate::modules::recycle::empty_bin_now_async();
        return;
    }
    let Some(cc) = current_cc() else {
        return;
    };
    cc.empty_open.set(false);
    cc.ui.set_empty_open(false);
    cc_resize(&cc);
    cc.surface.pump();
}

/// Screenshot quick action: close the panel, open the Windows snip overlay,
/// and save the snip to Pictures\Screenshots.
fn quick_screenshot() {
    hide_cc();
    crate::screenshot::take();
}

/// Keep awake quick action: turn it on or off, and show it on the button.
fn quick_keep_awake() {
    crate::keepawake::toggle();
    if let Some(cc) = current_cc() {
        if sync_cc_keep_awake(&cc) {
            cc.surface.pump();
        }
    }
}

/// Put the keep awake state on the quick action button. Returns true when
/// something changed.
fn sync_cc_keep_awake(cc: &CommandCenterPanel) -> bool {
    let active = crate::keepawake::status().active;
    if cc.ui.get_keep_awake() == active {
        return false;
    }
    cc.ui.set_keep_awake(active);
    true
}

/// Open or close the power actions in the command center.
fn toggle_cc_power() {
    let Some(cc) = current_cc() else {
        return;
    };
    if !cc.surface.visible() {
        return;
    }
    let open = !cc.power_open.get();
    cc.power_open.set(open);
    cc.ui.set_power_open(open);
    cc.empty_open.set(false);
    cc.ui.set_empty_open(false);
    if open {
        cc.layouts_open.set(false);
        cc.ui.set_layouts_open(false);
        cc.outputs_open.set(false);
        cc.ui.set_outputs_open(false);
        cc.ui.set_outputs_view_y(0.0);
    }
    cc_resize(&cc);
    cc.surface.pump();
}

/// Put the Windows media session's song into the panel. `force` reads the
/// snapshot even when its version did not change, for a panel that just
/// opened. Returns whether anything changed and whether the panel height
/// changed.
fn sync_cc_media(cc: &CommandCenterPanel, force: bool) -> (bool, bool) {
    let view = crate::session::view();
    let now = std::time::Instant::now();
    let mut changed = false;
    let mut relayout = false;
    let cover_changed = {
        let mut cover = cc.media_cover.borrow_mut();
        let bytes = view.artwork.as_ref().map(|b| b.as_slice());
        cover.update(&view.key, bytes, view.has_track)
    };
    let ui = &cc.ui;
    let fresh = force || cc.media_seen.get() != view.version;
    if fresh || cover_changed {
        cc.media_seen.set(view.version);
        if ui.get_has_media() != view.has_track {
            ui.set_has_media(view.has_track);
            changed = true;
            relayout = true;
        }
        let field = |s: &str| -> slint::SharedString {
            let s = s.trim();
            if s.is_empty() {
                "---".into()
            } else {
                s.into()
            }
        };
        let title = field(&view.title);
        if ui.get_media_title().as_str() != title.as_str() {
            ui.set_media_title(title);
            changed = true;
        }
        let artist = field(&view.artist);
        if ui.get_media_artist().as_str() != artist.as_str() {
            ui.set_media_artist(artist);
            changed = true;
        }
        let album = field(&view.album);
        if ui.get_media_album().as_str() != album.as_str() {
            ui.set_media_album(album);
            changed = true;
        }
        if ui.get_media_playing() != view.playing {
            ui.set_media_playing(view.playing);
            changed = true;
        }
        if ui.get_media_can_prev() != view.can_prev {
            ui.set_media_can_prev(view.can_prev);
            changed = true;
        }
        if ui.get_media_can_toggle() != view.can_toggle {
            ui.set_media_can_toggle(view.can_toggle);
            changed = true;
        }
        if ui.get_media_can_next() != view.can_next {
            ui.set_media_can_next(view.can_next);
            changed = true;
        }
        let image = cc.media_cover.borrow().image();
        let has_cover = image.is_some();
        if ui.get_media_has_cover() != has_cover {
            ui.set_media_has_cover(has_cover);
            changed = true;
        }
        if let Some(image) = image {
            ui.set_media_cover(image);
            changed = true;
        }
    }
    // Follow the session's position. A new read, or a jump of more than half
    // a second, moves the slider; between reads it counts up while playing.
    let held = cc
        .media_hold
        .get()
        .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(600));
    if view.has_track && view.duration > 0.0 {
        let moved = (view.position - cc.media_view_pos.get()).abs() > 0.05;
        if (fresh || moved) && !held {
            cc.media_pos.set(view.position);
            cc.media_pos_at.set(now);
            cc.media_view_pos.set(view.position);
        }
        let elapsed = if view.playing {
            now.duration_since(cc.media_pos_at.get()).as_secs_f64()
        } else {
            0.0
        };
        let position = (cc.media_pos.get() + elapsed).clamp(0.0, view.duration) as f32;
        let duration = view.duration as f32;
        if (ui.get_media_position() - position).abs() > 0.05 {
            ui.set_media_position(position);
            changed = true;
        }
        if (ui.get_media_duration() - duration).abs() > 0.05 {
            ui.set_media_duration(duration);
            changed = true;
        }
    } else if ui.get_media_position() != 0.0 || ui.get_media_duration() != 0.0 {
        cc.media_view_pos.set(0.0);
        ui.set_media_position(0.0);
        ui.set_media_duration(0.0);
        changed = true;
    }
    (changed, relayout)
}

/// The song position slider: move the session to the chosen part of the
/// song, once the pointer lets go.
fn cc_media_seek(fraction: f32) {
    let Some(cc) = current_cc() else {
        return;
    };
    let duration = crate::session::view().duration;
    if duration <= 0.0 {
        return;
    }
    let seconds = fraction.clamp(0.0, 1.0) as f64 * duration;
    crate::session::seek(seconds);
    cc.media_pos.set(seconds);
    cc.media_pos_at.set(std::time::Instant::now());
    cc.media_view_pos.set(seconds);
    cc.media_hold.set(Some(std::time::Instant::now()));
    cc.ui.set_media_position(seconds as f32);
    cc.surface.pump();
}

/// Put the screen brightness into the panel. Returns whether anything changed
/// and whether the row showed or hid.
fn sync_cc_brightness(cc: &CommandCenterPanel, force: bool) -> (bool, bool) {
    let version = crate::brightness::version();
    if !force && cc.brightness_seen.get() == version {
        return (false, false);
    }
    cc.brightness_seen.set(version);
    let state = crate::brightness::state();
    let mut changed = false;
    let mut relayout = false;
    if cc.ui.get_has_brightness() != state.available {
        cc.ui.set_has_brightness(state.available);
        changed = true;
        relayout = true;
    }
    if state.available && cc.ui.get_brightness() != state.percent {
        cc.ui.set_brightness(state.percent);
        changed = true;
    }
    (changed, relayout)
}

/// Show the wallpaper controls only while the slideshow can move.
fn sync_cc_wallpaper(cc: &CommandCenterPanel) -> (bool, bool) {
    let ready = crate::modules::wallpaper::slideshow_ready();
    if cc.ui.get_has_wallpaper() == ready {
        return (false, false);
    }
    cc.ui.set_has_wallpaper(ready);
    (true, true)
}

/// Read the sound outputs and show the default one on the output button.
/// When the list is open, fill it. Returns whether the panel changed and
/// whether the open list changed its row count.
fn refresh_cc_outputs(cc: &CommandCenterPanel) -> (bool, bool) {
    let outputs = crate::volume::outputs();
    let name = outputs
        .iter()
        .find(|o| o.default)
        .map(|o| o.name.clone())
        .unwrap_or_else(|| "None".to_string());
    let label = format!("Sound output: {name}");
    let mut changed = false;
    if cc.ui.get_output_label().as_str() != label {
        cc.ui.set_output_label(label.into());
        changed = true;
    }
    let list_changed = *cc.outputs.borrow() != outputs;
    let mut rows_changed = false;
    if list_changed {
        let old_rows = cc.outputs.borrow().len();
        rows_changed = cc.outputs_open.get() && old_rows != outputs.len();
        *cc.outputs.borrow_mut() = outputs;
        if cc.outputs_open.get() {
            fill_cc_outputs(cc);
        }
        changed = true;
    }
    (changed, rows_changed)
}

/// Put the sound outputs into the open list.
fn fill_cc_outputs(cc: &CommandCenterPanel) {
    let rows: Vec<OutputChoice> = {
        let outputs = cc.outputs.borrow();
        outputs
            .iter()
            .enumerate()
            .map(|(i, o)| OutputChoice {
                label: o.name.clone().into(),
                index: i as i32,
                current: o.default,
                y: i as f32 * 26.0,
            })
            .collect()
    };
    let content = cc.outputs.borrow().len().max(1) as f32 * 26.0;
    cc.ui.set_outputs(ModelRc::new(slint::VecModel::from(rows)));
    cc.ui.set_outputs_content_h(content);
    cc.ui.set_outputs_view_y(0.0);
}

/// Open or close the sound output list, or open Windows sound settings when
/// there is no output to choose from.
fn toggle_cc_outputs() {
    let Some(cc) = current_cc() else {
        return;
    };
    if !cc.surface.visible() {
        return;
    }
    let open = !cc.outputs_open.get();
    if open {
        refresh_cc_outputs(&cc);
        if cc.outputs.borrow().is_empty() {
            open_page("ms-settings:sound");
            return;
        }
    }
    cc.outputs_open.set(open);
    cc.power_open.set(false);
    cc.ui.set_power_open(false);
    cc.empty_open.set(false);
    cc.ui.set_empty_open(false);
    cc.layouts_open.set(false);
    cc.ui.set_layouts_open(false);
    cc.ui.set_outputs_open(open);
    if open {
        fill_cc_outputs(&cc);
    } else {
        cc.ui.set_outputs_view_y(0.0);
    }
    cc_resize(&cc);
    cc.surface.pump();
}

/// A click on an output in the list: make it the default and close the list.
fn choose_cc_output(index: i32) {
    let Some(cc) = current_cc() else {
        return;
    };
    let id = cc
        .outputs
        .borrow()
        .get(index.max(0) as usize)
        .map(|o| o.id.clone());
    if let Some(id) = id {
        crate::volume::set_output(&id);
    }
    cc.outputs_open.set(false);
    cc.ui.set_outputs_open(false);
    cc.ui.set_outputs_view_y(0.0);
    cc_resize(&cc);
    // Read the volume of the new default output. The list refreshes when it
    // opens again, not while its row's click is still running.
    sync_cc_volume(&cc);
    cc.surface.pump();
}

/// Show the tooltip of a command center control. `lx`, `ly`, `lw`, `lh` are
/// its place in the window, in logical pixels, as the Slint layout puts it.
fn show_cc_tip(id: i32, lx: f32, ly: f32, lw: f32, lh: f32) {
    let Some(cc) = current_cc() else {
        return;
    };
    if !cc.surface.visible() {
        return;
    }
    let text = match id {
        0 => if crate::volume::muted().unwrap_or(false) {
            "Unmute"
        } else {
            "Mute"
        }
        .to_string(),
        1 => "Choose a sound output".to_string(),
        2 => "Brightness".to_string(),
        3 => "Previous track".to_string(),
        4 => if crate::session::view().playing {
            "Pause"
        } else {
            "Play"
        }
        .to_string(),
        5 => "Next track".to_string(),
        6 => "Recycle bin\nRight-click to empty".to_string(),
        7 => "Screenshot".to_string(),
        8 => if crate::keepawake::status().active {
            "Turn off keep awake"
        } else {
            "Keep awake"
        }
        .to_string(),
        9 => "Lock".to_string(),
        10 => "Power".to_string(),
        _ => return,
    };
    let scale = cc.surface.dpi() as f32 / 96.0;
    let mut origin = POINT::default();
    unsafe {
        let _ = ClientToScreen(cc.surface.hwnd, &mut origin);
    }
    let item = crate::tooltip::Item {
        x: origin.x + (lx * scale).round() as i32,
        y: origin.y + (ly * scale).round() as i32,
        width: (lw * scale).round() as i32,
        height: (lh * scale).round() as i32,
    };
    crate::tooltip::show_near(&text, item);
}

/// Has the pointer been away from the command center long enough to close it?
fn cc_pointer_left(cc: &CommandCenterPanel) -> bool {
    // A slider or a button is held: the pointer may move off the panel for a
    // moment without closing it.
    if (unsafe { GetKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0 {
        cc.outside.set(0);
        return false;
    }
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let keep = cc.keep.get();
    let on_gear = cursor.x >= keep.left
        && cursor.x <= keep.right
        && cursor.y >= keep.top
        && cursor.y <= keep.bottom;
    let stay = cc.stay.get();
    let in_stay = stay.right > stay.left
        && cursor.x >= stay.left
        && cursor.x <= stay.right
        && cursor.y >= stay.top
        && cursor.y <= stay.bottom;
    let in_panel = cc.surface.cursor_near(MENU_MARGIN);
    if on_gear || in_panel || in_stay {
        if in_panel {
            cc.stay.set(RECT::default());
        }
        cc.outside.set(0);
        return false;
    }
    let checks = cc.outside.get().saturating_add(1);
    cc.outside.set(checks);
    checks >= MENU_GRACE
}

unsafe extern "system" fn cc_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(cc) = current_cc() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    // The panel acts on the bar that opened it, not on the bar that pumped last.
    crate::set_active_bar(cc.bar.get());
    let surface = &cc.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_CC_POLL {
                if cc_pointer_left(&cc) {
                    hide_cc();
                    return LRESULT(0);
                }
                let mut changed = sync_cc_volume(&cc);
                let ticks = cc.ticks.get().wrapping_add(1);
                cc.ticks.set(ticks);
                if ticks % 5 == 0 {
                    changed |= sync_cc_theme(&cc);
                    changed |= sync_cc_keep_awake(&cc);
                }
                if ticks % 20 == 0 {
                    crate::radio::refresh();
                }
                changed |= sync_cc_radio(&cc, false);
                let (media_changed, media_rows) = sync_cc_media(&cc, false);
                changed |= media_changed;
                let (bright_changed, bright_rows) = sync_cc_brightness(&cc, false);
                changed |= bright_changed;
                let (wall_changed, wall_rows) = sync_cc_wallpaper(&cc);
                changed |= wall_changed;
                let mut rows = media_rows || bright_rows || wall_rows;
                if ticks % 40 == 0 {
                    let (out_changed, out_rows) = refresh_cc_outputs(&cc);
                    changed |= out_changed;
                    rows |= out_rows;
                }
                if rows {
                    cc_resize(&cc);
                }
                if changed {
                    surface.pump();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        // Both buttons reach the panel: the Recycle bin button empties the
        // bin on a right click.
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            crate::tooltip::hide();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, button_for(msg), true);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, button_for(msg), false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as u16 as i16 as i32) / 120;
            if notches != 0 {
                if cc.layouts_open.get() {
                    cc.ui.invoke_scroll_steps(notches);
                    surface.pump();
                    surface.paint_now();
                } else if cc.outputs_open.get() {
                    cc.ui.invoke_scroll_outputs(notches);
                    surface.pump();
                    surface.paint_now();
                }
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Show the weather panel next to the module, which starts at `anchor` device
/// pixels along the bar and is `length` pixels long.
pub fn show_weather(view: crate::weather::View, anchor: i32, length: i32) {
    let Some(w) = current_weather() else {
        return;
    };
    close_panels(&[Panel::Weather]);
    let dpi = (unsafe { GetDpiForWindow(w.surface.hwnd) } as i32).max(96);
    let scale = dpi as f32 / 96.0;
    let rows = view.days.len().clamp(1, 7) as i32;
    let banner = if view.alerts.is_empty() { 0 } else { 30 };
    let rain = if view.rain_note.is_empty() { 0 } else { 18 };
    let width = (WX_W as f32 * scale).round() as i32;
    let height = ((WX_TOP + banner + rain + rows * WX_ROW + WX_PAD) as f32 * scale).round() as i32;
    set_weather(view);
    w.surface.resize(width, height, w.surface.dpi());
    w.outside.set(0);
    w.keep.set(keep_rect(anchor, length, dpi));
    let (x, y) = place(anchor, width, height);
    w.surface.show_at(x, y, width, height);
    unsafe {
        SetTimer(w.surface.hwnd, TIMER_WEATHER_POLL, MENU_POLL_MS, None);
    }
    w.surface.pump();
}

/// Put a new report in the panel. The module calls this when the weather is
/// read again while the panel is open.
pub fn set_weather(view: crate::weather::View) {
    let Some(w) = current_weather() else {
        return;
    };
    w.ui.set_city(view.city.into());
    w.ui.set_code(view.code);
    w.ui.set_temp(view.temp.into());
    w.ui.set_summary(view.summary.into());
    w.ui.set_credit(view.credit.into());
    let banner = match view.alerts.len() {
        0 => String::new(),
        1 => view.alerts[0].event.clone(),
        n => format!("{n} weather alerts"),
    };
    w.ui.set_alert_text(banner.into());
    w.ui.set_rain_note(view.rain_note.clone().into());
    *w.alerts.borrow_mut() = view.alerts.clone();
    let stats: Vec<WeatherStat> = view
        .stats
        .iter()
        .map(|s| WeatherStat {
            label: s.label.clone().into(),
            value: s.value.clone().into(),
        })
        .collect();
    w.ui.set_stats(ModelRc::new(slint::VecModel::from(stats)));
    let hours: Vec<WeatherHourItem> = view
        .hours
        .iter()
        .map(|h| WeatherHourItem {
            label: h.label.clone().into(),
            code: h.code,
            temp: h.temp.clone().into(),
            rain: h.rain.clone().into(),
        })
        .collect();
    w.ui.set_hours(ModelRc::new(slint::VecModel::from(hours)));
    let days: Vec<WeatherDayItem> = view
        .days
        .iter()
        .map(|d| WeatherDayItem {
            day: d.day.clone().into(),
            code: d.code,
            hi: d.hi.clone().into(),
            lo: d.lo.clone().into(),
        })
        .collect();
    w.ui.set_days(ModelRc::new(slint::VecModel::from(days)));
}

/// Close the weather panel.
pub fn hide_weather() {
    if let Some(w) = current_weather() {
        unsafe {
            let _ = KillTimer(w.surface.hwnd, TIMER_WEATHER_POLL);
        }
        w.surface.hide();
    }
    crate::host::request_pump();
}

/// Show the active weather alerts in their dialog.
pub fn show_weather_alert(alerts: &[crate::weather::AlertView]) {
    if alerts.is_empty() {
        return;
    }
    let Some(a) = current_alert() else {
        return;
    };
    let heading = if alerts.len() == 1 {
        alerts[0].event.clone()
    } else {
        format!("{} weather alerts", alerts.len())
    };
    let detail = if alerts.len() == 1 {
        alerts[0].detail.clone()
    } else {
        alerts
            .iter()
            .map(|alert| {
                if alert.detail.is_empty() {
                    alert.event.clone()
                } else {
                    format!("{}\n\n{}", alert.event, alert.detail)
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n----------\n\n")
    };
    let detail = if detail.trim().is_empty() {
        heading.clone()
    } else {
        detail
    };
    a.ui.set_heading(heading.into());
    a.ui.set_detail(detail.into());
    a.ui.set_content_y(0.0);
    if a.surface.visible() {
        a.surface.pump();
        a.surface.paint_now();
    } else {
        show_alert_dialog(&a);
    }
}

/// Close the weather alert dialog.
pub fn hide_weather_alert() {
    if let Some(a) = current_alert() {
        a.surface.hide();
    }
    crate::host::request_pump();
}

/// Place the weather alert dialog on the screen and show it.
fn show_alert_dialog(a: &AlertPanel) {
    let dpi = a.surface.dpi();
    let scale = dpi as f32 / 96.0;
    let w = (ALERT_W as f32 * scale).round() as i32;
    let h = (ALERT_H as f32 * scale).round() as i32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(
            &mut rc,
            PLAYLIST_STYLE,
            BOOL(0),
            PLAYLIST_EX_STYLE,
            dpi as u32,
        );
    }
    let outer_w = rc.right - rc.left;
    let outer_h = rc.bottom - rc.top;
    let mon = crate::monitor_rect();
    let x = mon.left + ((mon.right - mon.left) - outer_w) / 2;
    let y = mon.top + ((mon.bottom - mon.top) - outer_h) / 3;
    a.surface.resize(w, h, dpi);
    a.surface.pump();
    unsafe {
        let _ = SetWindowPos(
            a.surface.hwnd,
            HWND_TOPMOST,
            x,
            y,
            outer_w,
            outer_h,
            SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(a.surface.hwnd);
    }
    a.surface.pump();
    a.surface.paint_now();
}

unsafe extern "system" fn alert_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(a) = current_alert() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &a.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_CLOSE => {
            hide_weather_alert();
            LRESULT(0)
        }
        WM_TIMER => {
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            surface.track_leave();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            if a.dragging.get() {
                // A stream of mouse moves keeps WM_PAINT waiting, so draw the
                // frame at once: the scroll bar follows the pointer smoothly.
                surface.paint_now();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            surface.pointer_exited();
            LRESULT(0)
        }
        WM_SETFOCUS => {
            surface.active(true);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            surface.active(false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            a.dragging.set(true);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            a.dragging.set(false);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            a.dragging.set(false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as u16 as i16 as i32) / 120;
            if notches != 0 {
                a.ui.invoke_scroll_steps(notches);
                surface.pump();
                surface.paint_now();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// True while the weather panel is on screen.
pub fn weather_open() -> bool {
    match current_weather() {
        Some(w) => w.surface.visible(),
        None => false,
    }
}

/// Has the pointer been away from the panel long enough to close it?
fn weather_pointer_left(w: &WeatherPanel) -> bool {
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let keep = w.keep.get();
    let on_module = cursor.x >= keep.left
        && cursor.x <= keep.right
        && cursor.y >= keep.top
        && cursor.y <= keep.bottom;
    if on_module || w.surface.cursor_near(MENU_MARGIN) {
        w.outside.set(0);
        return false;
    }
    let checks = w.outside.get().saturating_add(1);
    w.outside.set(checks);
    checks >= MENU_GRACE
}

unsafe extern "system" fn weather_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(w) = current_weather() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &w.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_WEATHER_POLL {
                if weather_pointer_left(&w) {
                    hide_weather();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            hide_weather();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// -------------------------------------------------------- monitor panel ---

fn percent_fraction(value: &str) -> f32 {
    value
        .strip_suffix('%')
        .and_then(|text| text.trim().parse::<f32>().ok())
        .map(|v| (v / 100.0).clamp(0.0, 1.0))
        .unwrap_or(-1.0)
}

/// The heading a monitor reading belongs under.
fn monitor_group(label: &str) -> &'static str {
    match label {
        "CPU use" | "Temperature" => "CPU",
        "Memory use" | "Memory" | "Available" | "Page file" => "Memory",
        "Disk use" | "Disk free" | "Disk" => "Disk",
        "Connection" | "Signal" | "Download" | "Upload" | "Downloaded" | "Uploaded" => "Network",
        "GPU use" | "GPU memory" => "GPU",
        "Battery" | "Power" => "Battery",
        _ => "",
    }
}

/// Everything the monitor detail panel draws: the reading cards, the core
/// cards, and the height of the window they need.
struct MonitorLayout {
    rows: Vec<MonitorRow>,
    cpus: Vec<MonitorRow>,
    core_title_y: f32,
    height: i32,
}

fn monitor_layout(
    parts: crate::monitor::Parts,
    snapshot: &crate::monitor::Snapshot,
) -> MonitorLayout {
    let mut rows: Vec<MonitorRow> = Vec::new();
    let mut y = MONITOR_TOP;
    let mut last_group = "";
    for (label, value) in crate::monitor::detail_rows(parts.clone(), snapshot) {
        let group = monitor_group(&label);
        let heading = if !group.is_empty() && group != last_group {
            last_group = group;
            group
        } else {
            ""
        };
        if !heading.is_empty() {
            y += MONITOR_HEADING;
        }
        rows.push(MonitorRow {
            label: label.into(),
            value: value.clone().into(),
            heading: heading.into(),
            fraction: percent_fraction(&value),
            y: y as f32,
        });
        y += MONITOR_ROW + MONITOR_GAP;
    }
    let mut cpus: Vec<MonitorRow> = Vec::new();
    let mut core_title_y = -100.0f32;
    let cores = crate::monitor::detail_cores(parts.clone(), snapshot);
    if !cores.is_empty() {
        if !rows.is_empty() {
            y += 2;
        }
        core_title_y = y as f32;
        y += MONITOR_CORE_HEAD;
        for (i, (label, value)) in cores.into_iter().enumerate() {
            let line = i / MONITOR_CORE_COLS;
            let cy = y + line as i32 * (MONITOR_CORE_ROW + MONITOR_CORE_GAP);
            cpus.push(MonitorRow {
                label: label.into(),
                value: value.clone().into(),
                heading: "".into(),
                fraction: percent_fraction(&value),
                y: cy as f32,
            });
        }
        let lines = cpus.len().div_ceil(MONITOR_CORE_COLS) as i32;
        y += lines * (MONITOR_CORE_ROW + MONITOR_CORE_GAP) - MONITOR_CORE_GAP;
    } else if !rows.is_empty() {
        y -= MONITOR_GAP;
    } else {
        y += MONITOR_ROW;
    }
    // The busiest processes, when the CPU or memory reading is on. Each row
    // shows the process name, its CPU share and its memory.
    let procs: &[crate::monitor::ProcessUse] = if parts.cpu || parts.memory {
        &snapshot.top_processes
    } else {
        &[]
    };
    if !procs.is_empty() {
        if !rows.is_empty() || !cpus.is_empty() {
            y += 2;
        }
        for (i, proc_use) in procs.iter().enumerate() {
            let heading = if i == 0 {
                y += MONITOR_HEADING;
                "Top processes"
            } else {
                ""
            };
            rows.push(MonitorRow {
                label: proc_use.name.clone().into(),
                value: format!(
                    "{:.0}% · {}",
                    proc_use.cpu.clamp(0.0, 999.0),
                    crate::monitor::format_size(proc_use.memory)
                )
                .into(),
                heading: heading.into(),
                fraction: (proc_use.cpu / 100.0).clamp(0.0, 1.0),
                y: y as f32,
            });
            y += MONITOR_ROW + MONITOR_GAP;
        }
    }
    MonitorLayout {
        rows,
        cpus,
        core_title_y,
        height: y + MONITOR_PAD + MONITOR_BUTTON,
    }
}

/// The monitor panel's window height in device pixels: the height its rows
/// need, cut to the free space on the screen with a small margin. The rows
/// scroll when they are taller than the window.
fn monitor_window_height(logical_height: i32, scale: f32) -> i32 {
    let mon = crate::monitor_rect();
    let free = crate::free_rect(mon);
    let room = ((free.bottom - free.top) as f32 / scale - 16.0).max(160.0);
    ((logical_height as f32).min(room) * scale).round() as i32
}

/// Show the monitor detail panel for `bar` beside the module, which starts at
/// `anchor` device pixels along the bar and is `length` pixels long.
pub fn show_monitor(
    bar: usize,
    parts: crate::monitor::Parts,
    snapshot: &crate::monitor::Snapshot,
    anchor: i32,
    length: i32,
    dpi: i32,
) {
    let Some(m) = current_monitor() else {
        return;
    };
    close_panels(&[Panel::Monitor]);
    let layout = monitor_layout(parts, snapshot);
    let dpi = dpi.max(96);
    let scale = dpi as f32 / 96.0;
    let w = (MONITOR_W as f32 * scale).round() as i32;
    let h = monitor_window_height(layout.height, scale);
    m.ui.set_rows(ModelRc::new(slint::VecModel::from(layout.rows)));
    m.ui.set_cpus(ModelRc::new(slint::VecModel::from(layout.cpus)));
    m.ui.set_core_title_y(layout.core_title_y);
    m.ui.set_content_height((layout.height - MONITOR_BUTTON).max(0) as f32);
    m.ui.set_view_y(0.0);
    m.ui.on_task_manager(|| {
        hide_monitor();
        open_task_manager();
    });
    m.surface.resize(w, h, m.surface.dpi());
    m.outside.set(0);
    m.bar.set(bar);
    m.anchor.set(anchor);
    m.dpi.set(dpi);
    let (x, y) = crate::with_bar(bar, || {
        m.keep.set(keep_rect(anchor, length, dpi));
        place(anchor, w, h)
    });
    m.surface.show_at(x, y, w, h);
    unsafe {
        SetTimer(m.surface.hwnd, TIMER_MONITOR_POLL, MENU_POLL_MS, None);
    }
    m.surface.pump();
}

/// Put new readings from the bar that opened the panel into the open panel.
/// Readings from the other bars are ignored: each bar has its own monitor
/// parts, and letting them all write here made the panel flicker.
pub fn set_monitor(bar: usize, parts: crate::monitor::Parts, snapshot: &crate::monitor::Snapshot) {
    let Some(m) = current_monitor() else {
        return;
    };
    if !m.surface.visible() || m.bar.get() != bar {
        return;
    }
    let layout = monitor_layout(parts, snapshot);
    let dpi = m.dpi.get().max(96);
    let scale = dpi as f32 / 96.0;
    let w = (MONITOR_W as f32 * scale).round() as i32;
    let h = monitor_window_height(layout.height, scale);
    m.ui.set_rows(ModelRc::new(slint::VecModel::from(layout.rows)));
    m.ui.set_cpus(ModelRc::new(slint::VecModel::from(layout.cpus)));
    m.ui.set_core_title_y(layout.core_title_y);
    let content = (layout.height - MONITOR_BUTTON).max(0) as f32;
    m.ui.set_content_height(content);
    let view = (h as f32 / scale - 40.0).max(0.0);
    let max_y = (content - view).max(0.0);
    if m.ui.get_view_y() > max_y {
        m.ui.set_view_y(max_y);
    }
    if m.surface.size.get() != (w, h) {
        m.surface.resize(w, h, m.surface.dpi());
        let anchor = m.anchor.get();
        let (x, y) = crate::with_bar(bar, || place(anchor, w, h));
        m.surface.show_at(x, y, w, h);
    }
    m.surface.pump();
}

/// Close the monitor detail panel.
pub fn hide_monitor() {
    if let Some(m) = current_monitor() {
        unsafe {
            let _ = KillTimer(m.surface.hwnd, TIMER_MONITOR_POLL);
        }
        m.surface.hide();
    }
    crate::host::request_pump();
}

/// True while the monitor detail panel is on screen.
pub fn monitor_open() -> bool {
    match current_monitor() {
        Some(m) => m.surface.visible(),
        None => false,
    }
}

/// Has the pointer been away from the panel long enough to close it?
fn monitor_pointer_left(m: &MonitorPanel) -> bool {
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let keep = m.keep.get();
    let on_module = cursor.x >= keep.left
        && cursor.x <= keep.right
        && cursor.y >= keep.top
        && cursor.y <= keep.bottom;
    if on_module || m.surface.cursor_near(MENU_MARGIN) {
        m.outside.set(0);
        return false;
    }
    let checks = m.outside.get().saturating_add(1);
    m.outside.set(checks);
    checks >= MENU_GRACE
}

unsafe extern "system" fn monitor_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(m) = current_monitor() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &m.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_MONITOR_POLL {
                if monitor_pointer_left(&m) {
                    hide_monitor();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            hide_monitor();
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as u16 as i16 as i32) / 120;
            if notches != 0 {
                m.ui.invoke_scroll_steps(notches);
                surface.pump();
                surface.paint_now();
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ------------------------------------------------------------ volume panel ---

/// Show the volume panel beside the module, which starts at `anchor` device
/// pixels along the bar and is `length` pixels long.
pub fn show_volume(bar: usize, anchor: i32, length: i32, dpi: i32) {
    let Some(v) = current_volume_panel() else {
        return;
    };
    close_panels(&[Panel::Volume]);
    let dpi = dpi.max(96);
    v.bar.set(bar);
    v.anchor.set(anchor);
    v.dpi.set(dpi);
    v.outside.set(0);
    v.keep
        .set(crate::with_bar(bar, || keep_rect(anchor, length, dpi)));
    v.ui.set_view_y(0.0);
    sync_volume(&v);
    let content = volume_content(&v);
    let (w, h) = volume_size(content, dpi as f32 / 96.0);
    v.surface.resize(w, h, v.surface.dpi());
    let (x, y) = crate::with_bar(bar, || place(anchor, w, h));
    v.surface.show_at(x, y, w, h);
    unsafe {
        SetTimer(v.surface.hwnd, TIMER_VOLUME_POLL, VOLUME_POLL_MS, None);
    }
    v.surface.pump();
}

/// Close the volume panel.
pub fn hide_volume() {
    if let Some(v) = current_volume_panel() {
        unsafe {
            let _ = KillTimer(v.surface.hwnd, TIMER_VOLUME_POLL);
        }
        v.surface.hide();
    }
    crate::host::request_pump();
}

/// True while the volume panel is on screen.
pub fn volume_panel_open() -> bool {
    match current_volume_panel() {
        Some(v) => v.surface.visible(),
        None => false,
    }
}

/// The height the app rows need, in logical pixels.
fn volume_content(v: &VolumePanel) -> i32 {
    let rows = v.rows.borrow().len() as i32;
    if rows == 0 {
        VOLUME_EMPTY
    } else {
        rows * VOLUME_ROW + (rows - 1) * VOLUME_GAP
    }
}

/// The panel's window size in device pixels: the width, and the height its
/// rows need, cut to the free space on the screen with a small margin.
fn volume_size(content: i32, scale: f32) -> (i32, i32) {
    let w = (VOLUME_W as f32 * scale).round() as i32;
    let logical = VOLUME_APPS_TOP + content + VOLUME_PAD;
    let mon = crate::monitor_rect();
    let free = crate::free_rect(mon);
    let room = ((free.bottom - free.top) as f32 / scale - 16.0).max(160.0);
    let h = ((logical as f32).min(room) * scale).round() as i32;
    (w, h)
}

/// Read the output volume and the app sessions, and put them into the panel.
/// Returns true when something changed.
fn sync_volume(v: &VolumePanel) -> bool {
    let mut changed = false;
    let percent = crate::volume::percent().unwrap_or(0);
    if v.ui.get_volume() != percent {
        v.ui.set_volume(percent);
        changed = true;
    }
    let muted = crate::volume::muted().unwrap_or(false);
    if v.ui.get_muted() != muted {
        v.ui.set_muted(muted);
        changed = true;
    }
    let apps = crate::mixer::sessions();
    let rows: Vec<VolumeSessionRow> = apps
        .iter()
        .enumerate()
        .map(|(i, app)| VolumeSessionRow {
            id: app.id.clone().into(),
            name: app.name.clone().into(),
            percent: app.percent,
            muted: app.muted,
            y: (i as i32 * (VOLUME_ROW + VOLUME_GAP)) as f32,
        })
        .collect();
    let old = v.rows.borrow().clone();
    let same_shape = old.len() == rows.len()
        && old
            .iter()
            .zip(&rows)
            .all(|(a, b)| a.id == b.id && a.name == b.name);
    if same_shape {
        let model = v.model.borrow().clone();
        if let Some(model) = model {
            for (i, (a, b)) in old.iter().zip(&rows).enumerate() {
                if a.percent != b.percent || a.muted != b.muted {
                    model.set_row_data(i, b.clone());
                    changed = true;
                }
            }
        }
    } else {
        let model = Rc::new(slint::VecModel::from(rows.clone()));
        v.ui.set_sessions(ModelRc::from(model.clone()));
        *v.model.borrow_mut() = Some(model);
        changed = true;
    }
    *v.rows.borrow_mut() = rows;
    let content = if apps.is_empty() {
        VOLUME_EMPTY
    } else {
        let n = apps.len() as i32;
        n * VOLUME_ROW + (n - 1) * VOLUME_GAP
    };
    if (v.ui.get_sessions_height() - content as f32).abs() > 0.01 {
        v.ui.set_sessions_height(content as f32);
        changed = true;
    }
    // Size and place the window again when the rows changed its height.
    let dpi = v.dpi.get().max(96);
    let scale = dpi as f32 / 96.0;
    let (w, h) = volume_size(content, scale);
    if v.surface.size.get() != (w, h) {
        v.surface.resize(w, h, v.surface.dpi());
        if v.surface.visible() {
            let anchor = v.anchor.get();
            let bar = v.bar.get();
            let (x, y) = crate::with_bar(bar, || place(anchor, w, h));
            v.surface.show_at(x, y, w, h);
        }
        changed = true;
    }
    // Keep the scroll inside the list when the list gets shorter.
    let view = (h as f32 / scale - VOLUME_APPS_TOP as f32).max(0.0);
    let max_y = (content as f32 - view).max(0.0);
    if v.ui.get_view_y() > max_y {
        v.ui.set_view_y(max_y);
        changed = true;
    }
    changed
}

/// Put a change made in the panel on screen at once.
fn sync_volume_now() {
    if let Some(v) = current_volume_panel() {
        if sync_volume(&v) {
            v.surface.pump();
        }
    }
}

fn volume_changed(value: i32) {
    crate::volume::set_percent(value);
    sync_volume_now();
}

fn volume_toggle_mute() {
    let muted = crate::volume::muted().unwrap_or(false);
    crate::volume::set_muted(!muted);
    sync_volume_now();
}

fn volume_session_changed(id: slint::SharedString, value: i32) {
    if crate::mixer::set_percent(id.as_str(), value) {
        sync_volume_now();
    }
}

fn volume_session_mute(id: slint::SharedString) {
    if crate::mixer::toggle_mute(id.as_str()) {
        sync_volume_now();
    }
}

/// Has the pointer been away from the volume panel long enough to close it?
fn volume_pointer_left(v: &VolumePanel) -> bool {
    // A slider is held: the pointer may move off the panel for a moment
    // without closing it.
    if (unsafe { GetKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0 {
        v.outside.set(0);
        return false;
    }
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let keep = v.keep.get();
    let on_module = cursor.x >= keep.left
        && cursor.x <= keep.right
        && cursor.y >= keep.top
        && cursor.y <= keep.bottom;
    if on_module || v.surface.cursor_near(MENU_MARGIN) {
        v.outside.set(0);
        return false;
    }
    let checks = v.outside.get().saturating_add(1);
    v.outside.set(checks);
    checks >= MENU_GRACE
}

unsafe extern "system" fn volume_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(v) = current_volume_panel() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &v.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_VOLUME_POLL {
                let changed = sync_volume(&v);
                if volume_pointer_left(&v) {
                    hide_volume();
                } else if changed {
                    surface.pump();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            SetCapture(hwnd);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            surface.release_capture();
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            hide_volume();
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as u16 as i16 as i32) / 120;
            if notches != 0 {
                v.ui.invoke_scroll_steps(notches);
                surface.pump();
                surface.paint_now();
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// The rectangle of the gear on the bar, in screen pixels. The pointer can rest
/// there without closing the panel it just opened.
fn keep_rect(anchor: i32, length: i32, dpi: i32) -> RECT {
    let Some(bar) = crate::bar_rect() else {
        return RECT::default();
    };
    let len = (length as f32 * dpi.max(96) as f32 / 96.0).round() as i32;
    match crate::bar_edge() {
        Edge::Bottom | Edge::Top => RECT {
            left: bar.left + anchor,
            top: bar.top,
            right: bar.left + anchor + len,
            bottom: bar.bottom,
        },
        Edge::Left | Edge::Right => RECT {
            left: bar.left,
            top: bar.top + anchor,
            right: bar.right,
            bottom: bar.top + anchor + len,
        },
    }
}

/// Has the pointer been away from the panel long enough to close it?
fn system_pointer_left(s: &SystemPanel) -> bool {
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let keep = s.keep.get();
    let on_gear = cursor.x >= keep.left
        && cursor.x <= keep.right
        && cursor.y >= keep.top
        && cursor.y <= keep.bottom;
    if on_gear || s.surface.cursor_near(MENU_MARGIN) {
        s.outside.set(0);
        return false;
    }
    let checks = s.outside.get().saturating_add(1);
    s.outside.set(checks);
    checks >= MENU_GRACE
}

unsafe extern "system" fn system_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(s) = current_system() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &s.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_SYSTEM_POLL {
                if system_pointer_left(&s) {
                    hide_system();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            hide_system();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// What a click in the task overflow list does. Set once by the task module.
pub fn set_tasks_action(action: Rc<dyn Fn(usize)>) {
    TASKS_ACTION.with(|a| *a.borrow_mut() = Some(action));
}

/// What a right click in the task overflow list does. Set once by the task
/// module.
pub fn set_tasks_context(action: Rc<dyn Fn(usize)>) {
    TASKS_CONTEXT.with(|a| *a.borrow_mut() = Some(action));
}

/// What a middle click in the task overflow list does. Set once by the task
/// module.
pub fn set_tasks_close(action: Rc<dyn Fn(usize)>) {
    TASKS_CLOSE.with(|a| *a.borrow_mut() = Some(action));
}

/// Show the task buttons that did not fit, above the chevron at `anchor`
/// (device pixels along the bar's main axis).
pub fn show_tasks(items: Vec<TaskEntry>, anchor: i32, dpi: i32) {
    let Some(t) = current_tasks() else {
        return;
    };
    if items.is_empty() {
        return;
    }
    close_panels(&[Panel::Tasks]);
    let rows = items.len().min(TASKS_MAX_ROWS) as i32;
    let scale = dpi.max(96) as f32 / 96.0;
    let w = (TASKS_W as f32 * scale).round() as i32;
    let h = ((TASKS_PAD * 2 + rows * TASKS_ROW) as f32 * scale).round() as i32;
    t.ui.set_items(slint::ModelRc::new(slint::VecModel::from(items)));
    t.surface.resize(w, h, t.surface.dpi());
    t.outside.set(0);
    t.keep.set(bar_spot(anchor, MORE_SPOT, dpi));
    let (x, y) = place(anchor, w, h);
    t.surface.show_at(x, y, w, h);
    unsafe {
        SetTimer(t.surface.hwnd, TIMER_TASKS_POLL, MENU_POLL_MS, None);
    }
    t.surface.pump();
}

/// Close the task overflow list.
pub fn hide_tasks() {
    if let Some(t) = current_tasks() {
        unsafe {
            let _ = KillTimer(t.surface.hwnd, TIMER_TASKS_POLL);
        }
        t.surface.hide();
    }
    crate::host::request_pump();
}

/// True while the task overflow list is on screen.
pub fn tasks_open() -> bool {
    match current_tasks() {
        Some(t) => t.surface.visible(),
        None => false,
    }
}

/// Has the pointer been away from the list long enough to close it?
fn tasks_pointer_left(t: &TasksPanel) -> bool {
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let keep = t.keep.get();
    let on_chevron = cursor.x >= keep.left
        && cursor.x <= keep.right
        && cursor.y >= keep.top
        && cursor.y <= keep.bottom;
    if on_chevron || t.surface.cursor_near(MENU_MARGIN) {
        t.outside.set(0);
        return false;
    }
    let checks = t.outside.get().saturating_add(1);
    t.outside.set(checks);
    checks >= MENU_GRACE
}

unsafe extern "system" fn tasks_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(t) = current_tasks() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let surface = &t.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_TASKS_POLL {
                if tasks_pointer_left(&t) {
                    hide_tasks();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        // All three buttons reach the rows: left uses the window, right asks
        // for its menu, middle closes it.
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, button_for(msg), true);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, button_for(msg), false);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// What the hidden icons do when one is clicked or dragged. Set once by the
/// tray module.
pub fn set_tray_action(action: TrayAction) {
    TRAY_ACTION.with(|a| *a.borrow_mut() = Some(action));
}

/// Show the hidden icons above the chevron, which starts at `anchor` device
/// pixels along the bar's main axis.
pub fn show_tray(items: Vec<TrayItem>, anchor: i32, dpi: i32) {
    let Some(t) = current_tray() else {
        return;
    };
    t.bar.set(crate::active_bar());
    if items.is_empty() {
        return;
    }
    close_panels(&[Panel::Tray]);
    let rows = (items.len() as i32 + TRAY_COLS - 1) / TRAY_COLS;
    let scale = dpi.max(96) as f32 / 96.0;
    let w = ((TRAY_MARGIN * 2 + TRAY_COLS * TRAY_PITCH) as f32 * scale).round() as i32;
    let h = ((TRAY_MARGIN * 2 + rows * TRAY_PITCH) as f32 * scale).round() as i32;
    t.ui.set_items(slint::ModelRc::new(slint::VecModel::from(items)));
    t.surface.resize(w, h, t.surface.dpi());
    t.outside.set(0);
    t.press.set(None);
    t.keep.set(chevron_rect(anchor, dpi));
    let (x, y) = place(anchor, w, h);
    t.surface.show_at(x, y, w, h);
    unsafe {
        SetTimer(t.surface.hwnd, TIMER_TRAY_POLL, TRAY_POLL_MS, None);
    }
    t.surface.pump();
}

/// Replace the icons in an open popup.
pub fn set_tray_items(items: Vec<TrayItem>) {
    if let Some(t) = current_tray() {
        t.ui.set_items(slint::ModelRc::new(slint::VecModel::from(items)));
    }
}

/// Close the hidden icons.
pub fn hide_tray() {
    if let Some(t) = current_tray() {
        unsafe {
            let _ = KillTimer(t.surface.hwnd, TIMER_TRAY_POLL);
        }
        t.surface.hide();
        t.press.set(None);
    }
    crate::tooltip::hide();
    crate::host::request_pump();
}

/// True while the hidden icons are on screen.
pub fn tray_open() -> bool {
    match current_tray() {
        Some(t) => t.surface.visible(),
        None => false,
    }
}

/// The chevron's place on the bar, in screen pixels.
fn chevron_rect(anchor: i32, dpi: i32) -> RECT {
    bar_spot(anchor, TRAY_CHEVRON, dpi)
}

/// The place of a button on the bar that starts at `anchor` (device pixels
/// along the main axis) and is `size` logical pixels long, in screen pixels.
/// A margin is added, so a small overshoot with the mouse does not count as
/// leaving it.
fn bar_spot(anchor: i32, size: i32, dpi: i32) -> RECT {
    let Some(bar) = crate::bar_rect() else {
        return RECT::default();
    };
    let size = (size * dpi / 96).max(size);
    let (x, y) = match crate::bar_edge() {
        Edge::Bottom => (bar.left + anchor, bar.bottom - size),
        Edge::Top => (bar.left + anchor, bar.top),
        Edge::Left => (bar.left, bar.top + anchor),
        Edge::Right => (bar.right - size, bar.top + anchor),
    };
    RECT {
        left: x - MENU_MARGIN,
        top: y - MENU_MARGIN,
        right: x + size + MENU_MARGIN,
        bottom: y + size + MENU_MARGIN,
    }
}

/// Path of the program that owns a window, for the volume mixer search.
fn window_program_path(hwnd: HWND) -> Option<String> {
    unsafe {
        use windows::core::PWSTR;
        use windows::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(process);
        if !ok || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(
            &buf[..(len as usize).min(buf.len())],
        ))
    }
}

unsafe extern "system" fn enum_sndvol(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let found = &mut *(lparam.0 as *mut Option<HWND>);
    if !IsWindowVisible(hwnd).as_bool() {
        return TRUE;
    }
    if let Some(path) = window_program_path(hwnd) {
        let is_mixer = std::path::Path::new(&path)
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("sndvol.exe"));
        if is_mixer {
            *found = Some(hwnd);
            return BOOL(0);
        }
    }
    TRUE
}

/// Open the Windows volume mixer near the volume module at `anchor` (device
/// pixels along the bar's main axis). Windows puts it near the top-left on its
/// own; start it near the module and move it once its window is up.
pub fn open_mixer(anchor: i32) {
    let bar = crate::bar_rect();
    let edge = crate::bar_edge();
    let mon = crate::monitor_rect();
    let dpi = (unsafe { GetDpiForWindow(crate::host::panel_hwnd()) } as i32).max(96);
    let scale = dpi as f32 / 96.0;
    let guess_w = (360.0 * scale).round() as i32;
    let guess_h = (560.0 * scale).round() as i32;
    let (gx, gy) = match bar {
        Some(bar) => place_in(bar, edge, mon, anchor - guess_w / 2, guess_w, guess_h),
        None => (
            mon.left + ((mon.right - mon.left) - guess_w) / 2,
            mon.top + ((mon.bottom - mon.top) - guess_h) / 2,
        ),
    };
    let coord = (((gy as u16 as u32) << 16) | (gx as u16 as u32)) as i32;
    let mut cmd = std::process::Command::new("sndvol.exe");
    cmd.arg("-t").arg(coord.to_string());
    if let Err(e) = cmd.spawn() {
        crate::warn!("volume: could not open the mixer: {e}");
        return;
    }
    let Some(bar) = bar else {
        return;
    };
    // The window takes a moment to appear. Find it, then put it beside the
    // module, clear of the bar, so its place does not depend on Windows'
    // memory of where it was last.
    std::thread::spawn(move || {
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let mut found: Option<HWND> = None;
            unsafe {
                let _ = EnumWindows(
                    Some(enum_sndvol),
                    LPARAM(&mut found as *mut Option<HWND> as isize),
                );
            }
            let Some(hwnd) = found else {
                continue;
            };
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
                continue;
            }
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w <= 0 || h <= 0 {
                continue;
            }
            let (x, y) = place_in(bar, edge, mon, anchor - w / 2, w, h);
            unsafe {
                let _ = SetWindowPos(hwnd, HWND_TOP, x, y, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
                activate(hwnd);
            }
            break;
        }
    });
}

/// Show the list at `width` x `height` device pixels, next to the launcher
/// button at `anchor` (device pixels along the bar's main axis).
pub fn show(anchor: i32, width: i32, height: i32) {
    let Some(p) = current() else {
        return;
    };
    close_panels(&[Panel::Launcher]);
    p.bar.set(crate::active_bar());
    // Remember who had focus, so it can get it back when the list closes.
    let foreground = unsafe { GetForegroundWindow() };
    if foreground != p.surface.hwnd {
        p.previous.set(foreground.0 as isize);
    }
    p.surface.resize(width, height, p.surface.dpi());
    let (x, y) = place(anchor, width, height);
    p.surface.show_at(x, y, width, height);
    // Take the keyboard, so typing goes to the search box at once.
    activate(p.surface.hwnd);
    // Put the cursor in the search box, so typing starts the search.
    p.ui.invoke_focus_search();
    p.surface.pump();
}

/// Make the popup the foreground window and give it the focus. The bar's
/// windows never activate, so the program has no right to the foreground on
/// its own; the input queues are joined for the call, as the shell does for
/// its own menus.
fn activate(hwnd: HWND) {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground == hwnd {
            let _ = SetFocus(hwnd);
            return;
        }
        let target = GetWindowThreadProcessId(foreground, None);
        let me = GetCurrentThreadId();
        let joined = target != 0 && target != me;
        if joined {
            let _ = AttachThreadInput(me, target, BOOL(1));
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
        if joined {
            let _ = AttachThreadInput(me, target, BOOL(0));
        }
    }
}

/// Show a right-click menu at the cursor, `width` x `height` device pixels.
/// It opens upward, away from the bar, in a window of its own.
pub fn show_menu(entries: Vec<MenuEntry>, width: i32, height: i32) {
    let (x, y) = menu_place(width, height);
    show_menu_at(entries, width, height, x, y);
}

/// Show a yes/no question near the cursor in the menu window, `width` x
/// `height` device pixels. `confirm_answer` reports the button: 0 is the left
/// one, 1 the right one.
pub fn show_confirm(width: i32, height: i32) {
    let Some(m) = current_menu() else {
        return;
    };
    let (x, y) = menu_place(width, height);
    // A task thumbnail must not sit over the question.
    crate::tooltip::hide();
    close_panels(&[Panel::Launcher, Panel::Menu]);
    m.bar.set(crate::active_bar());
    m.ui
        .set_menu(slint::ModelRc::new(slint::VecModel::from(Vec::<MenuEntry>::new())));
    m.ui.set_confirm(true);
    m.surface.resize(width, height, m.surface.dpi());
    m.outside.set(0);
    m.surface.show_at(x, y, width, height);
    unsafe {
        SetTimer(m.surface.hwnd, TIMER_MENU_POLL, MENU_POLL_MS, None);
    }
    m.surface.pump();
}

/// Show the open menu again where it is, for a menu whose rows changed. The
/// edge nearest the bar stays put, so the menu does not jump to the pointer.
pub fn refresh_menu(entries: Vec<MenuEntry>, width: i32, height: i32) {
    let Some(m) = current_menu() else {
        return;
    };
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(m.surface.hwnd, &mut rect) }.is_err() {
        show_menu(entries, width, height);
        return;
    }
    let mon = crate::monitor_rect();
    let x = rect.left.clamp(mon.left, (mon.right - width).max(mon.left));
    let y = if crate::bar_edge() == Edge::Bottom {
        // The menu opened upward from the bar: keep its bottom edge in place.
        (rect.bottom - height).clamp(mon.top, (mon.bottom - height).max(mon.top))
    } else {
        // The menu opened downward or beside the bar: keep its top edge.
        rect.top.clamp(mon.top, (mon.bottom - height).max(mon.top))
    };
    show_menu_at(entries, width, height, x, y);
}

/// Put a menu's rows on screen at `(x, y)`.
fn show_menu_at(entries: Vec<MenuEntry>, width: i32, height: i32, x: i32, y: i32) {
    let Some(m) = current_menu() else {
        return;
    };
    // A task thumbnail must not sit over the menu.
    crate::tooltip::hide();
    // The app list behind a right-click menu stays open.
    close_panels(&[Panel::Launcher, Panel::Menu]);
    m.bar.set(crate::active_bar());
    m.ui.set_confirm(false);
    m.ui.set_menu(slint::ModelRc::new(slint::VecModel::from(entries)));
    m.surface.resize(width, height, m.surface.dpi());
    m.outside.set(0);
    m.surface.show_at(x, y, width, height);
    // The pointer is over the menu now. Watch it: when it leaves, the menu
    // closes, even if Windows does not send the leave message.
    unsafe {
        SetTimer(m.surface.hwnd, TIMER_MENU_POLL, MENU_POLL_MS, None);
    }
    m.surface.pump();
}

/// Close the app list.
pub fn hide() {
    crate::tooltip::hide();
    if let Some(p) = current() {
        p.surface.hide();
        p.focused.set(false);
        // Give focus back to the window the user came from, if the search box
        // had taken it.
        unsafe {
            if GetForegroundWindow() == p.surface.hwnd {
                let previous = p.previous.get();
                if previous != 0 {
                    let _ = SetForegroundWindow(HWND(previous as *mut c_void));
                }
            }
        }
    }
    // Wake the panel so the launcher button drops its highlight.
    crate::host::request_pump();
}

/// Close the right-click menu. The app list behind it stays as it is.
pub fn hide_menu() {
    if let Some(m) = current_menu() {
        unsafe {
            let _ = KillTimer(m.surface.hwnd, TIMER_MENU_POLL);
        }
        m.surface.hide();
    }
    crate::host::request_pump();
}

/// Fill the list before showing it. `apps` is shared with the caller, which
/// fills in icons row by row as they load.
pub fn set_items(pinned: Vec<AppItem>, recent: Vec<AppItem>, apps: slint::ModelRc<AppItem>) {
    if let Some(p) = current() {
        p.ui.set_pinned(slint::ModelRc::new(slint::VecModel::from(pinned)));
        p.ui.set_recent(slint::ModelRc::new(slint::VecModel::from(recent)));
        p.ui.set_apps(apps);
    }
}

/// Fill the pinned tiles and the recent list without touching the app list,
/// so its scroll position stays when icons arrive.
pub fn set_pinned(pinned: Vec<AppItem>, recent: Vec<AppItem>) {
    if let Some(p) = current() {
        p.ui.set_pinned(slint::ModelRc::new(slint::VecModel::from(pinned)));
        p.ui.set_recent(slint::ModelRc::new(slint::VecModel::from(recent)));
    }
}

/// Put the panel layout in the popup: which sections show, and where each one
/// sits in logical pixels. The popup resizes itself when its sections change,
/// so this runs before `show`.
pub fn set_layout(layout: LauncherLayout) {
    let Some(p) = current() else {
        return;
    };
    p.ui.set_show_search(layout.visible[0]);
    p.ui.set_show_user(layout.visible[1]);
    p.ui.set_show_pinned(layout.visible[2]);
    p.ui.set_show_recent(layout.visible[3]);
    p.ui.set_show_shortcuts(layout.visible[4]);
    p.ui.set_show_apps(layout.visible[5]);
    p.ui.set_show_power(layout.visible[6]);
    let px = |r: LauncherRect| {
        (
            r.x * LAUNCHER_CELL,
            r.y * LAUNCHER_CELL,
            r.w * LAUNCHER_CELL,
            r.h * LAUNCHER_CELL,
        )
    };
    let (x, y, w, h) = px(layout.rects[0]);
    p.ui.set_search_x(x);
    p.ui.set_search_y(y);
    p.ui.set_search_w(w);
    p.ui.set_search_h(h);
    let (x, y, w, h) = px(layout.rects[1]);
    p.ui.set_user_x(x);
    p.ui.set_user_y(y);
    p.ui.set_user_w(w);
    p.ui.set_user_h(h);
    let (x, y, w, h) = px(layout.rects[2]);
    p.ui.set_pinned_x(x);
    p.ui.set_pinned_y(y);
    p.ui.set_pinned_w(w);
    p.ui.set_pinned_h(h);
    let (x, y, w, h) = px(layout.rects[3]);
    p.ui.set_recent_x(x);
    p.ui.set_recent_y(y);
    p.ui.set_recent_w(w);
    p.ui.set_recent_h(h);
    let (x, y, w, h) = px(layout.rects[4]);
    p.ui.set_shortcuts_x(x);
    p.ui.set_shortcuts_y(y);
    p.ui.set_shortcuts_w(w);
    p.ui.set_shortcuts_h(h);
    let (x, y, w, h) = px(layout.rects[5]);
    p.ui.set_apps_x(x);
    p.ui.set_apps_y(y);
    p.ui.set_apps_w(w);
    p.ui.set_apps_h(h);
    let (x, y, w, h) = px(layout.rects[6]);
    p.ui.set_power_x(x);
    p.ui.set_power_y(y);
    p.ui.set_power_w(w);
    p.ui.set_power_h(h);
    update_shortcut_layout(&p.ui);
}

/// Set the section outline of the open list: 0 off, 1 or 2 pixels. The line
/// is light on a dark panel and dark on a light one, so it shows on any panel
/// color.
pub fn set_outline(px: i32, background: &str) {
    if let Some(p) = current() {
        p.ui.set_section_outline(px.clamp(0, 4));
        let (r, g, b) = crate::config::parse_color(background).unwrap_or((0x25, 0x2A, 0x30));
        let luma = r as u32 * 299 + g as u32 * 587 + b as u32 * 114;
        let color = if luma < 128_000 {
            slint::Color::from_argb_u8(0xCC, 255, 255, 255)
        } else {
            slint::Color::from_argb_u8(0xCC, 0, 0, 0)
        };
        p.ui.set_section_outline_color(color);
    }
}

/// Put the shortcut tiles of the shortcuts section in the popup.
pub fn set_shortcuts(shortcuts: Vec<AppItem>) {
    if let Some(p) = current() {
        p.ui.set_shortcuts(slint::ModelRc::new(slint::VecModel::from(shortcuts)));
        update_shortcut_layout(&p.ui);
    }
}

/// The best tile size and grid for the shortcut icons inside a section of
/// `w` x `h` logical pixels: the arrangement that gives the largest icons,
/// with ties going to fewer rows and a squarer grid.
pub(crate) fn shortcut_grid(w: i32, h: i32, n: usize) -> (i32, i32, i32) {
    const GAP: i32 = 4;
    const PAD: i32 = 4;
    const MAX_TILE: i32 = 40;
    if n == 0 || w <= 0 || h <= 0 {
        return (1, 1, 24);
    }
    let n = n as i32;
    let mut best = (n, 1, 24);
    let mut best_key = (i32::MIN, i32::MIN, i32::MIN);
    for cols in 1..=n {
        let rows = (n + cols - 1) / cols;
        let tw = (w - 2 * PAD - (cols - 1) * GAP) / cols;
        let th = (h - 2 * PAD - (rows - 1) * GAP) / rows;
        let tile = tw.min(th).min(MAX_TILE);
        let key = (tile, -rows, -(cols - rows).abs());
        if key > best_key {
            best_key = key;
            best = (cols, rows, tile);
        }
    }
    let tile = best.2.max(8);
    (best.0, best.1, tile)
}

/// Put the shortcut tile grid into the popup, for the section size it has now.
fn update_shortcut_layout(ui: &LauncherPopup) {
    let w = ui.get_shortcuts_w();
    let h = ui.get_shortcuts_h();
    let n = ui.get_shortcuts().row_count();
    let (cols, rows, tile) = shortcut_grid(w, h, n);
    ui.set_shortcut_cols(cols);
    ui.set_shortcut_rows(rows);
    ui.set_shortcut_tile(tile as f32);
}

/// Show the tooltip of a shortcut icon. `lx`, `ly`, `lw`, `lh` are its place
/// in the popup window, in logical pixels.
pub fn show_launcher_tip(text: &str, lx: f32, ly: f32, lw: f32, lh: f32) {
    let Some(p) = current() else {
        return;
    };
    if !p.surface.visible() {
        return;
    }
    let scale = p.surface.dpi() as f32 / 96.0;
    let mut origin = POINT::default();
    unsafe {
        let _ = ClientToScreen(p.surface.hwnd, &mut origin);
    }
    let item = crate::tooltip::Item {
        x: origin.x + (lx * scale).round() as i32,
        y: origin.y + (ly * scale).round() as i32,
        width: (lw * scale).round() as i32,
        height: (lh * scale).round() as i32,
    };
    crate::tooltip::show_near(text, item);
}

/// Hide the tooltip of a shortcut icon.
pub fn hide_launcher_tip() {
    crate::tooltip::hide();
}

/// Put the user header in the popup: the name, its first letter and the
/// account picture, when Windows has one.
pub fn set_user(name: String, initial: String, avatar: Option<slint::Image>) {
    if let Some(p) = current() {
        p.ui.set_user_name(name.into());
        p.ui.set_user_initial(initial.into());
        p.ui.set_user_has_avatar(avatar.is_some());
        p.ui.set_user_avatar(avatar.unwrap_or_default());
    }
}

/// A launcher panel section was moved or resized on the settings grid. The
/// new place is kept when it stays inside the grid and overlaps no other
/// section; the saved layout then replaces the automatic one.
/// The settings page of the window drop areas. It sits after the module pages.
const ZONES_PAGE: i32 = 32;

/// Fill the Drop areas page from the config: the switch, the screens, and the
/// areas of the screen in view, each as a part of the free area from 0 to
/// 10000.
fn push_zone_values(g: &SettingsState, all: &Config) {
    let zones = &all.drop_zones;
    g.set_zones_enabled(zones.enabled);
    g.set_zones_page(ZONES_PAGE);
    let screens = crate::monitor_count().max(1) as usize;
    // The config counts screens from 1; the preview counts them from 0.
    let mut screen = ZONE_SCREEN.with(|s| s.get()).min(screens - 1);
    let mut selected = ZONE_SELECTED.with(|s| s.get());
    if selected < 0 || selected as usize >= zones.zones.len() {
        selected = -1;
    } else {
        // The chosen area may sit on another screen than the one in view.
        screen = zones.zones[selected as usize]
            .screen
            .saturating_sub(1)
            .min(screens - 1);
    }
    let mut boxes: Vec<ZoneBox> = Vec::new();
    let mut count = 0;
    for (i, z) in zones.zones.iter().enumerate() {
        let z_screen = z.screen.saturating_sub(1).min(screens - 1);
        if z_screen == screen {
            count += 1;
        }
        boxes.push(ZoneBox {
            name: z.name.clone().into(),
            screen: z_screen as i32,
            x: (z.x * 10000.0).round() as i32,
            y: (z.y * 10000.0).round() as i32,
            w: (z.w * 10000.0).round() as i32,
            h: (z.h * 10000.0).round() as i32,
            selected: i as i32 == selected,
        });
    }
    // Keep the screen and the chosen area, so the next push keeps them.
    ZONE_SCREEN.with(|s| s.set(screen));
    ZONE_SELECTED.with(|s| s.set(selected));
    g.set_zone_screens(strings(crate::monitor_names().into_iter()));
    g.set_zone_screen(screen as i32);
    g.set_zone_selected(selected);
    g.set_zone_screen_count(count);
    g.set_zone_name(
        if selected >= 0 {
            zones.zones[selected as usize].name.clone()
        } else {
            String::new()
        }
        .into(),
    );
    g.set_zone_boxes(ModelRc::new(slint::VecModel::from(boxes)));
    g.set_zone_guide_x(-1);
    g.set_zone_guide_y(-1);
    g.set_zone_min((crate::config::DROP_ZONE_MIN * 10000.0).round() as i32);
    let free = crate::screen_free_rect(screen);
    let aspect =
        (free.right - free.left).max(1) as f64 / (free.bottom - free.top).max(1) as f64 * 100.0;
    let aspect = aspect.round().clamp(10.0, 1000.0);
    g.set_zone_aspect(aspect as i32);
    // The preview map size. The page draws the map at this size and the snap
    // reach is about 6 map pixels on either axis.
    let map_h = (360.0_f64).min(400.0 * 100.0 / aspect).max(1.0);
    let map_w = (400.0_f64).min(map_h * aspect / 100.0).max(1.0);
    g.set_zone_map_w(map_w as f32);
    g.set_zone_map_h(map_h as f32);
    g.set_zone_snap_x((6.0 * 10000.0 / map_w).round().max(1.0) as i32);
    g.set_zone_snap_y((6.0 * 10000.0 / map_h).round().max(1.0) as i32);
}

/// Save the drop areas and show what the file now holds. The change belongs
/// to the program, so the bars are not rebuilt; the drop hook takes the new
/// areas at once.
fn zones_save(cfg: &crate::config::DropZonesCfg) {
    let path = config_path();
    if let Err(e) = crate::config::set_drop_zones(&path, cfg) {
        note(&format!("Could not save the drop areas: {e}"));
        return;
    }
    crate::mark_program_save();
    let all = file_config();
    crate::zones::apply(&all, crate::theme::accent_rgb());
    crate::request_reload();
    push_values();
}

/// Add a drop area on the screen in view, and select it.
fn zone_add() {
    let mut cfg = file_config().drop_zones;
    if cfg.zones.len() >= crate::config::DROP_ZONES_MAX {
        note(&format!(
            "The most drop areas is {}. Remove one first.",
            crate::config::DROP_ZONES_MAX
        ));
        return;
    }
    let screens = crate::monitor_count().max(1) as usize;
    let screen = ZONE_SCREEN.with(|s| s.get()).min(screens - 1);
    let n = cfg
        .zones
        .iter()
        .filter(|z| z.screen.saturating_sub(1).min(screens - 1) == screen)
        .count();
    // A new area starts in the middle of the screen, moved a little for each
    // area so they do not sit right on top of each other.
    let step = 0.04 * (n % 4) as f64;
    cfg.zones.push(crate::config::DropZoneCfg {
        name: format!("Area {}", n + 1),
        // The config counts screens from 1.
        screen: screen + 1,
        x: (0.28 + step).min(0.62),
        y: (0.25 + step).min(0.5),
        w: 0.38,
        h: 0.5,
    });
    ZONE_SELECTED.with(|s| s.set((cfg.zones.len() - 1) as i32));
    zones_save(&cfg);
}

/// Remove the chosen drop area. The first area left on its screen is chosen.
fn zone_remove() {
    let mut cfg = file_config().drop_zones;
    let selected = ZONE_SELECTED.with(|s| s.get());
    if selected < 0 || selected as usize >= cfg.zones.len() {
        return;
    }
    let screens = crate::monitor_count().max(1) as usize;
    let screen = cfg.zones[selected as usize]
        .screen
        .saturating_sub(1)
        .min(screens - 1);
    cfg.zones.remove(selected as usize);
    let next = cfg
        .zones
        .iter()
        .position(|z| z.screen.saturating_sub(1).min(screens - 1) == screen)
        .map(|i| i as i32)
        .unwrap_or(-1);
    ZONE_SELECTED.with(|s| s.set(next));
    zones_save(&cfg);
}

/// One area was moved or resized on the preview. Its numbers are parts of the
/// free area from 0 to 10000; the config keeps them as 0.0 to 1.0. The area
/// is chosen, so its name can be changed at once.
fn zone_change(index: i32, x: i32, y: i32, w: i32, h: i32) {
    let mut cfg = file_config().drop_zones;
    let Some(z) = cfg.zones.get_mut(index.max(0) as usize) else {
        return;
    };
    z.x = x as f64 / 10000.0;
    z.y = y as f64 / 10000.0;
    z.w = w as f64 / 10000.0;
    z.h = h as f64 / 10000.0;
    // An area with a screen that is no longer there moves to the screen it is
    // shown on, so it can be fixed by editing.
    let screens = crate::monitor_count().max(1) as usize;
    let z_screen = z.screen.saturating_sub(1).min(screens - 1);
    z.screen = z_screen + 1;
    ZONE_SCREEN.with(|s| s.set(z_screen));
    ZONE_SELECTED.with(|s| s.set(index));
    zones_save(&cfg);
}

/// Choose one area, so its name shows in the box and Remove acts on it.
fn zone_select(index: i32) {
    let cfg = file_config().drop_zones;
    if index >= 0 {
        if let Some(z) = cfg.zones.get(index as usize) {
            let screens = crate::monitor_count().max(1) as usize;
            let screen = z.screen.saturating_sub(1).min(screens - 1);
            ZONE_SCREEN.with(|s| s.set(screen));
        }
    }
    ZONE_SELECTED.with(|s| s.set(index));
    push_values();
}

/// Rename the chosen area. The settings box sends this when Enter is pressed.
fn zone_rename(name: &str) {
    let mut cfg = file_config().drop_zones;
    let selected = ZONE_SELECTED.with(|s| s.get());
    if selected < 0 {
        return;
    }
    let clean: String = name
        .trim()
        .chars()
        .take(crate::config::DROP_ZONE_NAME_MAX)
        .collect();
    if clean.is_empty() {
        return;
    }
    let Some(z) = cfg.zones.get_mut(selected as usize) else {
        return;
    };
    z.name = clean;
    zones_save(&cfg);
}

/// Show the areas of another screen. The first area on that screen, if any,
/// is chosen.
fn zone_pick_screen(value: i32) {
    let cfg = file_config().drop_zones;
    let screens = crate::monitor_count().max(1) as usize;
    let screen = (value.max(0) as usize).min(screens - 1);
    ZONE_SCREEN.with(|s| s.set(screen));
    let selected = cfg
        .zones
        .iter()
        .position(|z| z.screen.saturating_sub(1).min(screens - 1) == screen)
        .map(|i| i as i32)
        .unwrap_or(-1);
    ZONE_SELECTED.with(|s| s.set(selected));
    push_values();
}

fn launcher_grid_change(kind: &str, x: i32, y: i32, w: i32, h: i32) {
    let all = file_config();
    let bar = settings_bar();
    let Some(cfg) = all.bars.get(bar) else {
        return;
    };
    let Some(i) = LAUNCHER_SECTIONS.iter().position(|n| *n == kind) else {
        return;
    };
    let layout = cfg.launcher.section_layout();
    if !layout.visible[i] {
        return;
    }
    let candidate = LauncherRect::fit(x, y, w, h);
    for (j, rect) in layout.rects.iter().enumerate() {
        if j != i && layout.visible[j] && candidate.overlaps(*rect) {
            return;
        }
    }
    let mut rects = layout.rects;
    rects[i] = candidate;
    let entries = crate::config::launcher_layout_entries(&rects);
    let path = config_path();
    if let Err(e) = crate::config::set_launcher_sections(&path, bar, &entries) {
        note(&format!("Could not save the panel layout: {e}"));
        return;
    }
    push_values();
}

/// A section chip was dropped on the panel grid at a cell, or clicked (`x`,
/// `y` are negative) to add it at the first free place. The section is turned
/// on and keeps the rectangle it was given.
fn launcher_grid_add(kind: &str, x: i32, y: i32) {
    let all = file_config();
    let bar = settings_bar();
    let Some(cfg) = all.bars.get(bar) else {
        return;
    };
    let Some(i) = LAUNCHER_SECTIONS.iter().position(|n| *n == kind) else {
        return;
    };
    let layout = cfg.launcher.section_layout();
    if layout.visible[i] {
        return;
    }
    if kind == "search" && !cfg.launcher.show_apps {
        note("The search box needs All apps. Add All apps first.");
        return;
    }
    let Some(key) = crate::config::launcher_section_key(kind) else {
        return;
    };
    let def = crate::config::launcher_default_rect(kind);
    let free =
        |r: LauncherRect| {
            !layout.rects.iter().enumerate().any(|(j, other)| {
                layout.visible[j] && other.w > 0 && other.h > 0 && r.overlaps(*other)
            })
        };
    let candidate = if x < 0 || y < 0 {
        // A click on the chip: the first free place, from the top left.
        let mut found = None;
        'scan: for cy in 0..=(LAUNCHER_GRID_ROWS - def.h) {
            for cx in 0..=(LAUNCHER_GRID_COLS - def.w) {
                let r = LauncherRect {
                    x: cx,
                    y: cy,
                    w: def.w,
                    h: def.h,
                };
                if free(r) {
                    found = Some(r);
                    break 'scan;
                }
            }
        }
        match found {
            Some(r) => r,
            None => {
                note("No room on the panel for that section. Resize or move a section first.");
                return;
            }
        }
    } else {
        let r = LauncherRect::fit(x, y, def.w, def.h);
        if !free(r) {
            return;
        }
        r
    };
    let mut rects = layout.rects;
    rects[i] = candidate;
    let entries = crate::config::launcher_layout_entries(&rects);
    let path = config_path();
    if let Err(e) = crate::config::set_launcher_panel(&path, bar, &[(key, true)], &entries) {
        note(&format!("Could not save the panel layout: {e}"));
        return;
    }
    push_values();
}

/// A section chip was dragged off the panel grid: turn the section off. A
/// custom layout keeps the places of the other sections; the automatic
/// layout makes room for them again.
fn launcher_grid_remove(kind: &str) {
    let all = file_config();
    let bar = settings_bar();
    let Some(cfg) = all.bars.get(bar) else {
        return;
    };
    let Some(i) = LAUNCHER_SECTIONS.iter().position(|n| *n == kind) else {
        return;
    };
    let Some(key) = crate::config::launcher_section_key(kind) else {
        return;
    };
    let layout = cfg.launcher.section_layout();
    if !layout.visible[i] {
        return;
    }
    let path = config_path();
    let result = if layout.custom {
        let mut rects = layout.rects;
        rects[i] = LauncherRect::default();
        let entries = crate::config::launcher_layout_entries(&rects);
        crate::config::set_launcher_panel(&path, bar, &[(key, false)], &entries)
    } else {
        crate::config::set_launcher_panel(&path, bar, &[(key, false)], &[])
    };
    if let Err(e) = result {
        note(&format!("Could not save the panel layout: {e}"));
        return;
    }
    push_values();
}

/// Put the open launcher panel back on its automatic layout.
fn launcher_grid_reset() {
    let path = config_path();
    if let Err(e) = crate::config::set_launcher_sections(&path, settings_bar(), &[]) {
        note(&format!("Could not reset the panel layout: {e}"));
        return;
    }
    crate::config::set_current_launcher_panel(None);
    push_values();
}

/// Pick a built-in panel layout for one bar. 0 puts the automatic layout back
/// with every section on; 1 and up pick a preset. The section switches and the
/// section rectangles are saved together, in one file write.
fn launcher_panel_preset(index: i32) {
    let flags: Vec<(&str, bool)>;
    let entries: Vec<String>;
    if index <= 0 {
        flags = crate::config::LAUNCHER_SECTIONS
            .iter()
            .filter_map(|kind| crate::config::launcher_section_key(kind).map(|key| (key, true)))
            .collect();
        entries = Vec::new();
    } else if let Some(preset) = crate::config::LAUNCHER_PANEL_PRESETS.get((index - 1) as usize) {
        flags = crate::config::launcher_preset_flags(preset);
        entries = crate::config::launcher_layout_entries(&preset.rects);
    } else {
        return;
    }
    let path = config_path();
    if let Err(e) = crate::config::set_launcher_panel(&path, settings_bar(), &flags, &entries) {
        note(&format!("Could not save the panel layout: {e}"));
        return;
    }
    crate::config::set_current_launcher_panel(None);
    push_values();
}

/// Save the panel layout of the current bar under the typed name.
fn launcher_panel_save(name: &str) {
    let cfg = settings_bar_cfg(&file_config());
    match crate::config::save_launcher_panel(name, &cfg.launcher) {
        Ok(clean) => {
            push_values();
            note(&format!("Saved the panel layout \"{clean}\"."));
        }
        Err(e) => note(&format!("Could not save the panel layout: {e}")),
    }
}

/// Remove one saved panel layout.
fn launcher_panel_remove(index: i32) {
    let names = crate::config::launcher_panel_names();
    let Some(name) = names.get(index.max(0) as usize) else {
        return;
    };
    match crate::config::remove_launcher_panel(name) {
        Ok(clean) => {
            push_values();
            note(&format!("Removed the panel layout \"{clean}\"."));
        }
        Err(e) => note(&format!("Could not remove the panel layout: {e}")),
    }
}

/// Use a saved panel layout: its section switches and section places become
/// the panel of the current bar.
fn launcher_panel_use(index: i32) {
    let names = crate::config::launcher_panel_names();
    let Some(name) = names.get(index.max(0) as usize) else {
        return;
    };
    let saved = match crate::config::launcher_panel(name) {
        Ok(p) => p,
        Err(e) => {
            note(&format!("Could not use the panel layout: {e}"));
            return;
        }
    };
    let path = config_path();
    if let Err(e) =
        crate::config::set_launcher_panel(&path, settings_bar(), &saved.flags(), &saved.sections)
    {
        note(&format!("Could not use the panel layout: {e}"));
        return;
    }
    crate::config::set_current_launcher_panel(Some(name));
    push_values();
    note(&format!("Using the panel layout \"{name}\"."));
}

/// Save the panel layout of the current bar back into the saved panel layout
/// it came from. The settings window shows this button on that panel only.
fn launcher_panel_save_over(index: i32) {
    let names = crate::config::launcher_panel_names();
    let Some(name) = names.get(index.max(0) as usize) else {
        return;
    };
    if crate::config::current_launcher_panel().as_deref() != Some(name.as_str()) {
        note("A change is saved only into the panel layout in use.");
        return;
    }
    let cfg = settings_bar_cfg(&file_config());
    match crate::config::save_launcher_panel(name, &cfg.launcher) {
        Ok(clean) => {
            push_values();
            note(&format!("Saved the panel layout \"{clean}\"."));
        }
        Err(e) => note(&format!("Could not save the panel layout: {e}")),
    }
}

/// Put the open pinned folder in the popup, or clear it with an empty title.
pub fn set_folder(title: String, apps: Vec<AppItem>) {
    if let Some(p) = current() {
        p.ui.set_folder_title(title.into());
        p.ui.set_folder_apps(slint::ModelRc::new(slint::VecModel::from(apps)));
    }
}

/// Repaint after the list data changed from outside (icons arriving).
pub fn refresh() {
    if let Some(p) = current() {
        p.surface.pump();
    }
}

/// Put the all-apps list back at the top.
pub fn reset_app_scroll() {
    if let Some(p) = current() {
        p.ui.invoke_reset_list();
    }
}

/// Give the launcher module a handle to the list UI, once, to set callbacks.
pub fn with_ui(f: impl FnOnce(&LauncherPopup)) {
    if let Some(p) = current() {
        f(&p.ui);
    }
}

/// Give the menu module a handle to the menu UI, once, to set callbacks.
pub fn with_menu(f: impl FnOnce(&PanelMenu)) {
    if let Some(m) = current_menu() {
        f(&m.ui);
    }
}

pub fn is_open() -> bool {
    match current() {
        Some(p) => p.surface.visible(),
        None => false,
    }
}

/// True while a right-click menu is on screen.
/// True while a popup of the bar is on screen. An auto-hide bar stays out then:
/// the pointer leaves the bar to use the popup, and the bar must not go away
/// under it. The settings window does not count: it is a window of its own, so
/// the bar hides and comes back as usual while it is open.
pub fn any_open() -> bool {
    is_open() || menu_open()
}

pub fn menu_open() -> bool {
    match current_menu() {
        Some(m) => m.surface.visible(),
        None => false,
    }
}

/// Close the list when the pointer is not over it. Called when the pointer
/// leaves the bar: moving from the launcher button up into the list must not
/// close it, but moving away from both must.
pub fn hide_if_cursor_outside() {
    let Some(p) = current() else {
        return;
    };
    if !is_open() {
        return;
    }
    if p.focused.get() {
        // The search box has the keyboard: the list stays until the user
        // presses Esc, clicks elsewhere, or uses the launcher button again.
        return;
    }
    unsafe {
        // A menu is open over the list: the pointer leaving the list for the
        // menu must not close the list.
        if menu_open() || GetCapture() == p.surface.hwnd {
            return;
        }
    }
    let mut cursor = POINT::default();
    let mut rect = RECT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
        let _ = GetWindowRect(p.surface.hwnd, &mut rect);
    }
    let inside = cursor.x >= rect.left
        && cursor.x < rect.right
        && cursor.y >= rect.top
        && cursor.y < rect.bottom;
    if !inside {
        hide();
    }
}

impl Surface {
    /// The Slint surface for the component window just created.
    fn new(hwnd: HWND, timer: usize) -> Option<Surface> {
        let window = crate::host::take_adapter()?;
        Some(Surface {
            hwnd,
            window,
            size: Cell::new((0, 0)),
            buffer: RefCell::new(Vec::new()),
            dib: RefCell::new(Vec::new()),
            timer,
        })
    }

    fn dpi(&self) -> i32 {
        (unsafe { GetDpiForWindow(self.hwnd) } as i32).max(96)
    }

    fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    /// Put the window at `x`, `y` with this size, and show it.
    fn show_at(&self, x: i32, y: i32, w: i32, h: i32) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    /// Let go of the mouse.
    fn release_capture(&self) {
        unsafe {
            let _ = ReleaseCapture();
        }
    }

    /// Release the mouse and hide the window.
    fn hide(&self) {
        unsafe {
            if GetCapture() == self.hwnd {
                self.release_capture();
            }
            let _ = KillTimer(self.hwnd, self.timer);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn resize(&self, w: i32, h: i32, dpi: i32) {
        if w <= 0 || h <= 0 {
            return;
        }
        // Showing the window sends a second WM_SIZE with the size we already
        // have. Re-allocating there would wipe the frame and Slint would not
        // draw it again, so the popup would show a black box.
        if self.size.get() == (w, h) {
            return;
        }
        self.size.set((w, h));
        let n = (w as usize) * (h as usize);
        {
            let mut buf = self.buffer.borrow_mut();
            buf.clear();
            buf.resize(n, TRANSPARENT);
            let mut dib = self.dib.borrow_mut();
            dib.clear();
            dib.resize(n, 0);
        }
        self.window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: dpi as f32 / 96.0,
        });
        self.window.set_size(PhysicalSize::new(w as u32, h as u32));
        // A new buffer always needs a full paint, even if the UI content did
        // not change.
        self.window.request_redraw();
        self.pump();
    }

    fn pump(&self) {
        let started = std::time::Instant::now();
        slint::platform::update_timers_and_animations();
        self.render_if_needed();
        self.schedule_wakeup();
        let ms = started.elapsed().as_millis();
        if ms >= 40 {
            crate::warn!("ui: popup draw took {ms} ms");
        }
    }

    /// Ask for a new frame in a moment: several changes in one go draw once,
    /// and the caller is not held while the window draws.
    fn queue_pump(&self) {
        self.window.request_redraw();
        unsafe {
            let _ = SetTimer(self.hwnd, TIMER_QUEUE_DRAW, 16, None);
        }
    }

    fn render_if_needed(&self) {
        let (w, h) = self.size.get();
        if w <= 0 || h <= 0 {
            return;
        }
        let drawn = {
            let mut buf = self.buffer.borrow_mut();
            if buf.len() != (w as usize) * (h as usize) {
                return;
            }
            self.window.draw_if_needed(|renderer| {
                buf.fill(TRANSPARENT);
                renderer.render(buf.as_mut_slice(), w as usize);
            })
        };
        if !drawn {
            return;
        }
        {
            let buf = self.buffer.borrow();
            let mut dib = self.dib.borrow_mut();
            for (d, s) in dib.iter_mut().zip(buf.iter()) {
                *d = (s.alpha as u32) << 24
                    | (s.red as u32) << 16
                    | (s.green as u32) << 8
                    | s.blue as u32;
            }
        }
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn schedule_wakeup(&self) {
        let ms = if self.window.has_active_animations() {
            Some(16)
        } else {
            slint::platform::duration_until_next_timer_update()
                .map(|d| (d.as_millis() as u32).clamp(10, 1000))
        };
        unsafe {
            match ms {
                Some(ms) => {
                    SetTimer(self.hwnd, self.timer, ms, None);
                }
                None => {
                    let _ = KillTimer(self.hwnd, self.timer);
                }
            }
        }
    }

    fn key_pressed(&self, text: String) {
        self.window
            .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        self.pump();
    }

    fn key_released(&self, text: String) {
        self.window
            .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        self.pump();
    }

    fn active(&self, active: bool) {
        self.window
            .dispatch_event(WindowEvent::WindowActiveChanged(active));
    }

    /// Is the mouse pointer over this window, or within `margin` pixels of it?
    /// The border counts as inside: the menu opens with the pointer on its
    /// bottom edge.
    fn cursor_near(&self, margin: i32) -> bool {
        let mut pt = POINT::default();
        let mut rect = RECT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_err() || GetWindowRect(self.hwnd, &mut rect).is_err() {
                return true;
            }
        }
        pt.x >= rect.left - margin
            && pt.x <= rect.right + margin
            && pt.y >= rect.top - margin
            && pt.y <= rect.bottom + margin
    }

    fn inside(&self, x: i32, y: i32) -> bool {
        let mut rect = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rect);
        }
        x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
    }

    fn blit(&self) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            self.paint(hdc);
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    /// Paint the last frame at once, without waiting for WM_PAINT. A stream of
    /// mouse moves keeps the paint message waiting, so a drag would stutter.
    fn paint_now(&self) {
        unsafe {
            let hdc = GetDC(self.hwnd);
            if !hdc.is_invalid() {
                self.paint(hdc);
                let _ = ReleaseDC(self.hwnd, hdc);
            }
        }
    }

    fn paint(&self, hdc: HDC) {
        let (w, h) = self.size.get();
        let dib = self.dib.borrow();
        if w <= 0 || h <= 0 || dib.len() != (w as usize) * (h as usize) {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // negative = top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            StretchDIBits(
                hdc,
                0,
                0,
                w,
                h,
                0,
                0,
                w,
                h,
                Some(dib.as_ptr() as *const c_void),
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }

    fn logical(&self, x: i32, y: i32) -> LogicalPosition {
        let s = self.dpi() as f32 / 96.0;
        LogicalPosition::new(x as f32 / s, y as f32 / s)
    }

    /// Ask Windows for a mouse-leave message when the pointer leaves the
    /// window. Every overlay window that tracks hover calls this on each move.
    unsafe fn track_leave(&self) {
        let mut track = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        let _ = TrackMouseEvent(&mut track);
    }

    /// Tell the UI the pointer left the window and draw any hover change.
    fn pointer_exited(&self) {
        self.window.dispatch_event(WindowEvent::PointerExited);
        self.pump();
    }

    fn pointer_moved(&self, x: i32, y: i32) {
        self.window.dispatch_event(WindowEvent::PointerMoved {
            position: self.logical(x, y),
        });
        self.pump();
    }

    fn pointer_button(&self, x: i32, y: i32, button: PointerEventButton, pressed: bool) {
        let position = self.logical(x, y);
        self.window.dispatch_event(if pressed {
            WindowEvent::PointerPressed { position, button }
        } else {
            WindowEvent::PointerReleased { position, button }
        });
        self.pump();
    }

    fn pointer_scrolled(&self, x: i32, y: i32, notches: i32) {
        self.window.dispatch_event(WindowEvent::PointerScrolled {
            position: self.logical(x, y),
            delta_x: 0.0,
            delta_y: (notches as f32) * 20.0,
        });
        self.pump();
    }
}

/// Has the pointer been away from the menu long enough to close it? A small
/// overshoot with the mouse is forgiven.
fn pointer_left(m: &Menu) -> bool {
    if m.surface.cursor_near(MENU_MARGIN) {
        m.outside.set(0);
        return false;
    }
    let checks = m.outside.get().saturating_add(1);
    m.outside.set(checks);
    checks >= MENU_GRACE
}

fn mouse_pos(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

/// Keys the search box edits with. Printable characters arrive as WM_CHAR
/// instead.
fn special_key(vk: u32) -> Option<String> {
    let key = match vk {
        v if v == VK_BACK.0 as u32 => slint::platform::Key::Backspace,
        v if v == VK_TAB.0 as u32 => slint::platform::Key::Tab,
        v if v == VK_RETURN.0 as u32 => slint::platform::Key::Return,
        v if v == VK_DELETE.0 as u32 => slint::platform::Key::Delete,
        v if v == VK_LEFT.0 as u32 => slint::platform::Key::LeftArrow,
        v if v == VK_RIGHT.0 as u32 => slint::platform::Key::RightArrow,
        v if v == VK_UP.0 as u32 => slint::platform::Key::UpArrow,
        v if v == VK_DOWN.0 as u32 => slint::platform::Key::DownArrow,
        v if v == VK_HOME.0 as u32 => slint::platform::Key::Home,
        v if v == VK_END.0 as u32 => slint::platform::Key::End,
        _ => return None,
    };
    Some(char::from(key).to_string())
}

fn button_for(msg: u32) -> PointerEventButton {
    match msg {
        WM_RBUTTONDOWN | WM_RBUTTONUP => PointerEventButton::Right,
        WM_MBUTTONDOWN | WM_MBUTTONUP => PointerEventButton::Middle,
        _ => PointerEventButton::Left,
    }
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(p) = current() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    // The list acts on the bar that opened it, not on the bar that pumped last.
    crate::set_active_bar(p.bar.get());
    let surface = &p.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            surface.track_leave();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            // A menu is showing over the list: the pointer left the list for
            // the menu, so the list stays. A focused list stays too: it may
            // just have shrunk under the pointer while the user typed.
            if !menu_open() && !p.focused.get() && GetCapture() != hwnd {
                hide();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            // A click outside the menu closes it (the window holds the mouse
            // while a menu is open).
            if !surface.inside(x, y) {
                hide();
                return LRESULT(0);
            }
            SetCapture(hwnd);
            surface.pointer_button(x, y, button_for(msg), true);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            surface.release_capture();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, button_for(msg), false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as u16 as i16 as i32) / 120;
            if notches != 0 {
                let (sx, sy) = mouse_pos(lparam);
                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                surface.pointer_scrolled(pt.x, pt.y, notches);
            }
            LRESULT(0)
        }
        // Keys go to the search box (the Slint window decides which item has
        // focus). The popup takes focus when it is clicked.
        WM_CHAR => {
            if let Some(c) = char::from_u32(wparam.0 as u32) {
                if !c.is_control() {
                    surface.key_pressed(c.to_string());
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if vk == VK_ESCAPE.0 as u32 {
                hide();
                return LRESULT(0);
            }
            if let Some(key) = special_key(vk) {
                surface.key_pressed(key);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = wparam.0 as u32;
            if let Some(key) = special_key(vk) {
                surface.key_released(key);
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            p.focused.set(true);
            surface.active(true);
            // Typing goes to the search box as soon as the list is up.
            p.ui.invoke_focus_search();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            p.focused.set(false);
            surface.active(false);
            // The user went to another window: the list closes, as the Start
            // menu does.
            if is_open() {
                hide();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(m) = current_menu() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    // The menu acts on the bar whose module opened it.
    crate::set_active_bar(m.bar.get());
    let surface = &m.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            // How the menu closes: a check of where the pointer is, ten times a
            // second. It needs no mouse capture and no leave message.
            if wparam.0 == TIMER_MENU_POLL {
                if pointer_left(&m) {
                    hide_menu();
                    hide_if_cursor_outside();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            // The menu does not hold the mouse, so only a click on it arrives.
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, button_for(msg), true);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, button_for(msg), false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let notches = ((wparam.0 >> 16) as u16 as i16 as i32) / 120;
            if notches != 0 {
                let (sx, sy) = mouse_pos(lparam);
                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                surface.pointer_scrolled(pt.x, pt.y, notches);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Which hidden icon sits at a point of the popup, if any.
fn tray_hit(t: &TrayOverflow, x: i32, y: i32) -> Option<usize> {
    let scale = t.surface.dpi() as f32 / 96.0;
    let count = t.ui.get_items().row_count();
    let margin = TRAY_MARGIN as f32 * scale;
    let pitch = TRAY_PITCH as f32 * scale;
    // The icon square inside its cell: the gap around it is not the icon.
    let cell = (TRAY_PITCH - 4) as f32 * scale;
    let lx = x as f32 - margin;
    let ly = y as f32 - margin;
    if lx < 0.0 || ly < 0.0 {
        return None;
    }
    let col = (lx / pitch).floor() as usize;
    let row = (ly / pitch).floor() as usize;
    if col >= TRAY_COLS as usize {
        return None;
    }
    if lx - col as f32 * pitch > cell || ly - row as f32 * pitch > cell {
        return None;
    }
    let index = row * TRAY_COLS as usize + col;
    (index < count).then_some(index)
}

/// Show the name of the hidden icon under the pointer, or hide the tip when
/// no icon is there. The tip sits just above the icon, as on the bar.
fn tray_tip(t: &TrayOverflow, hwnd: HWND, x: i32, y: i32) {
    let Some(index) = tray_hit(t, x, y) else {
        crate::tooltip::hide();
        return;
    };
    let Some(item) = t.ui.get_items().row_data(index) else {
        crate::tooltip::hide();
        return;
    };
    let text = item.tip.as_str().trim().to_string();
    if text.is_empty() {
        crate::tooltip::hide();
        return;
    }
    let scale = t.surface.dpi() as f32 / 96.0;
    let margin = TRAY_MARGIN as f32 * scale;
    let pitch = TRAY_PITCH as f32 * scale;
    let cell = (TRAY_PITCH - 4) as f32 * scale;
    let col = (index % TRAY_COLS as usize) as f32;
    let row = (index / TRAY_COLS as usize) as f32;
    let mut origin = POINT::default();
    unsafe {
        let _ = ClientToScreen(hwnd, &mut origin);
    }
    let anchor = crate::tooltip::Item {
        x: origin.x + (margin + col * pitch).round() as i32,
        y: origin.y + (margin + row * pitch).round() as i32,
        width: cell.round() as i32,
        height: cell.round() as i32,
    };
    crate::tooltip::show_near(&text, anchor);
}

fn tray_act(index: usize, act: TrayAct) {
    TRAY_ACTION.with(|action| {
        if let Some(action) = action.borrow().as_ref() {
            (action.0)(index, act);
        }
    });
}

/// Has the pointer been away from the hidden icons long enough to close them?
/// The chevron on the bar counts as inside: the icons open from there.
fn tray_pointer_left(t: &TrayOverflow) -> bool {
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let keep = t.keep.get();
    let on_chevron = cursor.x >= keep.left
        && cursor.x <= keep.right
        && cursor.y >= keep.top
        && cursor.y <= keep.bottom;
    if on_chevron || t.surface.cursor_near(MENU_MARGIN) {
        t.outside.set(0);
        return false;
    }
    let checks = t.outside.get().saturating_add(1);
    t.outside.set(checks);
    checks >= MENU_GRACE
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(t) = current_tray() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    // The icons belong to the bar whose tray module opened them.
    crate::set_active_bar(t.bar.get());
    let surface = &t.surface;
    match msg {
        WM_PAINT => {
            surface.blit();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
            surface.resize(w, h, surface.dpi());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_TRAY_POLL {
                if tray_pointer_left(&t) {
                    hide_tray();
                }
                return LRESULT(0);
            }
            surface.pump();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_pos(lparam);
            surface.pointer_moved(x, y);
            // A press that moves away from its icon puts the icon back on the
            // bar: the same drag idea as hiding one.
            if let Some((index, px, py)) = t.press.get() {
                let limit = (8 * surface.dpi() / 96).max(6);
                let dx = x - px;
                let dy = y - py;
                if dx * dx + dy * dy > limit * limit {
                    t.press.set(None);
                    let _ = ReleaseCapture();
                    hide_tray();
                    tray_act(index, TrayAct::Restore);
                }
            }
            if surface.visible() {
                tray_tip(&t, hwnd, x, y);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            match tray_hit(&t, x, y) {
                Some(index) => {
                    crate::tooltip::hide();
                    t.press.set(Some((index, x, y)));
                    SetCapture(hwnd);
                    surface.pointer_button(x, y, PointerEventButton::Left, true);
                }
                None => hide_tray(),
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            let (x, y) = mouse_pos(lparam);
            surface.pointer_button(x, y, PointerEventButton::Left, false);
            if let Some((index, _, _)) = t.press.take() {
                if tray_hit(&t, x, y) == Some(index) {
                    // Two quick clicks on one icon also send the double-click
                    // message, as the bar does.
                    let now = windows::Win32::System::SystemInformation::GetTickCount();
                    let (when, last) = t.last_click.get();
                    let twice = last == index && now.wrapping_sub(when) <= GetDoubleClickTime();
                    t.last_click.set((now, index));
                    if twice {
                        tray_act(index, TrayAct::Double);
                    }
                    tray_act(index, TrayAct::Click);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            match tray_hit(&t, x, y) {
                Some(index) => {
                    crate::tooltip::hide();
                    t.press_right.set(Some((index, x, y)));
                    SetCapture(hwnd);
                }
                None => hide_tray(),
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let _ = ReleaseCapture();
            if let Some((index, _, _)) = t.press_right.take() {
                // The program's menu opens at the cursor, as from the bar.
                tray_act(index, TrayAct::Right);
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            hide_tray();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(k, s)| (k.to_string(), s.to_string()))
            .collect()
    }

    #[test]
    fn a_module_dropped_on_the_bar_changes_region() {
        let mut start = table(&[("launcher", "48")]);
        let mut center = table(&[("tasks", "\"fill\"")]);
        let mut end = table(&[("clock", "90")]);

        // The clock goes to the start, and keeps its size.
        drop_into(&mut start, &mut center, &mut end, "clock", 0, 2, 2, 0);
        assert_eq!(start, table(&[("launcher", "48"), ("clock", "90")]));
        assert!(end.is_empty());

        // The task list leaves the middle. It still fills, so it grows across
        // the space between the start and the end.
        drop_into(&mut start, &mut center, &mut end, "tasks", 2, 99, 1, 0);
        assert!(center.is_empty());
        assert_eq!(end, table(&[("tasks", "\"fill\"")]));
    }

    #[test]
    fn several_spacers_live_side_by_side() {
        let mut start = table(&[("spacer", "24"), ("clock", "90"), ("spacer", "60")]);
        let mut center = Vec::new();
        let mut end = Vec::new();
        // The second spacer moves to the end, and the first one stays.
        drop_into(&mut start, &mut center, &mut end, "spacer", 2, 99, 0, 2);
        assert_eq!(start, table(&[("spacer", "24"), ("clock", "90")]));
        assert_eq!(end, table(&[("spacer", "60")]));
    }

    #[test]
    fn a_new_module_gets_a_size_that_suits_it() {
        let mut start = Vec::new();
        let mut center = table(&[("tasks", "\"fill\"")]);
        let mut end = Vec::new();
        drop_into(&mut start, &mut center, &mut end, "tray", 1, 99, -1, -1);
        assert_eq!(center, table(&[("tasks", "\"fill\""), ("tray", "120")]));
        drop_into(&mut start, &mut center, &mut end, "system", 0, 99, -1, -1);
        assert_eq!(start, table(&[("system", "36")]));
    }

    #[test]
    fn a_module_lands_at_the_place_the_pointer_names() {
        let mut start = table(&[("launcher", "48"), ("system", "36")]);
        let mut center = Vec::new();
        let mut end = Vec::new();
        drop_into(&mut start, &mut center, &mut end, "clock", 0, 1, -1, -1);
        assert_eq!(
            start,
            table(&[("launcher", "48"), ("clock", "90"), ("system", "36")])
        );
    }

    #[test]
    fn a_module_moves_to_the_slot_it_was_dropped_on() {
        let mut start = table(&[("launcher", "48"), ("clock", "90"), ("system", "36")]);
        let mut center = Vec::new();
        let mut end = Vec::new();
        // The launcher goes between the clock and the system button.
        drop_into(&mut start, &mut center, &mut end, "launcher", 0, 2, 0, 0);
        assert_eq!(
            start,
            table(&[("clock", "90"), ("launcher", "48"), ("system", "36")])
        );
    }

    #[test]
    fn gear_modules_are_counted_over_all_bars() {
        // The default file has one, at the end of the bar.
        assert_eq!(system_modules(&crate::config::Config::builtin()), 1);
        // A bar without one counts zero, whatever its other modules are.
        let text = "[[bar]]\n\n[bar.panel]\nname = \"Empty\"\n\n[[bar.layout.start]]\nmodule = \"clock\"\nsize = 90\n";
        let cfg = crate::config::Config::parse(text).unwrap();
        assert_eq!(system_modules(&cfg), 0);
    }

    #[test]
    fn a_broken_config_is_not_written() {
        let dir = std::env::temp_dir().join("officiumsera-write-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.toml");
        std::fs::write(&path, crate::config::DEFAULT_CONFIG).unwrap();

        // A layout edit that still parses is written as usual.
        assert!(crate::config::set_layout(
            &path,
            0,
            &[("clock".to_string(), "90".to_string())],
            &[],
            &[]
        )
        .is_ok());
        assert!(crate::config::Config::load(&path).is_ok());

        // A value that breaks the file is refused, and the old text stays.
        let before = std::fs::read_to_string(&path).unwrap();
        assert!(crate::config::set_value(&path, 0, "panel", "thickness", "not a number").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const SCREEN: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    fn bar(edge: Edge) -> RECT {
        match edge {
            Edge::Bottom => RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            Edge::Top => RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 48,
            },
            Edge::Left => RECT {
                left: 0,
                top: 0,
                right: 48,
                bottom: 1080,
            },
            Edge::Right => RECT {
                left: 1872,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
        }
    }

    #[test]
    fn bottom_bar_opens_upwards_by_its_button() {
        assert_eq!(
            place_in(bar(Edge::Bottom), Edge::Bottom, SCREEN, 8, 640, 400),
            (8, 632)
        );
    }

    #[test]
    fn top_bar_opens_downwards() {
        assert_eq!(
            place_in(bar(Edge::Top), Edge::Top, SCREEN, 8, 640, 400),
            (8, 48)
        );
    }

    #[test]
    fn vertical_bar_opens_sideways_by_its_button() {
        assert_eq!(
            place_in(bar(Edge::Left), Edge::Left, SCREEN, 100, 640, 400),
            (48, 100)
        );
        assert_eq!(
            place_in(bar(Edge::Right), Edge::Right, SCREEN, 100, 640, 400),
            (1232, 100)
        );
    }

    #[test]
    fn a_button_near_the_end_slides_the_popup_back() {
        // Bottom bar, button at x = 1600: the popup would end past 1920.
        assert_eq!(
            place_in(bar(Edge::Bottom), Edge::Bottom, SCREEN, 1600, 640, 400),
            (1280, 632)
        );
        // Left bar, button low on the bar.
        assert_eq!(
            place_in(bar(Edge::Left), Edge::Left, SCREEN, 900, 640, 400),
            (48, 680)
        );
    }

    #[test]
    fn a_monitor_with_an_offset_still_holds_the_popup() {
        let mon = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let bar = RECT {
            left: -1920,
            top: 1032,
            right: 0,
            bottom: 1080,
        };
        assert_eq!(place_in(bar, Edge::Bottom, mon, 8, 640, 400), (-1912, 632));
    }

    #[test]
    fn a_title_bar_part_moves_between_areas() {
        let zone = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut zones = [zone(&["title"]), vec![], zone(&["min", "max", "close"])];
        // Move close to the middle.
        layout_part_drop(&mut zones, "close", 1, 0, 2, 2);
        assert_eq!(zones[0], zone(&["title"]));
        assert_eq!(zones[1], zone(&["close"]));
        assert_eq!(zones[2], zone(&["min", "max"]));
        // Move the title before minimize.
        layout_part_drop(&mut zones, "title", 2, 0, 0, 0);
        assert!(zones[0].is_empty());
        assert_eq!(zones[2], zone(&["title", "min", "max"]));
        // Add Pin and Roll up from the row below the preview.
        layout_part_drop(&mut zones, "pin", 2, 1, -1, -1);
        layout_part_drop(&mut zones, "rollup", 0, 0, -1, -1);
        assert_eq!(zones[0], zone(&["rollup"]));
        assert_eq!(zones[2], zone(&["title", "pin", "min", "max"]));
    }

    #[test]
    fn title_bar_layout_places_pin_and_rollup_buttons() {
        use desktailor_hook::shared;
        let area = (0, 0, 400, 30);
        let (title, btns) = shared::layout_titlebar(
            shared::pack_zone(["min"]),
            shared::pack_zone(["title"]),
            shared::pack_zone(["rollup", "pin", "max", "close"]),
            area,
            44,
            0,
            8,
        );
        let t = title.unwrap();
        assert_eq!(t.zone, 1);
        let min = btns.iter().find(|b| b.part == shared::PART_MIN).unwrap();
        let pin = btns.iter().find(|b| b.part == shared::PART_PIN).unwrap();
        let rollup = btns.iter().find(|b| b.part == shared::PART_ROLLUP).unwrap();
        let max = btns.iter().find(|b| b.part == shared::PART_MAX).unwrap();
        let close = btns.iter().find(|b| b.part == shared::PART_CLOSE).unwrap();
        assert_eq!(min.left, 8);
        assert_eq!(close.right, 392);
        assert_eq!(rollup.left, max.left - 2 * 44);
        assert_eq!(pin.left, rollup.left + 44);
        assert!(t.left >= min.right);
        assert!(t.right <= rollup.left);
        assert!(t.right - t.left > 60);
        // All six parts fit in one zone, not just four.
        let all = shared::pack_zone(["title", "min", "max", "pin", "rollup", "close"]);
        assert_eq!(shared::zone_parts(all).len(), 6);
    }
}
