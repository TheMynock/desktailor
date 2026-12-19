use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;
const BLUE: u32 = 0x0055AA;
const ORANGE: u32 = 0xFF8800;
const GREY: u32 = 0xAAAAAA;
const DARK_GREY: u32 = 0x555555;

pub struct Amiga;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let size = ((bar.bottom - bar.top) - 6 * u).clamp(4, 40);
    let y0 = bar.top + (bar.bottom - bar.top - size) / 2;
    let x1 = bar.right - 4 * u;
    let close = rc(x1 - size, y0, x1, y0 + size);
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        let max_r = rc(close.left - 2 * u - size, y0, close.left - 2 * u, y0 + size);
        let min_r = rc(max_r.left - 2 * u - size, y0, max_r.left - 2 * u, y0 + size);
        v.push((Hit::Max, max_r));
        v.push((Hit::Min, min_r));
    }
    v
}

fn draw_gadget(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    let face = if f.active { WHITE } else { 0xDDDDDD };
    c.fill(r, face);
    c.ring(
        r,
        u,
        if down { BLACK } else { WHITE },
        if down { WHITE } else { BLACK },
    );
    let inner = inset(r, u);
    if !down {
        c.ring(inner, u, 0xBFBFBF, 0x7F7F7F);
    }
    let col = if enabled { BLACK } else { 0x999999 };
    let off = if down { u } else { 0 };
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2 + off;
    let cy = r.top + bh / 2 + off;
    let gs = (bh * 8 / 14).max(3 * u);
    let (l, t, rr, b) = (cx - gs / 2, cy - gs / 2, cx + gs / 2, cy + gs / 2);
    match hit {
        Hit::Close => c.cross(cx - u, cy - u, gs / 2 - u, 2 * u, col),
        Hit::Min => {
            // Workbench depth gadget: a small down arrow into a tray.
            c.fill(rc(l, b - u, rr, b + u), col);
            c.fill(rc(cx - u, t, cx + u, t + gs * 2 / 3), col);
        }
        Hit::Max => {
            // Workbench zoom gadget: a small box with a corner mark.
            c.frame(rc(l, t, rr, b), u, col);
            c.fill(rc(rr - 3 * u, t, rr, t + 3 * u), col);
        }
        _ => {}
    }
}

impl Skin for Amiga {
    fn name(&self) -> &'static str {
        "Amiga Workbench"
    }

    fn border(&self, scale: f32) -> i32 {
        px(4, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(20, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let frame = if f.active { BLUE } else { GREY };

        c.fill(rc(0, 0, f.w, cl.top), frame);
        c.fill(rc(0, cl.bottom, f.w, f.h), frame);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), frame);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), frame);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(full, u, if f.active { ORANGE } else { DARK_GREY }, BLACK);
            c.ring(
                inset(full, u),
                u,
                if f.active { BLUE } else { 0xC8C8C8 },
                frame,
            );
        }

        // Active Workbench title bars are white with thin ruling lines;
        // inactive ones are grey-blue.
        c.fill(bar, if f.active { WHITE } else { GREY });
        if f.active {
            let mut y = bar.top + 2 * u;
            while y + u < bar.bottom {
                c.fill(rc(bar.left + u, y, bar.right - u, y + u), 0xD0D0D0);
                y += 4 * u;
            }
        } else {
            c.fill(
                rc(bar.left, bar.top, bar.right, bar.top + u),
                if f.active { WHITE } else { 0x999999 },
            );
        }

        let btns = button_rects(f);
        let text_left = (bar.left + 6 * u).max(
            btns.iter()
                .map(|(_, r)| r.right)
                .max()
                .unwrap_or(bar.left - 2 * u)
                + 4 * u,
        );
        let text_right = bar.right - 6 * u;
        let font_px = (((bar.bottom - bar.top) as f32) * 0.52) as i32;
        let font = c.font("Microsoft Sans Serif", font_px.max(c.sc(11)), true);
        c.text(
            &font,
            rc(text_left, bar.top, text_right.max(text_left), bar.bottom),
            &f.title,
            if f.active { BLACK } else { 0x222222 },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_gadget(c, f, hit, r);
        }
    }
}
