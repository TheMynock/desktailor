use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const FACE: u32 = 0xC0C0C0;
const WHITE: u32 = 0xFFFFFF;
const LIGHT: u32 = 0xE0E0E0;
const SHADOW: u32 = 0x808080;
const BLACK: u32 = 0x000000;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn sys_box_size(f: &FrameInfo) -> i32 {
    let u = unit(f.scale);
    let bar = f.bar();
    ((bar.bottom - bar.top) - 6 * u).clamp(12 * u, 18 * u)
}

/// The caption buttons are tall columns as high as the title bar, in a row at
/// the right: close, minimize, maximize from left to right.
fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = (bar.bottom - bar.top).max(1);
    let gap = 2 * u;
    let w = (bh * 4 / 5).clamp(14 * u, 22 * u);
    let right = bar.right - 2 * u;
    let max_r = rc(right - w, bar.top, right, bar.bottom);
    let min_r = rc(max_r.left - gap - w, bar.top, max_r.left - gap, bar.bottom);
    let close = rc(min_r.left - gap - w, bar.top, min_r.left - gap, bar.bottom);
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        v.push((Hit::Min, min_r));
        v.push((Hit::Max, max_r));
    }
    v
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, down: bool, enabled: bool) {
    let u = c.u();
    let off = if down { u } else { 0 };
    let cx = (r.left + r.right) / 2 + off;
    let cy = (r.top + r.bottom) / 2 + off;
    let s = (r.right - r.left).min(r.bottom - r.top);
    let col = if enabled { BLACK } else { SHADOW };
    let hi = if enabled { WHITE } else { LIGHT };
    let t = (2 * u).max(1);
    let l = cx - s * 3 / 10;
    let top = cy - s * 3 / 10;
    let g = (s * 3 / 5).max(9 * u);
    let rr = l + g;
    let b = top + g;
    match hit {
        Hit::Min => {
            let gm = (s * 2 / 5).max(6 * u);
            let q = rc(cx - gm / 2, cy - gm / 2, cx - gm / 2 + gm, cy - gm / 2 + gm);
            c.ring(q, t, col, hi);
        }
        Hit::Max => {
            if f.maximized {
                // Restore: four corner brackets around an empty square.
                let k = (g / 3).max(2 * u);
                c.fill(rc(l, top, l + k, top + t), col);
                c.fill(rc(l, top, l + t, top + k), col);
                c.fill(rc(rr - k, top, rr, top + t), col);
                c.fill(rc(rr - t, top, rr, top + k), col);
                c.fill(rc(l, b - t, l + k, b), col);
                c.fill(rc(l, b - k, l + t, b), col);
                c.fill(rc(rr - k, b - t, rr, b), col);
                c.fill(rc(rr - t, b - k, rr, b), col);
            } else {
                c.frame(rc(l, top, rr, b), t, col);
            }
        }
        Hit::Close => {
            c.frame(rc(l, top, rr, b), t, col);
            // A diagonal slash from the lower left corner to the upper right.
            for i in 0..=(g - t).max(0) {
                let x = l + i;
                let y = b - i - t;
                c.fill(rc(x, y, x + t, y + t), col);
            }
        }
        _ => {}
    }
}

fn draw_button(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    c.fill(r, FACE);
    if down {
        c.ring(r, u, BLACK, WHITE);
        c.ring(inset(r, u), u, SHADOW, LIGHT);
    } else {
        c.ring(r, u, WHITE, BLACK);
        c.ring(inset(r, u), u, LIGHT, SHADOW);
    }
    draw_glyph(c, f, hit, r, down, enabled);
}

/// OS/2 Warp: the Presentation Manager title bar. A blue gradient caption, a
/// system menu box with a small window mark at the left, centred white title
/// and a row of tall beveled grey buttons at the right that span the full
/// height of the title bar: close, minimize and maximize.
pub struct Os2;

impl Skin for Os2 {
    fn name(&self) -> &'static str {
        "OS/2 Warp"
    }

    fn border(&self, scale: f32) -> i32 {
        px(3, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(24, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let frame = if f.active { 0x7C93BD } else { FACE };

        c.fill(rc(0, 0, f.w, cl.top), frame);
        c.fill(rc(0, cl.bottom, f.w, f.h), frame);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), frame);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), frame);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(
                full,
                u,
                if f.active { 0xC8D4E8 } else { WHITE },
                if f.active { 0x243A60 } else { BLACK },
            );
            c.ring(
                inset(full, u),
                u,
                if f.active { 0x9AAFD0 } else { LIGHT },
                if f.active { 0x3C5685 } else { SHADOW },
            );
        }

        if f.active {
            c.gradient_v(bar, &[(0x2B5CB8, 0.0), (0x0F3A95, 0.45), (0x082A78, 1.0)]);
            c.fill(rc(bar.left, bar.top, bar.right, bar.top + u), 0x4C7AD0);
        } else {
            c.fill(bar, FACE);
            c.fill(rc(bar.left, bar.bottom - u, bar.right, bar.bottom), SHADOW);
        }

        let bs = sys_box_size(f);
        let y0 = bar.top + ((bar.bottom - bar.top) - bs) / 2;
        // The system menu box at the left, with a small window mark inside.
        let sys = rc(bar.left + 2 * u, y0, bar.left + 2 * u + bs, y0 + bs);
        c.fill(sys, FACE);
        c.ring(sys, u, WHITE, BLACK);
        c.ring(inset(sys, u), u, LIGHT, SHADOW);
        if !c.draw_icon(f.icon, inset(sys, 2 * u)) {
            // No icon: a small window mark instead.
            let gx = sys.left + bs / 2;
            let gy = sys.top + bs / 2;
            let gw = (bs * 5 / 12).max(3 * u);
            let gh = (bs * 4 / 12).max(3 * u);
            c.frame(
                rc(gx - gw / 2, gy - gh / 2, gx + gw / 2, gy + gh / 2),
                u,
                BLACK,
            );
            c.fill(
                rc(gx - gw / 2, gy - gh / 2, gx + gw / 2, gy - gh / 2 + 2 * u),
                BLACK,
            );
        }

        let btns = button_rects(f);
        let btn_left = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right);
        let text_left = sys.right + 4 * u;
        let text_right = btn_left - 4 * u;
        let font = c.font("Tahoma", px(12, f.scale).max(c.sc(11)), true);
        c.text(
            &font,
            rc(
                text_left,
                bar.top,
                text_right.max(text_left + 1),
                bar.bottom,
            ),
            &f.title,
            if f.active { WHITE } else { BLACK },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_button(c, f, hit, r);
        }
    }
}
