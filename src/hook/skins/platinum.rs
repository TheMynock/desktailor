use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;

pub struct Platinum;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = bar.bottom - bar.top;
    let size = ((bh * 62) / 100).clamp(8 * u, 22 * u);
    let y0 = bar.top + (bh - size) / 2;
    // The Platinum close box sits alone on the far left.
    let close = rc(bar.left + 5 * u, y0, bar.left + 5 * u + size, y0 + size);
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        let x1 = bar.right - 5 * u;
        let max_r = rc(x1 - size, y0, x1, y0 + size);
        let min_r = rc(max_r.left - 3 * u - size, y0, max_r.left - 3 * u, y0 + size);
        v.push((Hit::Max, max_r));
        v.push((Hit::Min, min_r));
    }
    v
}

fn draw_box(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    let face = if down {
        0x8C8C8C
    } else if f.active {
        WHITE
    } else {
        0xE8E8E8
    };
    c.fill(r, face);
    c.frame(r, u, if enabled { BLACK } else { 0x9A9A9A });
    if !down && f.active && enabled {
        // A small inner highlight gives the Platinum box its depth.
        c.ring(inset(r, u), u, WHITE, 0x8C8C8C);
    }
    let col = if enabled { BLACK } else { 0x9A9A9A };
    let off = if down { u } else { 0 };
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2 + off;
    let cy = r.top + bh / 2 + off;
    let gs = (bh / 3).max(3 * u);
    match hit {
        Hit::Close => {
            // The classic Platinum close box is blank; a faint square shows
            // where it is on hover or press.
            if f.hover == Some(Hit::Close) || down {
                let s = gs / 2;
                c.frame(rc(cx - s, cy - s, cx + s, cy + s), u.max(1), 0x6E6E6E);
            }
        }
        Hit::Min => {
            c.fill(
                rc(cx - gs / 2, cy + gs / 3, cx + gs / 2, cy + gs / 3 + 2 * u),
                col,
            );
        }
        Hit::Max => {
            let s = gs.max(4 * u);
            c.frame(
                rc(cx - s / 2, cy - s / 2, cx + s / 2, cy + s / 2),
                u.max(1),
                col,
            );
        }
        _ => {}
    }
}

impl Skin for Platinum {
    fn name(&self) -> &'static str {
        "Mac OS 8 / 9"
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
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
        let face = if f.active { 0xDDDDDD } else { 0xE9E9E9 };

        c.fill(rc(0, 0, f.w, cl.top), face);
        c.fill(rc(0, cl.bottom, f.w, f.h), face);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), face);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), face);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.frame(full, u, if f.active { BLACK } else { 0x8A8A8A });
            c.ring(
                inset(full, u),
                u,
                if f.active { WHITE } else { 0xF4F4F4 },
                0xB0B0B0,
            );
        }
        // A one-pixel shadow under the title bar separates it from the body.
        c.fill(
            rc(bar.left, bar.bottom - u, bar.right, bar.bottom),
            if f.active { 0x6E6E6E } else { 0xA8A8A8 },
        );

        if f.active {
            let base_t = 0xEFEFEF;
            let base_b = 0xDCDCDC;
            c.gradient_v(bar, &[(base_t, 0.0), (base_b, 1.0)]);
            // Horizontal pinstripes, the Platinum signature.
            let mut y = bar.top + 2 * u;
            while y + u < bar.bottom - u {
                c.fill(
                    rc(bar.left + u, y, bar.right - u, y + u),
                    mix(base_t, 0x9E9E9E, 0.42),
                );
                y += 3 * u;
            }
        } else {
            c.fill(bar, 0xE8E8E8);
        }

        let btns = button_rects(f);
        let close_right = btns
            .iter()
            .find(|(h, _)| *h == Hit::Close)
            .map(|(_, r)| r.right)
            .unwrap_or(bar.left);
        let other_left = btns
            .iter()
            .filter(|(h, _)| *h != Hit::Close)
            .map(|(_, r)| r.left)
            .min()
            .unwrap_or(bar.right);
        let text_left = close_right + 8 * u;
        let text_right = other_left - 8 * u;
        let font_px = (((bar.bottom - bar.top) as f32) * 0.5) as i32;
        let font = c.font("Charcoal", font_px.max(c.sc(11)), true);
        // A light plate behind the title keeps the pinstripes from crossing it.
        if f.active {
            let tw = c.text_width(&font, &f.title) + 16 * u;
            let mid = (bar.left + bar.right) / 2;
            let l = (mid - tw / 2).max(text_left);
            let r = (mid + tw / 2).min(text_right.max(l));
            c.fill(rc(l, bar.top + u, r, bar.bottom - u), 0xF2F2F2);
        }
        c.text(
            &font,
            rc(text_left, bar.top, text_right.max(text_left), bar.bottom),
            &f.title,
            if f.active { BLACK } else { 0x8A8A8A },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_box(c, f, hit, r);
        }
    }
}
