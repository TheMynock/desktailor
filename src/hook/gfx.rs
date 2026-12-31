//! Tiny GDI drawing layer. Skins draw into a 32-bit DIB through `Canvas`.
//! GDI doesn't write alpha, so the overlay fixes alpha afterwards
//! (opaque outside the client rect, fully transparent inside it).

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;

/// One "design pixel" at the given scale (1 at 100%, 2 at 200%, ...).
pub fn unit(scale: f32) -> i32 {
    (scale.round() as i32).max(1)
}

/// Proportional scaling: `n` design pixels at the given DPI scale.
pub fn px(n: i32, scale: f32) -> i32 {
    (((n as f32) * scale).round() as i32).max(1)
}

/// The inset of one side of a rounded corner at row `y` of a shape `h` high,
/// with `top` and `bottom` corner radii on that side. The window region and
/// the painted border use this, so they follow the same curve.
pub fn corner_inset(y: i32, h: i32, top: i32, bottom: i32) -> i32 {
    if h <= 0 {
        return 0;
    }
    let (rad, dy) = if top > 0 && y < top {
        (top, top - 1 - y)
    } else if bottom > 0 && y >= h - bottom {
        (bottom, y - (h - bottom))
    } else {
        return 0;
    };
    if dy > 0 {
        let d = (rad * rad - dy * dy).max(0) as f32;
        rad - d.sqrt().floor() as i32
    } else {
        0
    }
}

pub fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

/// 0xRRGGBB -> GDI COLORREF (0x00BBGGRR)
pub fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}

/// Mix two 0xRRGGBB colours: 0.0 is `a`, 1.0 is `b`.
pub fn mix(a: u32, b: u32, k: f32) -> u32 {
    let k = k.clamp(0.0, 1.0);
    let ch = |shift: u32| -> u32 {
        let x = (a >> shift) & 0xFF;
        let y = (b >> shift) & 0xFF;
        let v = (x as f32 + (y as f32 - x as f32) * k)
            .round()
            .clamp(0.0, 255.0) as u32;
        v << shift
    };
    ch(16) | ch(8) | ch(0)
}

pub struct Dib {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    pub bits: *mut u32,
    pub w: i32,
    pub h: i32,
}

impl Dib {
    pub unsafe fn new(w: i32, h: i32) -> Option<Dib> {
        if w <= 0 || h <= 0 {
            return None;
        }
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = 0; // BI_RGB
        let mut bits: *mut c_void = null_mut();
        let bmp = match CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(_) => {
                let _ = DeleteDC(dc);
                return None;
            }
        };
        let old = SelectObject(dc, HGDIOBJ(bmp.0));
        Some(Dib {
            dc,
            bmp,
            old,
            bits: bits as *mut u32,
            w,
            h,
        })
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.bmp.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

pub struct Font(HFONT);
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.0 .0));
        }
    }
}

pub struct Canvas {
    pub dc: HDC,
    pub scale: f32,
}

impl Canvas {
    pub fn u(&self) -> i32 {
        unit(self.scale)
    }
    pub fn sc(&self, n: i32) -> i32 {
        ((n as f32) * self.scale).round() as i32
    }

    pub fn fill(&self, r: RECT, rgb: u32) {
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        unsafe {
            SetDCBrushColor(self.dc, colorref(rgb));
            FillRect(self.dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
        }
    }

    /// Fill `r` with vertical colour stops, from top to bottom. A stop is a
    /// colour and its place from 0.0 (top) to 1.0 (bottom).
    pub fn gradient_v(&self, r: RECT, stops: &[(u32, f32)]) {
        if stops.is_empty() || r.right <= r.left || r.bottom <= r.top {
            return;
        }
        let h = r.bottom - r.top;
        for y in 0..h {
            let t = if h <= 1 {
                0.0
            } else {
                y as f32 / (h - 1) as f32
            };
            let mut i = 0;
            while i + 1 < stops.len() && t > stops[i + 1].1 {
                i += 1;
            }
            let (a, ta) = stops[i];
            let (b, tb) = if i + 1 < stops.len() {
                stops[i + 1]
            } else {
                (a, ta)
            };
            let span = tb - ta;
            let k = if span.abs() < 0.0001 {
                0.0
            } else {
                ((t - ta) / span).clamp(0.0, 1.0)
            };
            self.fill(rc(r.left, r.top + y, r.right, r.top + y + 1), mix(a, b, k));
        }
    }

    /// Fill `r` with horizontal colour stops, from left to right. A stop is a
    /// colour and its place from 0.0 (left) to 1.0 (right).
    pub fn gradient_h(&self, r: RECT, stops: &[(u32, f32)]) {
        if stops.is_empty() || r.right <= r.left || r.bottom <= r.top {
            return;
        }
        let w = r.right - r.left;
        for x in 0..w {
            let t = if w <= 1 {
                0.0
            } else {
                x as f32 / (w - 1) as f32
            };
            let mut i = 0;
            while i + 1 < stops.len() && t > stops[i + 1].1 {
                i += 1;
            }
            let (a, ta) = stops[i];
            let (b, tb) = if i + 1 < stops.len() {
                stops[i + 1]
            } else {
                (a, ta)
            };
            let span = tb - ta;
            let k = if span.abs() < 0.0001 {
                0.0
            } else {
                ((t - ta) / span).clamp(0.0, 1.0)
            };
            self.fill(
                rc(r.left + x, r.top, r.left + x + 1, r.bottom),
                mix(a, b, k),
            );
        }
    }

    /// A filled circle, for the round buttons of newer title bars.
    pub fn circle(&self, cx: i32, cy: i32, radius: i32, rgb: u32) {
        let r = radius.max(0);
        for dy in -r..=r {
            let half = ((r * r - dy * dy) as f32).sqrt().floor() as i32;
            self.fill(rc(cx - half, cy + dy, cx + half + 1, cy + dy + 1), rgb);
        }
    }

    /// A filled rectangle with rounded corners.
    pub fn round_rect(&self, r: RECT, radius: i32, rgb: u32) {
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        let rad = radius.min(w / 2).min(h / 2).max(0);
        if rad <= 0 {
            self.fill(r, rgb);
            return;
        }
        for y in 0..h {
            let dy = if y < rad {
                rad - 1 - y
            } else if y >= h - rad {
                y - (h - rad)
            } else {
                0
            };
            let inset = if dy > 0 {
                rad - ((rad * rad - dy * dy) as f32).sqrt().floor() as i32
            } else {
                0
            };
            self.fill(
                rc(r.left + inset, r.top + y, r.right - inset, r.top + y + 1),
                rgb,
            );
        }
    }

    /// Draw a window icon into `r`, scaled to fit. False when there is no icon.
    pub fn draw_icon(&self, hicon: isize, r: RECT) -> bool {
        if hicon == 0 || r.right <= r.left || r.bottom <= r.top {
            return false;
        }
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DrawIconEx(
                self.dc,
                r.left,
                r.top,
                windows::Win32::UI::WindowsAndMessaging::HICON(hicon as *mut c_void),
                r.right - r.left,
                r.bottom - r.top,
                0,
                None,
                windows::Win32::UI::WindowsAndMessaging::DI_NORMAL,
            );
        }
        true
    }

