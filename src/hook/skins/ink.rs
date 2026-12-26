use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const WHITE: u32 = 0xFFFFFF;
const ACCENT: u32 = 0x3DAEE9;

/// Ink: the thinnest of the slate designs. No side borders, only a bottom
/// rule, a short accent underline under the active title and a small grid mark
/// at the left. The buttons show a face only on hover.
pub struct Ink;

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bw = 40 * u;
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

impl Skin for Ink {
    fn name(&self) -> &'static str {
        "Ink"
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
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let face = if f.active { 0x252A30 } else { 0x20252A };
        let rule = if f.active { 0x3A424B } else { 0x2F363E };
        let text = if f.active { 0xE8EEF4 } else { 0x8B97A4 };
        let glyph = if f.active { 0xDFE7EE } else { 0x74808D };
        let glyph_disabled = if f.active { 0x56616C } else { 0x424C56 };
        let accent = crate::shared::read_accent().unwrap_or(ACCENT);
        let dots = if f.active {
            accent
        } else {
            mix(accent, face, 0.55)
        };

        c.fill(rc(0, 0, f.w, cl.top), face);
        c.fill(rc(0, cl.bottom, f.w, f.h), face);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), face);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), face);
        c.fill(bar, face);

        // The bottom rule is the only line of the frame.
        c.fill(rc(bar.left, bar.bottom - u, bar.right, bar.bottom), rule);
        // The active window gets a short blue underline that fades to the right.
        if f.active {
            let x0 = bar.left + 14 * u;
            let w = 78 * u;
            let r = rc(x0, bar.bottom - 2 * u, (x0 + w).min(bar.right), bar.bottom);
            c.gradient_h(r, &[(accent, 0.0), (face, 1.0)]);
        }

        // A two by two grid of small squares at the left.
        let d = 4 * u;
        let gap = 2 * u;
        let block = 2 * d + gap;
        let gx = bar.left + 14 * u;
        let gy = bar.top + ((bar.bottom - bar.top) - block) / 2;
        for (dx, dy) in [(0, 0), (d + gap, 0), (0, d + gap), (d + gap, d + gap)] {
            c.round_rect(rc(gx + dx, gy + dy, gx + dx + d, gy + dy + d), u, dots);
        }

        let btns = button_rects(f);
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 8 * u;
        let text_left = gx + block + 10 * u;
        let font = c.font_smooth("Segoe UI", px(13, f.scale).max(c.sc(11)), true);
        c.text(
            &font,
            rc(
                text_left,
                bar.top,
                text_right.max(text_left + 1),
                bar.bottom,
            ),
            &f.title,
            text,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            let down = f.pressed == Some(hit);
            let hovered = f.hover == Some(hit);
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            let close_hot = hit == Hit::Close && (hovered || down) && enabled;
            let under = if close_hot {
                let col = if down { 0xC13A33 } else { 0xD9443C };
                c.fill(r, col);
                col
            } else if down && enabled {
                let col = mix(face, 0x000000, 0.24);
                c.fill(r, col);
                col
            } else if hovered && enabled {
                let col = mix(face, WHITE, 0.07);
                c.fill(r, col);
                col
            } else {
                face
            };
            let col = if !enabled {
                glyph_disabled
            } else if close_hot {
                WHITE
            } else {
                glyph
            };
            draw_glyph(c, f, hit, r, col, under);
        }
    }
}
