use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;

pub struct Kde1;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = bar.bottom - bar.top;
    let d = ((bh * 62) / 100).clamp(8 * u, 28 * u);
    let y0 = bar.top + (bh - d) / 2;
    let gap = 4 * u;
    let x1 = bar.right - 6 * u;
    let close = rc(x1 - d, y0, x1, y0 + d);
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        let max_r = rc(close.left - gap - d, y0, close.left - gap, y0 + d);
        let min_r = rc(max_r.left - gap - d, y0, max_r.left - gap, y0 + d);
        v.push((Hit::Max, max_r));
        v.push((Hit::Min, min_r));
    }
    v
}

fn draw_ball(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    let radius = ((r.right - r.left) / 2 - u).max(2);
    let base = if !f.active || !enabled {
        0xB0B4B8
    } else {
        match hit {
            Hit::Close => 0xC0564E,
            Hit::Min => 0x6F8CAE,
            Hit::Max => 0x5D7A9E,
            _ => 0x808890,
        }
    };
    let base = if down { mix(base, BLACK, 0.3) } else { base };
    let (ox, oy) = if down { (u, u) } else { (0, 0) };
    // Bevel: a light ring at the top-left and a dark one at the bottom-right.
    c.circle(cx + ox, cy + oy, radius + u, mix(base, BLACK, 0.55));
    c.circle(cx + ox - u, cy + oy - u, radius, mix(base, WHITE, 0.35));
    c.circle(cx + ox, cy + oy, radius, base);
    if f.active && enabled && !down {
        c.circle(
            cx - radius / 3 + ox,
            cy - radius / 3 + oy,
            (radius / 4).max(1),
            mix(base, WHITE, 0.7),
        );
    }
    let col = if !enabled {
        0xD8D8D8
    } else if f.active {
        WHITE
    } else {
        0x3C4044
    };
    let g = (radius * 8 / 10).max(3);
    let th = u.max(1);
    match hit {
        Hit::Close => {
            c.cross(cx - th + ox, cy - th + oy, g / 2, 2 * th, col);
        }
        Hit::Min => {
            c.fill(
                rc(cx - g / 2 + ox, cy + oy, cx + g / 2 + ox, cy + 2 * th + oy),
                col,
            );
        }
        Hit::Max => {
            let s = g.max(4 * u);
            c.frame(
                rc(
                    cx - s / 2 + ox,
                    cy - s / 2 + oy,
                    cx + s / 2 + ox,
                    cy + s / 2 + oy,
                ),
                th,
                col,
            );
            c.fill(
                rc(
                    cx - s / 2 + ox,
                    cy - s / 2 + oy,
                    cx + s / 2 + ox,
                    cy - s / 2 + 2 * th + oy,
                ),
                col,
            );
        }
        _ => {}
    }
}

impl Skin for Kde1 {
    fn name(&self) -> &'static str {
        "KDE 1 / 2"
    }

    fn border(&self, scale: f32) -> i32 {
        px(4, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(22, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let face = 0xB8BCC0;

        c.fill(rc(0, 0, f.w, cl.top), face);
        c.fill(rc(0, cl.bottom, f.w, f.h), face);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), face);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), face);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(full, u, WHITE, 0x404448);
            c.ring(inset(full, u), u, 0xE4E6E8, 0x707478);
        }

        if f.active {
            c.gradient_v(bar, &[(0x7A96B8, 0.0), (0x6484AA, 0.45), (0x4B6C96, 1.0)]);
        } else {
            c.gradient_v(bar, &[(0xC0C4C8, 0.0), (0xACB0B6, 0.5), (0x9DA2A8, 1.0)]);
        }
        // A bright line along the top of the bar gives the KWM bevel.
        c.fill(
            rc(bar.left, bar.top, bar.right, bar.top + u),
            if f.active { 0xA8BFD8 } else { 0xD8DCE0 },
        );

        let btns = button_rects(f);
        let text_left = (bar.left + 6 * u).max(
            btns.iter()
                .map(|(_, r)| r.right)
                .max()
                .unwrap_or(bar.left - 2 * u)
                + 4 * u,
        );
        let text_right = bar.right - 6 * u;
        let font_px = (((bar.bottom - bar.top) as f32) * 0.5) as i32;
        let font = c.font_smooth("DejaVu Sans", font_px.max(c.sc(11)), true);
        let tr = rc(text_left, bar.top, text_right.max(text_left), bar.bottom);
        let mut sh = tr;
        sh.top += u;
        if f.active {
            c.text(
                &font,
                sh,
                &f.title,
                0x263A56,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        c.text(
            &font,
            tr,
            &f.title,
            if f.active { WHITE } else { 0x3C4044 },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_ball(c, f, hit, r);
        }
    }
}
