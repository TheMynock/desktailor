//! Applies the skin's caption height / border width as the *system* non-client
//! metrics while the host runs, so Windows itself lays out caption, menu bar
//! and borders consistently. Session-only (never written to the registry),
//! restored on exit, and a backup file lets `--restore` undo a crashed run.

use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;

use crate::gfx::unit;
use crate::skin::Skin;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    RedrawWindow, RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetSystemMetricsForDpi, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
    DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// SystemParametersInfo is not DPI aware. A DPI-unaware thread and a
/// per-monitor aware thread get and set different numbers, so a backup saved
/// from one thread made every system font and title bar 25% larger when the
/// other thread restored it after a reboot. Do every read and write in the
/// same context: system DPI, values in physical pixels.
struct SystemAware(DPI_AWARENESS_CONTEXT);

impl SystemAware {
    unsafe fn new() -> Self {
        SystemAware(SetThreadDpiAwarenessContext(
            DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
        ))
    }
}

impl Drop for SystemAware {
    fn drop(&mut self) {
        unsafe {
            if !self.0 .0.is_null() {
                let _ = SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
    let v = &mut *(lp.0 as *mut Vec<isize>);
    v.push(hwnd.0 as isize);
    true.into()
}

unsafe fn class_of(hwnd: HWND) -> String {
    let mut name = [0u16; 256];
    let n = GetClassNameW(hwnd, &mut name).max(0) as usize;
    if n == 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&name[..n.min(name.len())])
    }
}

fn is_console_class(class: &str) -> bool {
    class.eq_ignore_ascii_case("CASCADIA_HOSTING_WINDOW_CLASS")
        || class.eq_ignore_ascii_case("ConsoleWindowClass")
}

/// Windows recalculates most frames when the metrics change, but apps that cache
/// their frame layout (Directory Opus...) keep stale geometry. Ask every
/// captioned/sizable top-level window to recompute its frame. Console windows
/// are left to `settle_console_frames`.
pub unsafe fn refresh_all_frames() {
    let mut list: Vec<isize> = Vec::new();
    let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<isize> as isize));
    let me = GetCurrentProcessId();
    for k in list {
        let hwnd = HWND(k as *mut c_void);
        if !IsWindowVisible(hwnd).as_bool() {
            continue;
        }
        if is_console_class(&class_of(hwnd)) {
            continue;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if style & (WS_CAPTION.0 | WS_THICKFRAME.0) == 0 {
            continue;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == me {
            continue;
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE
                | SWP_NOSIZE
                | SWP_NOZORDER
                | SWP_NOACTIVATE
                | SWP_FRAMECHANGED
                | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Windows Terminal and the classic console host keep their own frame layout.
/// After the system frame sizes change, they can keep a transparent gap beside
/// the text until the window is resized once. Move each console window by one
/// pixel and back, so it calculates its layout again.
unsafe fn settle_console_frames() {
    let mut list: Vec<isize> = Vec::new();
    let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<isize> as isize));
    let me = GetCurrentProcessId();
    for k in list {
        let hwnd = HWND(k as *mut c_void);
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || IsHungAppWindow(hwnd).as_bool()
        {
            continue;
        }
        if !is_console_class(&class_of(hwnd)) {
            continue;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == me {
            continue;
        }
        if IsZoomed(hwnd).as_bool() {
            let _ = RedrawWindow(
                hwnd,
                None,
                None,
                RDW_FRAME | RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
            );
            continue;
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            continue;
        }
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if w < 80 || h < 50 {
            continue;
        }
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        let _ = SetWindowPos(hwnd, None, 0, 0, w + 1, h, flags);
        let _ = SetWindowPos(hwnd, None, 0, 0, w, h, flags);
    }
}

unsafe fn send_if_changed(m: &NONCLIENTMETRICSW, last: &mut Option<(i32, i32, i32)>) -> bool {
    let key = (m.iBorderWidth, m.iCaptionHeight, m.iPaddedBorderWidth);
    if *last == Some(key) {
        return true;
    }
    if set(m) {
        *last = Some(key);
        true
    } else {
        false
    }
}

fn backup_path() -> PathBuf {
    std::env::temp_dir().join("officiumsera_titlebar_metrics.bak")
}

const BACKUP_MAGIC: &[u8; 8] = b"OSMv2\0\0\0";

unsafe fn get() -> Option<NONCLIENTMETRICSW> {
    let _ctx = SystemAware::new();
    let mut m = NONCLIENTMETRICSW::default();
    m.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
    SystemParametersInfoW(
        SPI_GETNONCLIENTMETRICS,
        m.cbSize,
        Some(&mut m as *mut _ as *mut c_void),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    )
    .ok()?;
    Some(m)
}

/// No SPIF_UPDATEINIFILE: the change lasts for this login session only.
unsafe fn set(m: &NONCLIENTMETRICSW) -> bool {
    let _ctx = SystemAware::new();
    let mut m = *m;
    SystemParametersInfoW(
        SPI_SETNONCLIENTMETRICS,
        m.cbSize,
        Some(&mut m as *mut _ as *mut c_void),
        SPIF_SENDCHANGE,
    )
    .is_ok()
}

fn write_backup(m: &NONCLIENTMETRICSW) {
    let bytes = unsafe {
        std::slice::from_raw_parts(m as *const _ as *const u8, size_of::<NONCLIENTMETRICSW>())
    };
    let mut data = Vec::with_capacity(BACKUP_MAGIC.len() + bytes.len());
    data.extend_from_slice(BACKUP_MAGIC);
    data.extend_from_slice(bytes);
    let _ = std::fs::write(backup_path(), data);
}

/// If a previous run died without restoring, put the saved metrics back.
pub unsafe fn restore_backup() -> bool {
    let Ok(bytes) = std::fs::read(backup_path()) else {
        return false;
    };
    if bytes.len() != BACKUP_MAGIC.len() + size_of::<NONCLIENTMETRICSW>()
        || &bytes[..BACKUP_MAGIC.len()] != BACKUP_MAGIC
    {
        // A file from an older build can hold the wrong, DPI-scaled numbers.
        let _ = std::fs::remove_file(backup_path());
        return false;
    }
    let m: NONCLIENTMETRICSW =
        std::ptr::read_unaligned(bytes[BACKUP_MAGIC.len()..].as_ptr() as *const NONCLIENTMETRICSW);
    let ok = set(&m);
    let _ = std::fs::remove_file(backup_path());
    refresh_all_frames();
    settle_console_frames();
    ok
}

pub struct Metrics {
    original: NONCLIENTMETRICSW,
}

impl Metrics {
    pub unsafe fn new() -> Option<Metrics> {
        restore_backup(); // leftover from a crashed run, if any
        let original = get()?;
        write_backup(&original);
        Some(Metrics { original })
    }

    /// Sets the metrics, then reads back what Windows actually produced and
    /// corrects for the difference. Values that don't respond (e.g. the caption
    /// has a minimum height derived from the caption font) are not chased.
    pub unsafe fn apply(&self, skin: &dyn Skin) {
        let _ctx = SystemAware::new();
        let dpi = GetDpiForSystem();
        let scale = dpi as f32 / 96.0;
        let u = unit(scale);
        // Target values in pixels at the system DPI. (A frame thinner than ~3px is
        // nearly impossible to grab for resizing.)
        let want_frame = skin.border(scale).max(3 * u);
        let want_cap = skin.caption(scale);

        let mut m = self.original;
        m.iPaddedBorderWidth = 0;
        m.iBorderWidth = (want_frame - 3).max(0); // first guess: frame = iBorderWidth + 3
        m.iCaptionHeight = (want_cap - 1).max(8); // first guess: caption = iCaptionHeight + 1
        let (guess_b, guess_c) = (m.iBorderWidth, m.iCaptionHeight);

        let (mut prev_f, mut prev_c) = (-1, -1);
        let (mut f_ok, mut c_ok) = (true, true);
        let mut last: Option<(i32, i32, i32)> = None;
        for round in 0..3 {
            if !send_if_changed(&m, &mut last) {
                println!("couldn't set system metrics");
                return;
            }
            let frame = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            let cap = GetSystemMetricsForDpi(SM_CYCAPTION, dpi);
            println!(
                "metrics round {round}: frame {frame} (want {want_frame}), caption {cap} (want {want_cap}) [iBorderWidth={}, iCaptionHeight={}]",
                m.iBorderWidth, m.iCaptionHeight
            );
            let (df, dc) = (want_frame - frame, want_cap - cap);
            if (df == 0 || !f_ok) && (dc == 0 || !c_ok) {
                break;
            }
            if round > 0 {
                if frame == prev_f && df != 0 {
                    f_ok = false;
                    m.iBorderWidth = guess_b;
                }
                if cap == prev_c && dc != 0 {
                    c_ok = false;
                    m.iCaptionHeight = guess_c;
                }
            }
            prev_f = frame;
            prev_c = cap;
            if f_ok {
                m.iBorderWidth = (m.iBorderWidth + df).max(0);
            }
            if c_ok {
                m.iCaptionHeight = (m.iCaptionHeight + dc).max(8);
            }
        }
        let _ = send_if_changed(&m, &mut last); // final state
        refresh_all_frames();
        settle_console_frames();
    }

    pub unsafe fn restore(&self) {
        let _ctx = SystemAware::new();
        let _ = set(&self.original);
        let _ = std::fs::remove_file(backup_path());
        refresh_all_frames();
        settle_console_frames();
    }
}
