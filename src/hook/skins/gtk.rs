use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit};

pub struct Palette {
    pub top: u32,
    pub upper: u32,
    pub lower: u32,
    pub bottom: u32,
    pub line: u32,
    pub border: u32,
    pub text: u32,
    pub text_inactive: u32,
    pub glyph: u32,
    pub glyph_inactive: u32,
    pub glyph_disabled: u32,
    pub pressed: u32,
}

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

// A small plain button cell. elementary puts close, minimize, maximize on the
// left; GNOME puts minimize, maximize, close on the right.
fn button_rects(f: &FrameInfo, left: bool) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = bar.bottom - bar.top;
    let bs = bh.clamp(14 * u, 24 * u);
    let y0 = bar.top + (bh - bs) / 2;
    let step = bs;
    let mut slots: Vec<Hit> = Vec::new();
    if left {
        slots.push(Hit::Close);
        if f.can_min {
            slots.push(Hit::Min);
        }
        if f.can_max {
            slots.push(Hit::Max);
        }
    } else {
        if f.can_min {
            slots.push(Hit::Min);
        }
        if f.can_max {
            slots.push(Hit::Max);
        }
        slots.push(Hit::Close);
    }
    let mut v = Vec::new();
    let mut x = if left {
        bar.left + 2 * u
    } else {
        bar.right - 2 * u - bs * slots.len() as i32
    };
    for hit in slots {
        v.push((hit, rc(x, y0, x + bs, y0 + bs)));
        x += step;
    }
    v
}

pub fn buttons(f: &FrameInfo, left: bool) -> Vec<(Hit, RECT)> {
    button_rects(f, left)
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, col: u32) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let off = if down { u } else { 0 };
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2 + off;
    let cy = r.top + bh / 2 + off;
    let th = (2 * u).max(1);
    let gs = (8 * u).max(5);
    let half = ((gs - th) / 2).max(1);
    match hit {
        Hit::Close => c.cross(cx - th / 2, cy - th / 2, half, th, col),
        Hit::Min => {
            c.fill(
                rc(cx - gs / 2, cy - th / 2, cx + gs / 2, cy + th - th / 2),
                col,
            );
        }
        Hit::Max => {
            c.fill(
                rc(cx - gs / 2, cy - th / 2, cx + gs / 2, cy + th - th / 2),
                col,
            );
            c.fill(
                rc(cx - th / 2, cy - gs / 2, cx + th - th / 2, cy + gs / 2),
                col,
            );
        }
        _ => {}
    }
}

pub fn paint(c: &Canvas, f: &FrameInfo, left: bool, p: &Palette) {
    let u = c.u();
    let cl = f.client;
    let bar = f.bar();

    // The whole frame ring uses the border colour. Windows keeps 3-4 px for
    // the frame at 125% scale, so the ring must cover all of it: a thinner
    // frame left a pale edge above and beside the grey bar.
    c.fill(rc(0, 0, f.w, cl.top), p.border);
    c.fill(rc(0, cl.bottom, f.w, f.h), p.border);
    c.fill(rc(0, cl.top, cl.left, cl.bottom), p.border);
    c.fill(rc(cl.right, cl.top, f.w, cl.bottom), p.border);

    // Pale silver title bar, like elementary's older window chrome.
    c.gradient_v(
        bar,
        &[
            (p.top, 0.0),
            (p.upper, 0.18),
            (p.lower, 0.72),
            (p.bottom, 1.0),
        ],
    );
    c.fill(rc(bar.left, bar.bottom - u, bar.right, bar.bottom), p.line);

    let btns = button_rects(f, left);
    for (hit, r) in &btns {
        if f.pressed == Some(*hit) {
            c.fill(inset(*r, 2 * u), p.pressed);
        }
    }

    // Keep the title centred in the window, with room for the buttons on both
    // sides so a long title never runs under them.
    let bs = btns
        .first()
        .map(|(_, r)| r.bottom - r.top)
        .unwrap_or(px(22, f.scale));
    let margin = 2 * u + bs * 3 + 5 * u;
    let (mut tl, mut tr) = (bar.left + margin, bar.right - margin);
    if tr - tl < 8 * u {
        tl = bar.left + 4 * u;
        tr = bar.right - 4 * u;
    }
    let px = (((bar.bottom - bar.top) as f32) * 0.5) as i32;
    let font = c.font_smooth("Segoe UI", px.max(c.sc(12)), false);
    c.text(
        &font,
        rc(tl, bar.top, tr.max(tl), bar.bottom),
        &f.title,
        if f.active { p.text } else { p.text_inactive },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );

    for (hit, r) in btns {
        let enabled = match hit {
            Hit::Min => f.can_min,
            Hit::Max => f.can_max,
            _ => true,
        };
        let col = if !f.active {
            p.glyph_inactive
        } else if !enabled {
            p.glyph_disabled
        } else if f.pressed == Some(hit) {
            p.text
        } else {
            p.glyph
        };
        draw_glyph(c, f, hit, r, col);
    }
}
