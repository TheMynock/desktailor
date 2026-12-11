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
use std::ffi::c_void;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, PhysicalSize};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{config_path, Config, Edge, Mode, TaskbarMode};
use crate::ui::{
    AppItem, LauncherPopup, MenuEntry, PanelMenu, PopupTheme, SettingsState, SettingsWindow,
    SystemPopup, TaskEntry, TasksPopup, TrayItem, TrayPopup,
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
const TIMER_TASKS: usize = 28;
/// Checks where the pointer is while the task overflow list is open.
const TIMER_TASKS_POLL: usize = 29;
const TIMER_SETTINGS: usize = 30;
/// The settings window, logical pixels. Must match SettingsWindow in
/// panel.slint.
const SETTINGS_W: i32 = 470;
const SETTINGS_H: i32 = 620;
/// The task overflow list, logical pixels. Must match TasksPopup in
/// panel.slint.
const TASKS_W: i32 = 240;
const TASKS_ROW: i32 = 30;
const TASKS_PAD: i32 = 4;
/// How many rows that list shows.
const TASKS_MAX_ROWS: usize = 16;
/// Size of the chevron at the end of a full task list, logical pixels. Same as
/// MORE_W in src/modules/tasks.rs.
const MORE_SPOT: i32 = 26;
/// The system panel, logical pixels. Must match SystemPopup in panel.slint.
const SYSTEM_W: i32 = 200;
const SYSTEM_ROW: i32 = 30;
/// Rows in the panel, separator lines included. Must match SystemPopup.
const SYSTEM_ROWS: i32 = 12;
const SYSTEM_PAD: i32 = 6;
/// Hay often that check runs, in milliseconds.
const TRAY_POLL_MS: u32 = 100;
/// The hidden-icon grid, logical pixels. Must match TrayPopup in panel.slint.
const TRAY_MARGIN: i32 = 8;
const TRAY_PITCH: i32 = 32;
const TRAY_COLS: i32 = 4;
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
}

/// The right-click menu window.
struct Menu {
    surface: Surface,
    ui: PanelMenu,
    /// Checks in a row with the pointer away from the menu.
    outside: Cell<u8>,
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
    /// The last left click: (time, index), to spot a double click.
    last_click: Cell<(u32, usize)>,
    /// The chevron on the bar. The pointer may rest there without closing the
    /// icons, because that is where it was when they opened.
    keep: Cell<RECT>,
}

/// The system panel under the gear.
struct SystemPanel {
    surface: Surface,
    /// Kept alive: the window draws this component. The bar's settings window
    /// will wire its own callbacks through it.
    _ui: SystemPopup,
    /// Checks in a row with the pointer away from the panel.
    outside: Cell<u8>,
    /// The gear on the bar. The pointer rests there just after the panel opens.
    keep: Cell<RECT>,
}

