//! Show Desktop button: a click hides every app window, and a second click
//! brings them back, like the corner of the Windows taskbar.

use std::ffi::c_void;
use std::sync::Mutex;

use slint::ComponentHandle;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{IShellDispatch4, Shell};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, ShowWindowAsync, GWL_EXSTYLE,
    GW_OWNER, SW_MINIMIZE, SW_RESTORE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::Module;
use crate::config::{BarCfg, ShowDesktopIcon};
use crate::ui::{PanelWindow, ShowDesktopState};

/// Width of the click target when the icon is None, in logical pixels: a thin
/// strip at the end of the bar, like the Windows 7 Show Desktop button.
const THIN: i32 = 12;

/// The windows this button hid, so the next click shows them again.
static HIDDEN: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// Hide every app window, or bring back the windows this button hid before.
pub fn toggle_desktop() {
    // The windows this button hid. Drop the ones that are gone or that the
    // user already brought back, then show the rest.
    let restore: Vec<isize> = {
        let mut hidden = HIDDEN.lock().unwrap_or_else(|e| e.into_inner());
        let alive: Vec<isize> = hidden
            .iter()
            .copied()
            .filter(|&raw| unsafe {
                let hwnd = HWND(raw as *mut c_void);
                IsWindow(hwnd).as_bool() && IsIconic(hwnd).as_bool()
            })
            .collect();
        hidden.clear();
        alive
    };
    if !restore.is_empty() {
        // The list is in z-order, top to bottom. Restore it the other way, so
        // each window ends up above the one that was below it, as before.
        for raw in restore.into_iter().rev() {
            unsafe {
                let _ = ShowWindowAsync(HWND(raw as *mut c_void), SW_RESTORE);
            }
        }
        return;
    }

    let mut found: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(hide_proc),
            LPARAM(&mut found as *mut Vec<isize> as isize),
        );
    }
    if found.is_empty() {
        // No window to hide. Windows may still hold windows that Windows+D hid
        // earlier: let the shell bring them back.
        toggle_with_shell();
        return;
    }
    for &raw in &found {
        unsafe {
            let _ = ShowWindowAsync(HWND(raw as *mut c_void), SW_MINIMIZE);
        }
    }
    *HIDDEN.lock().unwrap_or_else(|e| e.into_inner()) = found;
}

/// Last resort: ask the shell, the same call Windows+D makes.
fn toggle_with_shell() {
    unsafe {
        match CoCreateInstance::<_, IShellDispatch4>(&Shell, None, CLSCTX_ALL) {
            Ok(shell) => {
                if let Err(e) = shell.ToggleDesktop() {
                    crate::warn!("showdesktop: could not toggle the desktop: {e}");
                }
            }
            Err(e) => crate::warn!("showdesktop: could not reach the shell: {e}"),
        }
    }
}

unsafe extern "system" fn hide_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<isize>);
    if is_app_window(hwnd) {
        list.push(hwnd.0 as isize);
    }
    BOOL(1)
}

/// A normal, visible program window: not the desktop, the taskbar, a tool
/// window, or a window of this program.
fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if hwnd.0.is_null() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let app_window = ex & WS_EX_APPWINDOW.0 != 0;
        let tool_window = ex & WS_EX_TOOLWINDOW.0 != 0;
        let no_activate = ex & WS_EX_NOACTIVATE.0 != 0;
        let has_owner = matches!(GetWindow(hwnd, GW_OWNER), Ok(o) if !o.0.is_null());
        if !app_window && (tool_window || no_activate || has_owner) {
            return false;
        }
        if GetWindowTextLengthW(hwnd) == 0 {
            return false;
        }
        // Cloaked = hidden by the shell (other virtual desktop, suspended
        // UWP app, ...). It is not on screen, so there is nothing to hide.
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return false;
        }
        !matches!(
            class_name(hwnd).as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "OfficiumseraPanelWindow"
        )
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

pub struct ShowDesktopModule {
    icon: ShowDesktopIcon,
    /// Where the host placed the button, in device pixels along the bar.
    offset: i32,
    length: i32,
}

impl ShowDesktopModule {
    pub fn new() -> Self {
        ShowDesktopModule {
            icon: ShowDesktopIcon::default(),
            offset: 0,
            length: 0,
        }
    }
}

impl Default for ShowDesktopModule {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for ShowDesktopModule {
    fn kind(&self) -> &'static str {
        "showdesktop"
    }

    fn configure(&mut self, cfg: &BarCfg) {
        self.icon = cfg.showdesktop.icon;
    }

    fn preferred_size(&self, dpi: i32) -> Option<crate::layout::Size> {
        // With no icon the cell is a thin strip, as on the Windows 7 taskbar.
        // With a picture it keeps the size the bar gave it.
        if self.icon == ShowDesktopIcon::None {
            Some(crate::layout::Size::Fixed((THIN * dpi / 96).max(4)))
        } else {
            None
        }
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset = offset;
        self.length = length;
    }

    fn pointer(&mut self, x: i32, y: i32) {
        if self.length <= 0 {
            return;
        }
        let cfg = crate::current_bar();
        let horizontal = cfg.panel.edge.is_horizontal();
        let along = if horizontal { x } else { y };
        if along < self.offset || along >= self.offset + self.length {
            return;
        }
        let dpi = unsafe { GetDpiForWindow(crate::host::panel_hwnd()) } as i32;
        let scale = dpi.max(96) as f32 / 96.0;
        let inset = if cfg.panel.classic { 1.0 } else { 4.0 };
        let thick = (cfg.panel.thickness as f32 - 2.0 * inset).max(0.0);
        let (px, py, pw, ph) = if horizontal {
            (
                self.offset as f32 / scale,
                inset,
                self.length as f32 / scale,
                thick,
            )
        } else {
            (
                inset,
                self.offset as f32 / scale,
                thick,
                self.length as f32 / scale,
            )
        };
        let (sx, sy) =
            crate::host::to_screen((px * scale).round() as i32, (py * scale).round() as i32);
        let item = crate::tooltip::Item {
            x: sx,
            y: sy,
            width: (pw * scale).round() as i32,
            height: (ph * scale).round() as i32,
        };
        crate::tooltip::show("Show Desktop", item);
    }

    fn start(&mut self, ui: &PanelWindow) {
        ui.global::<ShowDesktopState>().on_toggle(toggle_desktop);
        ui.global::<ShowDesktopState>()
            .on_context(|| crate::menu::show_module("showdesktop"));
    }
}
