use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const WHITE: u32 = 0xFFFFFF;
const ACCENT: u32 = 0x3DAEE9;

struct Colors {
    top: u32,
    bottom: u32,
    frame: u32,
    text: u32,
    glyph: u32,
    glyph_disabled: u32,
    dot: u32,
}

const ACTIVE: Colors = Colors {
    top: 0x323A43,
    bottom: 0x282E36,
    frame: 0x15191E,
    text: WHITE,
    glyph: 0xE7EEF5,
    glyph_disabled: 0x5F6A76,
    dot: ACCENT,
};

const INACTIVE: Colors = Colors {
    top: 0x2B3138,
    bottom: 0x252A30,
    frame: 0x1D2228,
    text: 0x8994A0,
    glyph: 0x788592,
    glyph_disabled: 0x4C5661,
    dot: 0x56626F,
};

/// Plate: a slightly lighter slate plate with a soft top highlight, a centred
/// title beside a status dot, and separate rounded keycap buttons.
pub struct Plate;

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = (bar.bottom - bar.top).max(1);
    let h = (bh - 10 * u).clamp(12 * u, 22 * u);
    let w = 30 * u;
    let gap = 6 * u;
    let y0 = bar.top + (bh - h) / 2;
    let right = bar.right - 9 * u;
    let close = rc(right - w, y0, right, y0 + h);
    let max_r = rc(close.left - gap - w, y0, close.left - gap, y0 + h);
    let min_r = rc(max_r.left - gap - w, y0, max_r.left - gap, y0 + h);
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        v.push((Hit::Max, max_r));
        v.push((Hit::Min, min_r));
    }
    v
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, col: u32, under: u32) {
    let u = c.u();
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    let g = 10 * u;
    let t = u.max(1);
    let (l, top, rr, b) = (cx - g / 2, cy - g / 2, cx + g / 2, cy + g / 2);
    match hit {
        Hit::Close => c.cross(cx - t / 2, cy - t / 2, ((g - t) / 2).max(1), t, col),
        Hit::Min => c.fill(rc(l + t, cy - t / 2, rr - t, cy - t / 2 + t), col),
        Hit::Max => {
            if f.maximized {
                let s = g * 3 / 4;
                c.frame(rc(rr - s, top, rr, top + s), t, col);
                let front = rc(l, b - s, l + s, b);
                c.fill(front, under);
                c.frame(front, t, col);
            } else {
                c.frame(rc(l, top, rr, b), t, col);
            }
        }
        _ => {}
    }
}

impl Skin for Plate {
    fn name(&self) -> &'static str {
        "Plate"
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(32, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let p = if f.active { &ACTIVE } else { &INACTIVE };
        let mid = mix(p.top, p.bottom, 0.5);

        c.fill(rc(0, 0, f.w, cl.top), p.frame);
        c.fill(rc(0, cl.bottom, f.w, f.h), p.frame);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), p.frame);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), p.frame);

        c.gradient_v(bar, &[(p.top, 0.0), (p.bottom, 1.0)]);
        // Soft highlight along the top of the plate.
        c.fill(
            rc(bar.left, bar.top, bar.right, bar.top + u),
            mix(p.top, WHITE, if f.active { 0.10 } else { 0.05 }),
        );

        let btns = button_rects(f);
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 10 * u;
        let text_left = bar.left + 10 * u;

        // The centred title, with its status dot on the left. The dot follows
        // the Windows accent color; an inactive window shows a muted mix.
        let accent = crate::shared::read_accent().unwrap_or(p.dot);
        let dot_color = if f.active {
            accent
        } else {
            mix(accent, p.bottom, 0.55)
        };
        let font = c.font_smooth("Segoe UI", px(13, f.scale).max(c.sc(11)), true);
        let dot = 7 * u;
        let gap = 8 * u;
        let tw = if f.title.is_empty() {
            0
        } else {
            c.text_width(&font, &f.title)
        };
        let total = dot + if tw > 0 { gap + tw } else { 0 };
        let room = (text_right - text_left).max(0);
        let start = text_left + ((room - total) / 2).max(0);
        let cy = bar.top + (bar.bottom - bar.top) / 2;
        c.circle(start + dot / 2, cy, dot / 2, dot_color);
        if tw > 0 {
            c.text(
                &font,
                rc(
                    start + dot + gap,
                    bar.top,
                    text_right.max(start + dot + gap + 1),
                    bar.bottom,
                ),
                &f.title,
                p.text,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        // Separate rounded keycaps.
        for (hit, r) in btns {
            let down = f.pressed == Some(hit);
            let hovered = f.hover == Some(hit);
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            let (bg, edge) = if hit == Hit::Close && (hovered || down) && enabled {
                let base = if down { 0xBA3832 } else { 0xD9443C };
                (base, if down { 0xB83832 } else { 0xE4665F })
            } else if down && enabled {
                (mix(mid, 0x000000, 0.24), mix(mid, WHITE, 0.10))
            } else if hovered && enabled {
                (mix(mid, WHITE, 0.14), mix(mid, WHITE, 0.22))
            } else {
                (
                    mix(mid, WHITE, if f.active { 0.045 } else { 0.03 }),
                    mix(mid, WHITE, if f.active { 0.16 } else { 0.09 }),
                )
            };
            let radius = 6 * u;
            c.round_rect(r, radius, edge);
            let inner = rc(r.left + u, r.top + u, r.right - u, r.bottom - u);
            c.round_rect(inner, (radius - u).max(1), bg);
            let close_hot = hit == Hit::Close && (hovered || down) && enabled;
            let col = if !enabled {
                p.glyph_disabled
            } else if close_hot {
                WHITE
            } else {
                p.glyph
            };
            draw_glyph(c, f, hit, r, col, bg);
        }
    }
}