/// The settings window: a normal window with a title bar, so it can be moved
/// and closed like any other program's window.
struct Settings {
    surface: Surface,
    ui: SettingsWindow,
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

thread_local! {
    static POPUP: RefCell<Option<Rc<Popup>>> = RefCell::new(None);
    static MENU: RefCell<Option<Rc<Menu>>> = RefCell::new(None);
    static TRAY: RefCell<Option<Rc<TrayOverflow>>> = RefCell::new(None);
    static SYSTEM: RefCell<Option<Rc<SystemPanel>>> = RefCell::new(None);
    static TASKS: RefCell<Option<Rc<TasksPanel>>> = RefCell::new(None);
    static SETTINGS: RefCell<Option<Rc<Settings>>> = RefCell::new(None);
    static TRAY_ACTION: RefCell<Option<TrayAction>> = RefCell::new(None);
    static TASKS_ACTION: RefCell<Option<Rc<dyn Fn(usize)>>> = RefCell::new(None);
    static TASKS_CONTEXT: RefCell<Option<Rc<dyn Fn(usize)>>> = RefCell::new(None);
    static TASKS_CLOSE: RefCell<Option<Rc<dyn Fn(usize)>>> = RefCell::new(None);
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

fn current_tasks() -> Option<Rc<TasksPanel>> {
    TASKS.with(|t| t.borrow().clone())
}

fn current_settings() -> Option<Rc<Settings>> {
    SETTINGS.with(|s| s.borrow().clone())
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
        let mut ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        if no_activate {
            ex |= WS_EX_NOACTIVATE;
        }
        CreateWindowExW(
            ex, class, title, WS_POPUP, 0, 0, 10, 10, None, None, hinstance, None,
        )
        .map_err(|e| e.to_string())
    }
}

/// Create the windows and the Slint components once, hidden. Must run after the
/// panel window exists, because the Slint platform hands out one adapter per
/// window in creation order: 0 = panel, 1 = app list, 2 = menu.
pub fn init() {
    let hwnd = match create_window(
        w!("PlasmaPopupWindow"),
        w!("Plasma Panel"),
        Some(popup_wnd_proc),
        false,
    ) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("popup: could not create the window: {e}");
            return;
        }
    };
    let ui = match LauncherPopup::new() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("popup: could not create the UI: {e}");
            return;
        }
    };
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, 1, TIMER_POPUP) else {
        eprintln!("popup: Slint did not create a window");
        return;
    };
    POPUP.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(Popup {
            surface,
            ui,
            previous: Cell::new(0),
            focused: Cell::new(false),
        }))
    });

    let hwnd = match create_window(
        w!("PlasmaMenuWindow"),
        w!("Plasma Menu"),
        Some(menu_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("menu: could not create the window: {e}");
            return;
        }
    };
    let ui = match PanelMenu::new() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("menu: could not create the UI: {e}");
            return;
        }
    };
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, 2, TIMER_MENU) else {
        eprintln!("menu: Slint did not create a window");
        return;
    };
    MENU.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(Menu {
            surface,
            ui,
            outside: Cell::new(0),
        }))
    });

    let hwnd = match create_window(
        w!("PlasmaTrayWindow"),
        w!("Plasma Tray"),
        Some(tray_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("tray popup: could not create the window: {e}");
            return;
        }
    };
    let ui = match TrayPopup::new() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("tray popup: could not create the UI: {e}");
            return;
        }
    };
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, 3, TIMER_TRAY) else {
        eprintln!("tray popup: Slint did not create a window");
        return;
    };
    TRAY.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(TrayOverflow {
            surface,
            ui,
            outside: Cell::new(0),
            press: Cell::new(None),
            press_right: Cell::new(None),
            last_click: Cell::new((0, usize::MAX)),
            keep: Cell::new(RECT::default()),
        }))
    });

    // The system panel is made last, so the adapters keep the order: 0 panel,
    // 1 app list, 2 menu, 3 hidden icons, 4 system panel.
    let hwnd = match create_window(
        w!("PlasmaSystemWindow"),
        w!("Plasma System"),
        Some(system_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("system panel: could not create the window: {e}");
            return;
        }
    };
    let ui = match SystemPopup::new() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("system panel: could not create the UI: {e}");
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
        6 => show_settings(),
        7 => open_page("ms-settings:printers"),
        8 => open_page("ms-settings:"),
        // The bar's own window closes, and its cleanup puts the taskbar back.
        9 => {
            hide_system();
            crate::shut_down();
        }
        _ => hide_system(),
    });
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, 4, TIMER_SYSTEM) else {
        eprintln!("system panel: Slint did not create a window");
        return;
    };
    SYSTEM.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(SystemPanel {
            surface,
            _ui: ui,
            outside: Cell::new(0),
            keep: Cell::new(RECT::default()),
        }))
    });

    // The overflow list of the task module is made last, so the adapters keep
    // the order: 0 panel, 1 app list, 2 menu, 3 hidden icons, 4 system panel,
    // 5 task overflow.
    let hwnd = match create_window(
        w!("PlasmaTasksWindow"),
        w!("Plasma Tasks"),
        Some(tasks_wnd_proc),
        true,
    ) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("task overflow: could not create the window: {e}");
            return;
        }
    };
    let ui = match TasksPopup::new() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("task overflow: could not create the UI: {e}");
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
    let Some(surface) = Surface::new(hwnd, 5, TIMER_TASKS) else {
        eprintln!("task overflow: Slint did not create a window");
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
    // and the user can move it. It is made last, so it gets adapter 6.
    let hwnd = match create_settings_window() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("settings: could not create the window: {e}");
            return;
        }
    };
    let ui = match SettingsWindow::new() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("settings: could not create the UI: {e}");
            return;
        }
    };
    let values = ui.global::<SettingsState>();
    values.on_step(|key, delta| step_option(&key, delta));
    values.on_choose(|key, value| choose_option(&key, value));
    values.on_pick_color(|key| pick_color(&key));
    values.on_restore(restore_defaults);
    let _ = ui.show();
    let Some(surface) = Surface::new(hwnd, 6, TIMER_SETTINGS) else {
        eprintln!("settings: Slint did not create a window");
        return;
    };
    SETTINGS.with(|slot| *slot.borrow_mut() = Some(Rc::new(Settings { surface, ui })));

    // The menus follow the bar's colours from the first frame.
    refresh_theme();
}

