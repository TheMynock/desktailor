//! The small volume display: when the wheel changes the volume or the speaker
//! is muted, a panel shows the speaker, the percent and a bar for a moment. It
//! sits either beside the pointer and the bar, or in a chosen place on the
//! screen under the pointer. It uses the colors of the bar. It is a plain
//! topmost window, so it needs no Slint window, never takes focus and lets
//! clicks pass through.

use std::cell::{Cell, RefCell};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, DrawTextW,
    EndPaint, FillRect, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, SelectObject, SetBkMode,
    SetTextColor, SetWindowRgn, ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DRAW_TEXT_FORMAT, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::Edge;

/// Size of the panel, in logical pixels.
const WIDTH: i32 = 208;
const HEIGHT: i32 = 62;
const RADIUS: i32 = 10;
/// Space between the bar and the panel.
const GAP: i32 = 10;
/// Space kept from the edge of the screen.
const EDGE: i32 = 4;
/// Space kept from the edge of the part of the screen with no bar.
const FIXED_MARGIN: i32 = 16;
/// How long the panel stays up after the last change.
const SHOW_MS: u32 = 1500;
/// Timer that hides the panel, in the panel's own window.
const TIMER_HIDE: usize = 1;
/// The place of the display near the mouse, as a number.
const NEAR_MOUSE: i32 = 6;

struct Osd {
    window: HWND,
    percent: Cell<i32>,
    muted: Cell<bool>,
    /// The bar's background and text colors, as COLORREF.
    bg: Cell<u32>,
    text: Cell<u32>,
}

thread_local! {
    static OSD: RefCell<Option<Osd>> = const { RefCell::new(None) };
}

/// Show the volume display for the bar in use.
pub fn show() {
    show_for_bar(crate::active_bar());
}

/// Hide the volume display at once, for example when its option is turned off.
pub fn hide() {
    OSD.with(|slot| {
        if let Some(osd) = slot.borrow().as_ref() {
            unsafe {
                let _ = KillTimer(osd.window, TIMER_HIDE);
                let _ = ShowWindow(osd.window, SW_HIDE);
            }
        }
    });
}

/// Show the volume display with the colors of one bar, for example the bar
/// under the pointer.
pub fn show_for_bar(bar: usize) {
    let cfg = crate::config::file_config();
    if !cfg.volume.osd {
        return;
    }
    let place_index = crate::config::volume_osd_index(&cfg.volume.osd_position);
    let percent = crate::volume::percent().unwrap_or(0).clamp(0, 100);
    let muted = crate::volume::muted().unwrap_or(false);
    let (bg, text) = bar_colors(&cfg, bar);
    let (x, y, w, h, dpi) = place(bar, place_index);
    OSD.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = make_window().map(|window| Osd {
                window,
                percent: Cell::new(percent),
                muted: Cell::new(muted),
                bg: Cell::new(bg),
                text: Cell::new(text),
            });
        }
        let Some(osd) = slot.as_mut() else {
            return;
        };
        osd.percent.set(percent);
        osd.muted.set(muted);
        osd.bg.set(bg);
        osd.text.set(text);
        unsafe {
            let corner = scale(RADIUS * 2, dpi)
                .min(w.max(1))
                .min(h.max(1));
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, corner, corner);
            if SetWindowRgn(osd.window, rgn, BOOL(1)) == 0 {
                let _ = DeleteObject(HGDIOBJ(rgn.0));
            }
            let _ = SetWindowPos(
                osd.window,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(osd.window, None, BOOL(0));
            SetTimer(osd.window, TIMER_HIDE, SHOW_MS, None);
        }
    });
}

/// Scale a logical pixel count to a screen with `dpi`.
fn scale(v: i32, dpi: i32) -> i32 {
    ((v as f32 * dpi as f32 / 96.0).round() as i32).max(1)
}

/// The colors of one bar: its background and its text color, as COLORREF.
fn bar_colors(cfg: &crate::config::Config, bar: usize) -> (u32, u32) {
    let panel = cfg.bars.get(bar).map(|b| &b.panel);
    let background = panel.map(|p| p.background.as_str()).unwrap_or("");
    let text = panel.map(|p| p.text_color.as_str()).unwrap_or("");
    let bg = crate::config::parse_color(background).unwrap_or((0x20, 0x24, 0x29));
    let ink = crate::config::parse_color(text).unwrap_or((255, 255, 255));
    (colorref(bg), colorref(ink))
}

/// A color from red, green and blue as COLORREF (0x00BBGGRR).
fn colorref((r, g, b): (u8, u8, u8)) -> u32 {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Mix two COLORREF colors: `t` of `a` and the rest of `b`.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let part = |shift: u32| {
        let av = ((a >> shift) & 0xff) as f32;
        let bv = ((b >> shift) & 0xff) as f32;
        ((av * t + bv * (1.0 - t)).round() as u32 & 0xff) << shift
    };
    part(0) | part(8) | part(16)
}