    /// A darker or lighter version of a colour: `k` above 0 adds white, below
    /// 0 adds black. `k` is -1.0 .. 1.0.
    pub fn shade(&self, rgb: u32, k: f32) -> u32 {
        let target = if k >= 0.0 { 0xFFFFFF } else { 0x000000 };
        mix(rgb, target, k.abs())
    }

    /// Hollow rectangle, `t` thick, drawn inside `r`.
    pub fn frame(&self, r: RECT, t: i32, rgb: u32) {
        self.fill(rc(r.left, r.top, r.right, r.top + t), rgb);
        self.fill(rc(r.left, r.bottom - t, r.right, r.bottom), rgb);
        self.fill(rc(r.left, r.top, r.left + t, r.bottom), rgb);
        self.fill(rc(r.right - t, r.top, r.right, r.bottom), rgb);
    }

    /// One bevel ring: top/left in `tl`, bottom/right in `br`.
    pub fn ring(&self, r: RECT, t: i32, tl: u32, br: u32) {
        self.fill(rc(r.left, r.top, r.right - t, r.top + t), tl);
        self.fill(rc(r.left, r.top, r.left + t, r.bottom - t), tl);
        self.fill(rc(r.left, r.bottom - t, r.right, r.bottom), br);
        self.fill(rc(r.right - t, r.top, r.right, r.bottom), br);
    }

    /// An X made of small squares along both diagonals.
    pub fn cross(&self, cx: i32, cy: i32, half: i32, t: i32, rgb: u32) {
        for i in -half..=half {
            self.fill(rc(cx + i, cy + i, cx + i + t, cy + i + t), rgb);
            self.fill(rc(cx + i, cy - i, cx + i + t, cy - i + t), rgb);
        }
    }

    fn make_font(&self, face: &str, px: i32, bold: bool, quality: u32) -> Font {
        unsafe {
            let name: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
            Font(CreateFontW(
                -px.max(1),
                0,
                0,
                0,
                if bold { 700 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                quality,
                0,
                PCWSTR(name.as_ptr()),
            ))
        }
    }

    /// Unknown face names fall back to GDI's default substitute.
    /// Crisp, non-antialiased text for the old bitmap-style skins.
    pub fn font(&self, face: &str, px: i32, bold: bool) -> Font {
        self.make_font(face, px, bold, NONANTIALIASED_QUALITY.0 as u32)
    }

    /// Smooth ClearType text for the newer skins, so small titles stay readable.
    pub fn font_smooth(&self, face: &str, px: i32, bold: bool) -> Font {
        self.make_font(face, px, bold, CLEARTYPE_QUALITY.0 as u32)
    }

    pub fn text(&self, f: &Font, mut r: RECT, s: &str, rgb: u32, flags: DRAW_TEXT_FORMAT) {
        let mut w: Vec<u16> = s.encode_utf16().collect();
        if w.is_empty() {
            return;
        }
        unsafe {
            let old = SelectObject(self.dc, HGDIOBJ(f.0 .0));
            SetBkMode(self.dc, TRANSPARENT);
            SetTextColor(self.dc, colorref(rgb));
            DrawTextW(self.dc, &mut w, &mut r, flags);
            SelectObject(self.dc, old);
        }
    }

    pub fn text_width(&self, f: &Font, s: &str) -> i32 {
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut size = SIZE::default();
        unsafe {
            let old = SelectObject(self.dc, HGDIOBJ(f.0 .0));
            let _ = GetTextExtentPoint32W(self.dc, &w, &mut size);
            SelectObject(self.dc, old);
        }
        size.cx
    }
}
