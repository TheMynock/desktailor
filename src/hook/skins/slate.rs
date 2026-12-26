use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

struct Colors {
    face: u32,
    border: u32,
    title: u32,
    accent: u32,
    glyph: u32,
    glyph_disabled: u32,
    pressed: u32,
    close_pressed: u32,
    close_glyph: u32,
}

const ACTIVE: Colors = Colors {
    face: 0x252A30,
    border: 0x3A424B,
    title: 0xFFFFFF,
    accent: 0x3DAEE9,
    glyph: 0xDBE3EB,
    glyph_disabled: 0x5B6672,
    pressed: 0x343C45,
    close_pressed: 0xB8342D,
    close_glyph: 0xFFFFFF,
};

const INACTIVE: Colors = Colors {
    face: 0x20252A,
    border: 0x30373F,
    title: 0x8D99A6,
    accent: 0x4A5664,
    glyph: 0x738190,
    glyph_disabled: 0x4A545E,
    pressed: 0x2B3239,
    close_pressed: 0x7D3B38,
    close_glyph: 0xF0F3F6,
};

const LIGHT_ACTIVE: Colors = Colors {
    face: 0xEEF1F5,
    border: 0xB4BEC9,
    title: 0x1B2430,
    accent: 0x2A7FC0,
    glyph: 0x2A3542,
    glyph_disabled: 0xA3AEBA,
    pressed: 0xD8E0E8,
    close_pressed: 0xB8342D,
    close_glyph: 0xFFFFFF,
};

const LIGHT_INACTIVE: Colors = Colors {
    face: 0xE7EBF0,
    border: 0xAAB4C0,
    title: 0x6D7986,
    accent: 0x9AAFC3,
    glyph: 0x7C8896,
    glyph_disabled: 0xB4BEC9,
    pressed: 0xD0D8E1,
    close_pressed: 0x7D3B38,
    close_glyph: 0xF0F3F6,
};

/// Slate Line and its light look: the original title bar for the Default
/// layout. It uses the bar's own slate colour, one short accent mark at the
/// left, flat line glyphs, and a thin neutral frame. The light look uses a
/// pale slate face with dark text.
pub struct Slate {
    pub light: bool,
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let bar = f.bar();
    let bw = px(44, f.scale).max(28);
    let close = rc(bar.right - bw, bar.top, bar.right, bar.bottom);
    let max_r = rc(close.left - bw, bar.top, close.left, bar.bottom);
    let min_r = rc(max_r.left - bw, bar.top, max_r.left, bar.bottom);
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        v.push((Hit::Max, max_r));
        v.push((Hit::Min, min_r));
    }
    v
}

/// A small filled triangle. Down points like the tray chevron; up points the
/// other way.
fn triangle(c: &Canvas, cx: i32, cy: i32, w: i32, h: i32, down: bool, col: u32) {
    let w = w.max(3);
    let h = h.max(2);
    let top = cy - h / 2;
    for i in 0..h {
        let t = if down { h - 1 - i } else { i } as f32;
        let half = (((w / 2) as f32) * (t + 0.5) / h as f32).ceil() as i32;
        let half = half.clamp(1, w / 2);
        c.fill(rc(cx - half, top + i, cx + half, top + i + 1), col);
    }
}

/// A short vertical pill for the accent mark.
fn accent_pill(c: &Canvas, r: RECT, col: u32) {
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    if w <= 2 || h <= 4 {
        c.fill(r, col);
        return;
    }
    let rad = (w / 2).min(2);
    c.fill(rc(r.left, r.top + rad, r.right, r.bottom - rad), col);
    for i in 0..rad {
        let inset = rad - i;
        let top = rc(r.left + inset, r.top + i, r.right - inset, r.top + i + 1);
        let bot = rc(
            r.left + inset,
            r.bottom - i - 1,
            r.right - inset,
            r.bottom - i,
        );
        c.fill(top, col);
        c.fill(bot, col);
    }
}

/// Restore: two small triangles, one up over one down, so it cannot be
/// mistaken for the minimize triangle.
fn restore_glyph(c: &Canvas, f: &FrameInfo, cx: i32, cy: i32, col: u32) {
    let tw = px(9, f.scale).max(7);
    let gap = px(2, f.scale).max(2);
    let one = px(4, f.scale).max(3);
    let top = cy - (2 * one + gap) / 2;
    triangle(c, cx, top + one / 2, tw, one, false, col);
    let second = top + one + gap;
    triangle(c, cx, second + one / 2, tw, one, true, col);
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, col: u32) {
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    let tw = px(10, f.scale).max(7);
    let th = px(6, f.scale).max(4);
    match hit {
        Hit::Min => triangle(c, cx, cy, tw, th, true, col),
        Hit::Max => {
            if f.maximized {
                restore_glyph(c, f, cx, cy, col);
            } else {
                triangle(c, cx, cy, tw, th, false, col);
            }
        }
        Hit::Close => {
            let xs = px(8, f.scale).max(6);
            let t = px(2, f.scale).max(2);
            let half = ((xs - t) / 2).max(1);
            c.cross(cx - t / 2, cy - t / 2, half, t, col);
        }
        _ => {}
    }
}

impl Skin for Slate {
    fn name(&self) -> &'static str {
        if self.light {
            "Slate Light"
        } else {
            "Slate Line"
        }
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(29, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let cl = f.client;
        let bar = f.bar();
        let p = match (f.active, self.light) {
            (true, false) => &ACTIVE,
            (true, true) => &LIGHT_ACTIVE,
            (false, false) => &INACTIVE,
            (false, true) => &LIGHT_INACTIVE,
        };
        let line = px(1, f.scale).max(1);

        // Outer ring and title bar share the bar's slate colour.
        c.fill(rc(0, 0, f.w, cl.top), p.face);
        c.fill(rc(0, cl.bottom, f.w, f.h), p.face);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), p.face);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), p.face);
        c.fill(bar, p.face);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.frame(full, line, p.border);
        }

        // Accent mark at the left. It follows the Windows accent color; an
        // inactive window shows a muted mix of it.
        let accent = crate::shared::read_accent().unwrap_or(p.accent);
        let mark = if f.active {
            accent
        } else {
            mix(accent, p.face, 0.55)
        };
        let bh = bar.bottom - bar.top;
        let mw = px(3, f.scale).max(2);
        let mh = px(14, f.scale).min(bh - 4 * line).max(6);
        let mx = bar.left + px(11, f.scale);
        let my = bar.top + (bh - mh) / 2;
        accent_pill(c, rc(mx, my, mx + mw, my + mh), mark);

        let btns = button_rects(f);
        let text_right =
            btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - px(6, f.scale);
        let text_left = mx + mw + px(9, f.scale);
        let size = px(13, f.scale).max(c.sc(12));
        let font = c.font_smooth("Segoe UI", size, f.active);
        c.text(
            &font,
            rc(text_left, bar.top, text_right.max(text_left), bar.bottom),
            &f.title,
            p.title,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            let down = f.pressed == Some(hit);
            if down {
                c.fill(
                    r,
                    if hit == Hit::Close {
                        p.close_pressed
                    } else {
                        p.pressed
                    },
                );
            }
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            let col = if !enabled {
                p.glyph_disabled
            } else if down && hit == Hit::Close {
                p.close_glyph
            } else if down {
                p.title
            } else {
                p.glyph
            };
            draw_glyph(c, f, hit, r, col);
        }
    }
}