/// Give every window of the bar the bar's own background, text colour and font.
/// Called when the config loads and whenever it changes, so a change in the
/// settings window reaches the menus at once.
pub fn refresh_theme() {
    let cfg = crate::current_config();
    let (r, g, b) = crate::config::parse_color(&cfg.panel.background).unwrap_or((0x25, 0x2A, 0x30));
    let (tr, tg, tb) = crate::config::parse_color(&cfg.panel.text_color).unwrap_or((255, 255, 255));
    let background = slint::Color::from_rgb_u8(r, g, b);
    let text = slint::Color::from_rgb_u8(tr, tg, tb);
    let hover = slint::Color::from_argb_u8(0x28, tr, tg, tb);
    let dim = slint::Color::from_argb_u8(0xB0, tr, tg, tb);
    let faint = slint::Color::from_argb_u8(0x20, tr, tg, tb);
    let font: slint::SharedString = cfg.panel.font.clone().into();

    // Each window has its own copy of a Slint global, so each one is set.
    macro_rules! apply {
        ($ui:expr) => {{
            let t = $ui.global::<PopupTheme>();
            t.set_background(background);
            t.set_text(text);
            t.set_hover(hover);
            t.set_dim(dim);
            t.set_faint(faint);
            t.set_font(font.clone());
        }};
    }
    if let Some(p) = current() {
        apply!(p.ui);
    }
    if let Some(m) = current_menu() {
        apply!(m.ui);
    }
    if let Some(t) = current_tray() {
        apply!(t.ui);
    }
    if let Some(s) = current_system() {
        apply!(s._ui);
    }
    if let Some(t) = current_tasks() {
        apply!(t.ui);
    }
    if let Some(s) = current_settings() {
        apply!(s.ui);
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
            lpszClassName: w!("PlasmaSettingsWindow"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // The gear the bar shows, so the window is easy to tell apart.
            hIcon: gear_icon(32).unwrap_or_default(),
            hIconSm: gear_icon(16).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            SETTINGS_EX_STYLE,
            w!("PlasmaSettingsWindow"),
            w!("Plasma Panel Settings"),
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
/// GDI draws the glyph in blue on black; each pixel's brightness becomes its
/// alpha, so the icon has clean edges and no background.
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
        // A COLORREF is 0x00BBGGRR: the bar's accent blue, #3DAEE9.
        SetTextColor(mem, COLORREF(0x00E9AE3D));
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
    // One panel at a time.
    hide();
    hide_menu();
    hide_tray();
    hide_system();
    hide_tasks();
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
    (
        x.clamp(mon.left, (mon.right - w).max(mon.left)),
        y.clamp(mon.top, (mon.bottom - h).max(mon.top)),
    )
}

/// Close the settings window. It stays alive, so it opens at once next time.
pub fn hide_settings() {
    if let Some(s) = current_settings() {
        s.surface.hide();
    }
}

/// Put the values of the config file into the window. The file is read again,
/// so the window shows what the bar will show, clamped values included.
fn push_values() {
    let Some(s) = current_settings() else {
        return;
    };
    let cfg = Config::load(&config_path()).unwrap_or_else(|_| crate::current_config());
    let p = &cfg.panel;
    let g = s.ui.global::<SettingsState>();
    g.set_edge(match p.edge {
        Edge::Top => 0,
        Edge::Bottom => 1,
        Edge::Left => 2,
        Edge::Right => 3,
    });
    g.set_dock(p.mode == Mode::Dock);
    g.set_thickness(p.thickness);
    g.set_dock_length(p.dock_length);
    g.set_dock_max_length(p.dock_max_length);
    g.set_dock_margin(p.dock_margin);
    g.set_padding(p.padding);
    g.set_spacing(p.spacing);
    let (r, gr, b) = crate::config::parse_color(&p.background).unwrap_or((0x25, 0x2A, 0x30));
    g.set_background(slint::Color::from_rgb_u8(r, gr, b));
    let (tr, tg, tb) = crate::config::parse_color(&p.text_color).unwrap_or((255, 255, 255));
    g.set_text(slint::Color::from_rgb_u8(tr, tg, tb));
    g.set_font(match p.font.as_str() {
        "Arial" => 1,
        "Tahoma" => 2,
        "Verdana" => 3,
        _ => 0,
    });
    g.set_taskbar(match p.hide_native_taskbar {
        TaskbarMode::Off => 0,
        TaskbarMode::Autohide => 1,
        TaskbarMode::Full => 2,
    });
    // The window's own colours follow the bar too.
    refresh_theme();
}

/// Save one `[panel]` value, then show the values the file now holds.
fn write_panel_option(key: &str, value: &str) {
    let path = config_path();
    if let Err(e) = crate::config::set_value(&path, "panel", key, value) {
        eprintln!("settings: could not save {key}: {e}");
        return;
    }
    push_values();
}

/// A number went up or down. The limits are the ones the bar clamps to.
fn step_option(key: &str, delta: i32) {
    let cfg = crate::current_config();
    let p = &cfg.panel;
    // The shortest length that still shows the bar's own modules.
    let least = cfg.least_dock_length();
    let (value, min, max) = match key {
        "thickness" => (
            p.thickness,
            crate::config::THICKNESS_MIN,
            crate::config::THICKNESS_MAX,
        ),
        // The smallest length cannot go below the modules, and cannot pass the
        // largest length.
        "dock_length" => (
            p.dock_length,
            least,
            if p.dock_max_length > 0 {
                p.dock_max_length
            } else {
                10_000
            },
        ),
        // 0 is "no limit", the largest size there is: it cannot go down.
        "dock_max_length" if p.dock_max_length == 0 && delta < 0 => return,
        // The largest length never goes below the smallest one.
        "dock_max_length" => (p.dock_max_length, p.dock_length, 10_000),
        "dock_margin" => (p.dock_margin, 0, 200),
        "padding" => (p.padding, 0, 200),
        "spacing" => (p.spacing, 0, 200),
        _ => return,
    };
    let next = (value + delta).clamp(min, max);
    if next != value {
        write_panel_option(key, &next.to_string());
    }
}

/// A choice was picked: write the key and the word the config file uses.
fn choose_option(key: &str, value: i32) {
    let (name, text) = match (key, value) {
        ("edge", 0) => ("edge", "\"top\""),
        ("edge", 1) => ("edge", "\"bottom\""),
        ("edge", 2) => ("edge", "\"left\""),
        ("edge", 3) => ("edge", "\"right\""),
        ("mode", 0) => ("mode", "\"full\""),
        ("mode", 1) => ("mode", "\"dock\""),
        // The row says "Windows taskbar"; the config key is longer.
        ("taskbar", 0) => ("hide_native_taskbar", "\"off\""),
        ("taskbar", 1) => ("hide_native_taskbar", "\"autohide\""),
        ("taskbar", 2) => ("hide_native_taskbar", "\"full\""),
        ("font", 0) => ("font", "\"Segoe UI\""),
        ("font", 1) => ("font", "\"Arial\""),
        ("font", 2) => ("font", "\"Tahoma\""),
        ("font", 3) => ("font", "\"Verdana\""),
        _ => return,
    };
    write_panel_option(name, text);
}

/// Every panel option back to the value of the default config file. The other
/// sections of the file (pinned apps, the task order) stay as they are.
fn restore_defaults() {
    // The values of the default config file, not the bare struct: the taskbar
    // mode differs (the file hides the native taskbar).
    let d = crate::config::Config::builtin().panel;
    let edge = match d.edge {
        Edge::Top => "\"top\"",
        Edge::Bottom => "\"bottom\"",
        Edge::Left => "\"left\"",
        Edge::Right => "\"right\"",
    };
    let mode = match d.mode {
        Mode::Full => "\"full\"",
        Mode::Dock => "\"dock\"",
    };
    let taskbar = match d.hide_native_taskbar {
        TaskbarMode::Off => "\"off\"",
        TaskbarMode::Autohide => "\"autohide\"",
        TaskbarMode::Full => "\"full\"",
    };
    let writes: [(&str, String); 12] = [
        ("edge", edge.to_string()),
        ("mode", mode.to_string()),
        ("thickness", d.thickness.to_string()),
        ("dock_length", d.dock_length.to_string()),
        ("dock_max_length", d.dock_max_length.to_string()),
        ("dock_margin", d.dock_margin.to_string()),
        ("padding", d.padding.to_string()),
        ("spacing", d.spacing.to_string()),
        ("background", format!("\"{}\"", d.background)),
        ("text_color", format!("\"{}\"", d.text_color)),
        ("font", format!("\"{}\"", d.font)),
        ("hide_native_taskbar", taskbar.to_string()),
    ];
    let path = config_path();
    for (key, value) in writes {
        if let Err(e) = crate::config::set_value(&path, "panel", key, &value) {
            eprintln!("settings: could not save {key}: {e}");
            return;
        }
    }
    push_values();
}

/// A colour from Windows' own colour picker, for the background or for the
/// text.
fn pick_color(key: &str) {
    let Some(s) = current_settings() else {
        return;
    };
    let cfg = crate::current_config();
    let current = match key {
        "background" => &cfg.panel.background,
        "text_color" => &cfg.panel.text_color,
        _ => return,
    };
    let (r, g, b) = crate::config::parse_color(current).unwrap_or((255, 255, 255));
    let mut custom = [COLORREF(0); 16];
    let mut cc = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: s.surface.hwnd,
        // A COLORREF is 0x00BBGGRR.
        rgbResult: COLORREF(((b as u32) << 16) | ((g as u32) << 8) | r as u32),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    if !unsafe { ChooseColorW(&mut cc).as_bool() } {
        return;
    }
    let picked = cc.rgbResult.0;
    let text = format!(
        "\"#{:02X}{:02X}{:02X}\"",
        picked & 0xFF,
        (picked >> 8) & 0xFF,
        (picked >> 16) & 0xFF
    );
    write_panel_option(key, &text);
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
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ------------------------------------------------------------ system panel ---

/// Open a Windows settings page. The shell owns those pages, so the bar only
/// asks for one; it does not draw them itself.
fn open_page(uri: &str) {
    hide_system();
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
    if let Err(e) = crate::power::run(action) {
        eprintln!("power: {e}");
    }
}

/// Show the system panel next to the gear, which starts at `anchor` device
/// pixels along the bar and is `length` pixels long.
pub fn show_system(anchor: i32, length: i32, dpi: i32) {
    let Some(s) = current_system() else {
        return;
    };
    // One panel at a time.
    hide();
    hide_menu();
    hide_tray();
    hide_tasks();
    let scale = dpi.max(96) as f32 / 96.0;
    let w = (SYSTEM_W as f32 * scale).round() as i32;
    let h = ((SYSTEM_PAD * 2 + SYSTEM_ROWS * SYSTEM_ROW) as f32 * scale).round() as i32;
    s.surface.resize(w, h, s.surface.dpi());
    s.outside.set(0);
    s.keep.set(keep_rect(anchor, length, dpi));
    let (x, y) = place(anchor, w, h);
    s.surface.show_at(x, y, w, h);
    unsafe {
        SetTimer(s.surface.hwnd, TIMER_SYSTEM_POLL, MENU_POLL_MS, None);
    }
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
    // One panel at a time.
    hide_system();
    hide_menu();
    hide_tray();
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
    if items.is_empty() {
        return;
    }
    hide_tasks();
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

/// Show the list at `width` x `height` device pixels, next to the launcher
/// button at `anchor` (device pixels along the bar's main axis).
pub fn show(anchor: i32, width: i32, height: i32) {
    let Some(p) = current() else {
        return;
    };
    // Remember who had focus, so it can get it back when the list closes.
    let foreground = unsafe { GetForegroundWindow() };
    if foreground != p.surface.hwnd {
        p.previous.set(foreground.0 as isize);
    }
    p.surface.resize(width, height, p.surface.dpi());
    let (x, y) = place(anchor, width, height);
    p.surface.show_at(x, y, width, height);
    p.surface.pump();
}

/// Show a right-click menu at the cursor, `width` x `height` device pixels.
/// It opens upward, away from the bar, in a window of its own.
pub fn show_menu(entries: Vec<MenuEntry>, width: i32, height: i32) {
    let Some(m) = current_menu() else {
        return;
    };
    m.ui.set_menu(slint::ModelRc::new(slint::VecModel::from(entries)));
    m.surface.resize(width, height, m.surface.dpi());
    m.outside.set(0);
    let (x, y) = menu_place(width, height);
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
pub fn set_items(pinned: Vec<AppItem>, apps: slint::ModelRc<AppItem>) {
    if let Some(p) = current() {
        p.ui.set_pinned(slint::ModelRc::new(slint::VecModel::from(pinned)));
        p.ui.set_apps(apps);
    }
}

/// Is the list waiting for a new category name?
pub fn naming() -> bool {
    match current() {
        Some(p) => p.ui.get_naming(),
        None => false,
    }
}

/// Repaint after the list data changed from outside (icons arriving).
pub fn refresh() {
    if let Some(p) = current() {
        p.surface.pump();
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
    /// The Slint surface for the window just created, at `adapter` (its index
    /// in creation order).
    fn new(hwnd: HWND, adapter: usize, timer: usize) -> Option<Surface> {
        let window = crate::host::adapter(adapter)?;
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
        slint::platform::update_timers_and_animations();
        self.render_if_needed();
        self.schedule_wakeup();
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
            let (w, h) = self.size.get();
            let dib = self.dib.borrow();
            if w > 0 && h > 0 && dib.len() == (w as usize) * (h as usize) {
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
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    fn logical(&self, x: i32, y: i32) -> LogicalPosition {
        let s = self.dpi() as f32 / 96.0;
        LogicalPosition::new(x as f32 / s, y as f32 / s)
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

#[cfg(test)]
mod tests {
    use super::*;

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
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut track);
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
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_pos(lparam);
            match tray_hit(&t, x, y) {
                Some(index) => {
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
