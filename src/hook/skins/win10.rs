use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{px, rc, unit, Canvas};
use crate::skin::{title_icon, FrameInfo, Hit, Skin};

const WHITE: u32 = 0xFFFFFF;

struct Palette {
    face: u32,
    face_off: u32,
    border: u32,
    border_off: u32,
    divider: u32,
    divider_off: u32,
    text: u32,
    text_off: u32,
    glyph: u32,
    glyph_off: u32,
    glyph_disabled: u32,
    pressed: u32,
}

// The light Windows 10 caption: white, black text and dark glyphs.
const LIGHT: Palette = Palette {
    face: WHITE,
    face_off: 0xF7F7F7,
    border: 0x8A8A8A,
    border_off: 0xC8C8C8,
    divider: 0xE0E0E0,
    divider_off: 0xECECEC,
    text: 0x1A1A1A,
    text_off: 0x7A7A7A,
    glyph: 0x000000,
    glyph_off: 0x7A7A7A,
    glyph_disabled: 0xB8B8B8,
    pressed: 0xD8D8D8,
};

// The dark Windows 10 caption: charcoal, white text and pale glyphs.
const DARK: Palette = Palette {
    face: 0x202020,
    face_off: 0x2B2B2B,
    border: 0x4A4A4A,
    border_off: 0x3A3A3A,
    divider: 0x383838,
    divider_off: 0x333333,
    text: WHITE,
    text_off: 0x8C8C8C,
    glyph: WHITE,
    glyph_off: 0x8C8C8C,
    glyph_disabled: 0x5E5E5E,
    pressed: 0x3A3A3A,
};

/// Windows 10. `dark` picks the dark charcoal caption or the light white one.
pub struct Win10 {
    pub dark: bool,
}

impl Win10 {
    fn palette(&self) -> &'static Palette {
        if self.dark {
            &DARK
        } else {
            &LIGHT
        }
    }
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = (bar.bottom - bar.top).max(8 * u);
    let bw = ((bh * 3) / 2).max(28 * u);
    let close = rc(bar.right - bw, bar.top, bar.right, bar.top + bh);
    let max_r = rc(close.left - bw, bar.top, close.left, bar.top + bh);
    let min_r = rc(max_r.left - bw, bar.top, max_r.left, bar.top + bh);
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        v.push((Hit::Max, max_r));
        v.push((Hit::Min, min_r));
    }
    v
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, col: u32, face: u32) {
    let u = c.u();
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2;
    let cy = r.top + bh / 2;
    let gs = (bh * 4 / 10).max(8 * u);
    let th = u.max(1);
    let (l, t, rr, b) = (cx - gs / 2, cy - gs / 2, cx + gs / 2, cy + gs / 2);
    match hit {
        Hit::Close => c.cross(cx - th, cy - th, gs / 2, th * 2, col),
        Hit::Min => {
            let w = gs * 4 / 5;
            c.fill(rc(cx - w / 2, cy, cx + w / 2, cy + th), col);
        }
        Hit::Max => {
            if f.maximized {
                let s = gs * 3 / 4;
                c.frame(rc(rr - s, t, rr, t + s), u, col);
                c.fill(rc(l, b - s, l + s, b), face);
                c.frame(rc(l, b - s, l + s, b), u, col);
            } else {
                c.frame(rc(l, t, rr, b), u, col);
            }
        }
        _ => {}
    }
}

fn draw_button(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, p: &Palette) {
    let down = f.pressed == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    if down && hit == Hit::Close {
        c.fill(r, 0xE81123);
    } else if down {
        c.fill(r, p.pressed);
    }
    let col = if !enabled {
        p.glyph_disabled
    } else if hit == Hit::Close && down {
        WHITE
    } else if f.active {
        p.glyph
    } else {
        p.glyph_off
    };
    let face = if f.active { p.face } else { p.face_off };
    draw_glyph(c, f, hit, r, col, face);
}

impl Skin for Win10 {
    fn name(&self) -> &'static str {
        if self.dark {
            "Windows 10 Dark"
        } else {
            "Windows 10 Light"
        }
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(22, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let p = self.palette();
        let face = if f.active { p.face } else { p.face_off };

        c.fill(rc(0, 0, f.w, cl.top), face);
        c.fill(rc(0, cl.bottom, f.w, f.h), face);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), face);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), face);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.frame(full, u, if f.active { p.border } else { p.border_off });
        }

        c.fill(bar, face);
        c.fill(
            rc(bar.left, bar.bottom - u, bar.right, bar.bottom),
            if f.active { p.divider } else { p.divider_off },
        );

        let btns = button_rects(f);
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 4 * u;
        let px = (((bar.bottom - bar.top) as f32) * 0.48) as i32;
        let font = c.font_smooth("Segoe UI", px.max(c.sc(12)), false);
        let bar_h = bar.bottom - bar.top;
        let mut text_left = bar.left + 8 * u;
        let isz = (bar_h - 8 * u).clamp(10 * u, 16 * u);
        if let Some(ir) = title_icon(c, f, bar.left + 6 * u, bar.top + bar_h / 2, isz) {
            text_left = ir + 6 * u;
        }
        c.text(
            &font,
            rc(
                text_left,
                bar.top,
                text_right.max(text_left + 1),
                bar.bottom,
            ),
            &f.title,
            if f.active { p.text } else { p.text_off },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_button(c, f, hit, r, p);
        }
    }
}
