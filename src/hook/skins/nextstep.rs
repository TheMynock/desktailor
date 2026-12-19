use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const WHITE: u32 = 0xFFFFFF;

pub struct NextStep;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn box_size(f: &FrameInfo) -> i32 {
    let u = unit(f.scale);
    let bar = f.bar();
    ((bar.bottom - bar.top) - 6 * u).clamp(5 * u, 16 * u)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bs = box_size(f);
    let bar_h = bar.bottom - bar.top;
    let y0 = bar.top + (bar_h - bs) / 2;
    let x0 = bar.left + 5 * u;
    let mut v = vec![(Hit::Close, rc(x0, y0, x0 + bs, y0 + bs))];
    let mut x = x0 + bs + 2 * u;
    if f.can_min {
        v.push((Hit::Min, rc(x, y0, x + bs, y0 + bs)));
        x += bs + 2 * u;
    }
    if f.can_max {
        v.push((Hit::Max, rc(x, y0, x + bs, y0 + bs)));
    }
    v
}

fn draw_button(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    let face = if !f.active { 0x4C4C4C } else { 0x6A6A6A };
    c.fill(r, if down { 0x2E2E2E } else { face });
    if down {
        c.ring(r, u, 0x151515, 0x9A9A9A);
    } else {
        c.ring(r, u, 0xB0B0B0, 0x1A1A1A);
    }
    let off = if down { u } else { 0 };
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2 + off;
    let cy = r.top + bh / 2 + off;
    let gs = (bh * 9 / 16).max(3 * u);
    let half = (gs / 2).max(u);
    let col = if enabled { WHITE } else { 0x909090 };
    match hit {
        Hit::Close => c.cross(cx - u, cy - u, half - u, 2 * u, col),
        Hit::Min => c.fill(rc(cx - half, cy + half - 2 * u, cx + half, cy + half), col),
        Hit::Max => {
            if f.maximized {
                let s = (gs * 3 / 4).max(4 * u);
                let back = rc(cx - half + s / 2, cy - half, cx + half, cy - half + s);
                c.frame(back, u, col);
                let front = rc(cx - half, cy - half + s / 2, cx - half + s, cy + half);
                c.fill(front, if down { 0x2E2E2E } else { face });
                c.frame(front, u, col);
            } else {
                c.frame(rc(cx - half, cy - half, cx + half, cy + half), u, col);
            }
        }
        _ => {}
    }
}

impl Skin for NextStep {
    fn name(&self) -> &'static str {
        "NeXTSTEP"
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
        let frame_col = if f.active { 0x3A3A3A } else { 0x6A6A6A };

        c.fill(rc(0, 0, f.w, cl.top), frame_col);
        c.fill(rc(0, cl.bottom, f.w, f.h), frame_col);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), frame_col);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), frame_col);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.frame(full, u, if f.active { 0x141414 } else { 0x3C3C3C });
            c.ring(
                inset(full, u),
                u,
                if f.active { 0x8A8A8A } else { 0xA8A8A8 },
                if f.active { 0x1E1E1E } else { 0x555555 },
            );
        }

        c.fill(bar, if f.active { 0x1E1E1E } else { 0x4A4A4A });
        c.fill(
            rc(bar.left, bar.top, bar.right, bar.top + u),
            if f.active { 0x4C4C4C } else { 0x6E6E6E },
        );

        let btns = button_rects(f);
        let text_left = btns.iter().map(|(_, r)| r.right).max().unwrap_or(bar.left) + 6 * u;
        let bar_h = bar.bottom - bar.top;
        let font_px = ((bar_h as f32) * 0.48) as i32;
        let font = c.font_smooth("Helvetica", font_px.max(c.sc(12)), true);
        c.text(
            &font,
            rc(text_left, bar.top, bar.right - 8 * u, bar.bottom),
            &f.title,
            if f.active { WHITE } else { 0xC8C8C8 },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_button(c, f, hit, r);
        }
    }
}
