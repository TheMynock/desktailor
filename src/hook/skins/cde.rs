use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const FACE: u32 = 0xAEB2B5;
const INACTIVE: u32 = 0xC4C6C8;
const LIGHT: u32 = 0xE6E8EA;
const DARK: u32 = 0x5E6265;
const SHADOW: u32 = 0x7E8285;
const BLACK: u32 = 0x000000;
const DISABLED: u32 = 0x777B7E;

pub struct Cde;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn box_size(f: &FrameInfo) -> i32 {
    let u = unit(f.scale);
    let bar = f.bar();
    ((bar.bottom - bar.top) - 4 * u).clamp(5 * u, 20 * u)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bs = box_size(f);
    let bar_h = bar.bottom - bar.top;
    let y0 = bar.top + (bar_h - bs) / 2;
    let mut v = Vec::new();
    if f.can_min {
        let x0 = bar.left + 3 * u;
        v.push((Hit::Min, rc(x0, y0, x0 + bs, y0 + bs)));
    }
    let x1 = bar.right - 3 * u;
    let close = rc(x1 - bs, y0, x1, y0 + bs);
    if f.can_max {
        let max_r = rc(close.left - 2 * u - bs, y0, close.left - 2 * u, y0 + bs);
        v.push((Hit::Max, max_r));
    }
    v.push((Hit::Close, close));
    v
}

fn draw_button(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, face: u32) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    c.fill(r, if down { 0x9A9EA0 } else { face });
    if down {
        c.ring(r, u, DARK, LIGHT);
        c.ring(inset(r, u), u, SHADOW, LIGHT);
    } else {
        c.ring(r, u, LIGHT, DARK);
        c.ring(inset(r, u), u, 0xF8F8F8, SHADOW);
    }
    let off = if down { u } else { 0 };
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2 + off;
    let cy = r.top + bh / 2 + off;
    let gs = (bh * 8 / 14).max(4 * u);
    let half = (gs / 2).max(u);
    let col = if enabled { BLACK } else { DISABLED };
    match hit {
        Hit::Close => c.cross(cx - u, cy - u, half - u, 2 * u, col),
        Hit::Min => c.fill(rc(cx - half, cy + half - 2 * u, cx + half, cy + half), col),
        Hit::Max => {
            if f.maximized {
                let s = (gs * 3 / 4).max(4 * u);
                let back = rc(cx - half + s / 2, cy - half, cx + half, cy - half + s);
                c.frame(back, u, col);
                let front = rc(cx - half, cy - half + s / 2, cx - half + s, cy + half);
                c.fill(front, if down { 0x9A9EA0 } else { face });
                c.frame(front, u, col);
            } else {
                let rr = rc(cx - half, cy - half, cx + half, cy + half);
                c.frame(rr, u, col);
                c.fill(rc(rr.left, rr.top, rr.right, rr.top + 2 * u), col);
            }
        }
        _ => {}
    }
}

impl Skin for Cde {
    fn name(&self) -> &'static str {
        "CDE"
    }

    fn border(&self, scale: f32) -> i32 {
        px(4, scale)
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
        let face = if f.active { FACE } else { INACTIVE };

        c.fill(rc(0, 0, f.w, cl.top), face);
        c.fill(rc(0, cl.bottom, f.w, f.h), face);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), face);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), face);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(full, u, LIGHT, DARK);
            c.ring(inset(full, u), u, face, 0x8A8E91);
        }

        c.fill(bar, face);
        c.fill(rc(bar.left, bar.top, bar.right, bar.top + u), LIGHT);
        c.fill(rc(bar.left, bar.top, bar.left + u, bar.bottom), LIGHT);
        c.fill(rc(bar.left, bar.bottom - u, bar.right, bar.bottom), DARK);
        c.fill(rc(bar.right - u, bar.top, bar.right, bar.bottom), DARK);

        let btns = button_rects(f);
        let text_left = btns
            .iter()
            .filter(|(h, _)| *h == Hit::Min)
            .map(|(_, r)| r.right + 4 * u)
            .max()
            .unwrap_or(bar.left + 6 * u);
        let text_right = btns
            .iter()
            .filter(|(h, _)| *h != Hit::Min)
            .map(|(_, r)| r.left)
            .min()
            .unwrap_or(bar.right)
            - 4 * u;
        let bar_h = bar.bottom - bar.top;
        let font_px = ((bar_h as f32) * 0.48) as i32;
        let font = c.font("Helvetica", font_px.max(c.sc(12)), true);
        c.text(
            &font,
            rc(
                text_left,
                bar.top,
                text_right.max(text_left + 1),
                bar.bottom,
            ),
            &f.title,
            BLACK,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_button(c, f, hit, r, face);
        }
    }
}
