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
const NAVY: u32 = 0x000080;

pub struct Win31;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn box_size(f: &FrameInfo) -> i32 {
    let u = unit(f.scale);
    let bar = f.bar();
    ((bar.bottom - bar.top) - 4 * u).clamp(4 * u, 18 * u)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bs = box_size(f);
    let bar_h = bar.bottom - bar.top;
    let y0 = bar.top + (bar_h - bs) / 2;
    let x1 = bar.right - 2 * u;
    let close = rc(x1 - bs, y0, x1, y0 + bs);
    let mut v = Vec::new();
    let mut x = close.left;
    if f.can_max {
        x -= 2 * u + bs;
        v.push((Hit::Max, rc(x, y0, x + bs, y0 + bs)));
    }
    if f.can_min {
        x -= 2 * u + bs;
        v.push((Hit::Min, rc(x, y0, x + bs, y0 + bs)));
    }
    v.push((Hit::Close, close));
    v
}

fn draw_tri(c: &Canvas, cx: i32, cy: i32, size: i32, up: bool, col: u32) {
    let half = (size / 2).max(1);
    for i in 0..=half {
        let w = (half - i).max(0);
        let y = if up { cy - half + i } else { cy + half - i };
        c.fill(rc(cx - w, y, cx + w + 1, y + 1), col);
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
    let off = if down { u } else { 0 };
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2 + off;
    let cy = r.top + bh / 2 + off;
    let gs = (bh * 9 / 14).max(4 * u);
    let col = if enabled { BLACK } else { SHADOW };
    match hit {
        Hit::Min => draw_tri(c, cx, cy, gs, false, col),
        Hit::Max => {
            if f.maximized {
                let s = (gs * 3 / 4).max(4 * u);
                let back = rc(
                    cx - gs / 2 + s / 2,
                    cy - gs / 2,
                    cx + gs / 2,
                    cy - gs / 2 + s,
                );
                c.frame(back, u, col);
                let front = rc(
                    cx - gs / 2,
                    cy - gs / 2 + s / 2,
                    cx - gs / 2 + s,
                    cy + gs / 2,
                );
                c.fill(front, FACE);
                c.frame(front, u, col);
            } else {
                draw_tri(c, cx, cy, gs, true, col);
            }
        }
        Hit::Close => c.cross(cx - u, cy - u, gs / 2 - u, 2 * u, col),
        _ => {}
    }
}

impl Skin for Win31 {
    fn name(&self) -> &'static str {
        "Windows 3.1"
    }

    fn border(&self, scale: f32) -> i32 {
        px(3, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(18, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();

        c.fill(rc(0, 0, f.w, cl.top), FACE);
        c.fill(rc(0, cl.bottom, f.w, f.h), FACE);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), FACE);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), FACE);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(full, u, LIGHT, BLACK);
            c.ring(inset(full, u), u, WHITE, SHADOW);
        }

        c.fill(bar, if f.active { NAVY } else { FACE });

        let bs = box_size(f);
        let bar_h = bar.bottom - bar.top;
        let y0 = bar.top + (bar_h - bs) / 2;
        // The Windows 3.1 system menu box: the app icon when the window has
        // one, otherwise the horizontal space bar mark.
        let sys_box = rc(bar.left + 2 * u, y0, bar.left + 2 * u + bs, y0 + bs);
        c.fill(sys_box, FACE);
        c.ring(sys_box, u, WHITE, BLACK);
        if !c.draw_icon(f.icon, inset(sys_box, 2 * u)) {
            c.fill(
                rc(
                    sys_box.left + 3 * u,
                    sys_box.top + bs / 2 - u,
                    sys_box.right - 3 * u,
                    sys_box.top + bs / 2 + u,
                ),
                BLACK,
            );
        }

        let btns = button_rects(f);
        let text_left = sys_box.right + 4 * u;
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 4 * u;
        let font_px = ((bar_h as f32) * 0.5) as i32;
        let font = c.font("Microsoft Sans Serif", font_px.max(c.sc(11)), true);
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
