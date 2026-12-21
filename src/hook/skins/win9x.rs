use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{px, rc, unit, Canvas};
use crate::skin::{title_icon, FrameInfo, Hit, Skin};

const FACE: u32 = 0xC0C0C0;
const LIGHT: u32 = 0xDFDFDF;
const WHITE: u32 = 0xFFFFFF;
const SHADOW: u32 = 0x808080;
const BLACK: u32 = 0x000000;
const NAVY: u32 = 0x000080;

pub struct Win9x;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

/// Little window glyph: frame with a thick title edge.
fn win_box(c: &Canvas, r: RECT, col: u32) {
    let u = c.u();
    c.frame(r, u, col);
    c.fill(rc(r.left, r.top, r.right, r.top + 2 * u), col);
}

fn draw_button(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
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
    let gs = (bh * 9 / 14).max(4); // glyph box size
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    let col = if enabled { BLACK } else { SHADOW };
    let (l, t, rr, b) = (cx - gs / 2, cy - gs / 2, cx + gs / 2, cy + gs / 2);

    match hit {
        Hit::Close => {
            let th = 2 * u;
            c.cross(cx - th / 2, cy - th / 2, gs / 2 - u, th, col);
        }
        Hit::Min => c.fill(rc(l, b - 2 * u, rr, b), col),
        Hit::Max => {
            if f.maximized {
                let s = gs * 3 / 4;
                win_box(c, rc(rr - s, t, rr, t + s), col); // back window
                let front = rc(l, b - s, l + s, b);
                c.fill(front, FACE);
                win_box(c, front, col);
            } else {
                win_box(c, rc(l, t, rr, b), col);
            }
        }
        _ => {}
    }
}

impl Skin for Win9x {
    fn name(&self) -> &'static str {
        "Windows 9X"
    }

    fn border(&self, scale: f32) -> i32 {
        px(4, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(18, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        let u = unit(f.scale);
        let bar = f.bar();
        let bar_h = bar.bottom - bar.top;
        // Real Win9x buttons are 16x14; we scale them to the (taller) native caption.
        let bh = (bar_h - 4 * u).clamp(4, 40);
        let bw = bh * 16 / 14;
        let y0 = bar.top + (bar_h - bh) / 2;

        let x1 = bar.right - 2 * u;
        let close = rc(x1 - bw, y0, x1, y0 + bh);
        let mut v = vec![(Hit::Close, close)];
        if f.can_min || f.can_max {
            let max_r = rc(close.left - 2 * u - bw, y0, close.left - 2 * u, y0 + bh);
            let min_r = rc(max_r.left - bw, y0, max_r.left, y0 + bh);
            v.push((Hit::Max, max_r));
            v.push((Hit::Min, min_r));
        }
        v
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;

        // Fill the ring around the client area (never the client itself).
        c.fill(rc(0, 0, f.w, cl.top), FACE);
        c.fill(rc(0, cl.bottom, f.w, f.h), FACE);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), FACE);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), FACE);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(full, u, LIGHT, BLACK);
            c.ring(inset(full, u), u, WHITE, SHADOW);
        }

        let bar = f.bar();
        // Windows 95: solid navy when active, solid grey when not.
        c.fill(bar, if f.active { NAVY } else { SHADOW });

        let btns = self.buttons(f);
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 2 * u;
        let px = (((bar.bottom - bar.top) as f32) * 0.42) as i32;
        let font = c.font("Microsoft Sans Serif", px.max(c.sc(11)), true);
        // The app icon sits at the left end, where the system menu box was.
        let bar_h = bar.bottom - bar.top;
        let mut text_left = bar.left + 3 * u;
        let isz = (bar_h - 6 * u).clamp(8 * u, 18 * u);
        if let Some(ir) = title_icon(c, f, bar.left + 2 * u, bar.top + bar_h / 2, isz) {
            text_left = ir + 3 * u;
        }
        c.text(
            &font,
            rc(text_left, bar.top, text_right, bar.bottom),
            &f.title,
            if f.active { WHITE } else { FACE },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_button(c, f, hit, r);
        }
    }
}