/// Where the panel sits for bar `bar` at display place `place_index`, and its
/// size and DPI. A fixed place is on the screen under the pointer; near the
/// mouse is off the bar beside the pointer.
fn place(bar: usize, place_index: i32) -> (i32, i32, i32, i32, i32) {
    let rect = crate::bar_rect_at(bar);
    let edge = crate::bar_edge_at(bar);
    let hwnd = crate::bar_hwnd(bar);
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let w = scale(WIDTH, dpi);
    let h = scale(HEIGHT, dpi);
    let gap = scale(GAP, dpi);
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    // Keep the panel on the screen of the pointer.
    let mon = monitor_of(cursor);
    let keep = scale(EDGE, dpi);
    if place_index != NEAR_MOUSE {
        // A grid place on the screen under the pointer, clear of every bar.
        let free = crate::free_rect(mon);
        let margin = scale(FIXED_MARGIN, dpi);
        let left = free.left + margin;
        let right = free.right - w - margin;
        let top = free.top + margin;
        let bottom = free.bottom - h - margin;
        let middle = free.left + (free.right - free.left - w) / 2;
        let (x, y) = match place_index {
            0 => (left, top),
            1 => (middle, top),
            2 => (right, top),
            3 => (left, bottom),
            4 => (middle, bottom),
            _ => (right, bottom),
        };
        let x = x.clamp(mon.left + keep, (mon.right - w - keep).max(mon.left + keep));
        let y = y.clamp(mon.top + keep, (mon.bottom - h - keep).max(mon.top + keep));
        return (x, y, w, h, dpi);
    }
    // Near the mouse: off the bar, centred on the pointer along the bar.
    let (mut x, mut y) = match (rect, edge) {
        (Some(bar), Edge::Bottom) => (cursor.x - w / 2, bar.top - h - gap),
        (Some(bar), Edge::Top) => (cursor.x - w / 2, bar.bottom + gap),
        (Some(bar), Edge::Left) => (bar.right + gap, cursor.y - h / 2),
        (Some(bar), Edge::Right) => (bar.left - w - gap, cursor.y - h / 2),
        (None, _) => (cursor.x - w / 2, cursor.y - h - gap),
    };
    x = x.clamp(mon.left + keep, (mon.right - w - keep).max(mon.left + keep));
    y = y.clamp(mon.top + keep, (mon.bottom - h - keep).max(mon.top + keep));
    (x, y, w, h, dpi)
}

/// The screen that holds `point`.
fn monitor_of(point: POINT) -> RECT {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let screen = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(screen, &mut info).as_bool() {
            return info.rcMonitor;
        }
    }
    crate::monitor_rect()
}

/// Make the panel window, hidden. It is made once and reused.
fn make_window() -> Option<HWND> {
    unsafe {
        let hinstance = GetModuleHandleW(None).ok()?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(osd_proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: CreateSolidBrush(COLORREF(0)),
            lpszClassName: w!("OfficiumseraVolumeOsd"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            w!("OfficiumseraVolumeOsd"),
            w!(""),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            hinstance,
            None,
        )
        .ok()
    }
}

unsafe extern "system" fn osd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER if wparam.0 == TIMER_HIDE => {
            let _ = KillTimer(hwnd, TIMER_HIDE);
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Draw the panel: the speaker, the percent or "Muted", and the bar, in the
/// colors of the bar: its background behind its text color.
unsafe fn paint(hwnd: HWND) {
    let (percent, muted, bg, text) = OSD.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|osd| (osd.percent.get(), osd.muted.get(), osd.bg.get(), osd.text.get()))
            .unwrap_or((0, false, 0x0029_2420, 0x00ff_ffff))
    });
    let dim = mix(text, bg, 0.65);
    let track = mix(text, bg, 0.22);
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let s = |v: i32| scale(v, dpi);
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let bg_brush = CreateSolidBrush(COLORREF(bg));
    FillRect(hdc, &rc, bg_brush);
    let _ = DeleteObject(HGDIOBJ(bg_brush.0));

    // The speaker glyph, dim when the output is muted.
    let glyph = if muted { "\u{E74F}" } else { "\u{E767}" };
    let icon_rc = RECT {
        left: s(10),
        top: 0,
        right: s(62),
        bottom: rc.bottom,
    };
    draw_text(
        hdc,
        glyph,
        icon_rc,
        COLORREF(if muted { dim } else { text }),
        w!("Segoe MDL2 Assets"),
        s(26),
        400,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    // The percent, or "Muted".
    let label = if muted {
        "Muted".to_string()
    } else {
        format!("{percent}%")
    };
    let text_rc = RECT {
        left: s(66),
        top: s(8),
        right: rc.right - s(14),
        bottom: s(34),
    };
    draw_text(
        hdc,
        &label,
        text_rc,
        COLORREF(if muted { dim } else { text }),
        w!("Segoe UI"),
        s(17),
        600,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    // The track, then the filled part for the percent.
    let bar = RECT {
        left: s(66),
        top: s(40),
        right: rc.right - s(14),
        bottom: s(40) + s(6),
    };
    let track_brush = CreateSolidBrush(COLORREF(track));
    FillRect(hdc, &bar, track_brush);
    let _ = DeleteObject(HGDIOBJ(track_brush.0));
    let track_w = (bar.right - bar.left).max(1);
    let fill_w = track_w * percent.clamp(0, 100) / 100;
    if fill_w > 0 {
        let fill = RECT {
            left: bar.left,
            top: bar.top,
            right: bar.left + fill_w,
            bottom: bar.bottom,
        };
        let fill_brush = CreateSolidBrush(COLORREF(if muted { dim } else { text }));
        FillRect(hdc, &fill, fill_brush);
        let _ = DeleteObject(HGDIOBJ(fill_brush.0));
    }
    let _ = EndPaint(hwnd, &ps);
}

/// Draw one line of text in a font, inside `rc`.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_text(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &str,
    mut rc: RECT,
    color: COLORREF,
    family: PCWSTR,
    px: i32,
    weight: i32,
    flags: DRAW_TEXT_FORMAT,
) {
    let font = CreateFontW(
        -px,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET.0.into(),
        OUT_DEFAULT_PRECIS.0.into(),
        CLIP_DEFAULT_PRECIS.0.into(),
        ANTIALIASED_QUALITY.0.into(),
        DEFAULT_PITCH.0.into(),
        family,
    );
    let old = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, color);
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    DrawTextW(hdc, &mut wide, &mut rc, flags);
    SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
}
