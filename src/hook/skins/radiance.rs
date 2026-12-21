use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

/// The round Unity buttons sit on the left, in the order close, minimize,
/// maximize. Each rect spans the bar height so the whole column is clickable.
fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = (bar.bottom - bar.top).max(1);
    let d = (bh - 7 * u).clamp(12 * u, 21 * u);
    let pitch = d + 3 * u;
    let left = bar.left + 6 * u;
    let slot = |i: i32| {
        let x0 = left + i * pitch;
        rc(x0 - u, bar.top, x0 + d + u, bar.bottom)
    };
    let mut v = vec![(Hit::Close, slot(0))];
    if f.can_min || f.can_max {
        v.push((Hit::Min, slot(1)));
        v.push((Hit::Max, slot(2)));
    }
    v
}

fn orb(c: &Canvas, cx: i32, cy: i32, r: i32, ring: u32, top: u32, bot: u32) {
    let u = c.u();
    c.circle(cx, cy, r + u, ring);
    let r0 = r.max(1);
    for i in 0..=r0 {
        let t = i as f32 / r0 as f32;
        let col = mix(bot, top, (t * 1.15).clamp(0.0, 1.0));
        c.circle(cx, cy - (r0 - i) / 5, r0 - i, col);
    }
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, cx: i32, cy: i32, col: u32, under: u32) {
    let u = c.u();
    let g = 8 * u;
    let t = (2 * u).max(1);
    let (l, top, rr, b) = (cx - g / 2, cy - g / 2, cx + g / 2, cy + g / 2);
    match hit {
        Hit::Close => c.cross(cx - t / 2, cy - t / 2, ((g - 1) / 2).max(1), t, col),
        Hit::Min => c.fill(rc(l + u, cy - t / 2, rr - u, cy - t / 2 + t), col),
        Hit::Max => {
            if f.maximized {
                let s = g * 3 / 4;
                let back = rc(rr - s, top, rr, top + s);
                c.frame(back, t, col);
                let front = rc(l, b - s, l + s, b);
                c.fill(front, under);
                c.frame(front, t, col);
            } else {
                c.frame(rc(l + u / 2, top + u / 2, rr - u / 2, b - u / 2), t, col);
            }
        }
        _ => {}
    }
}

/// Ubuntu Radiance: the light companion to Ambiance. A warm light grey
/// caption with a dark title, and round dark grey buttons on the left with
/// light glyphs. All three buttons share the same grey, including close.
pub struct Radiance;

impl Skin for Radiance {
    fn name(&self) -> &'static str {
        "Ubuntu Radiance"
    }

    fn border(&self, scale: f32) -> i32 {
        px(3, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(26, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let frame = if f.active { 0xD2CEC9 } else { 0xDFDBD6 };

        c.fill(rc(0, 0, f.w, cl.top), frame);
        c.fill(rc(0, cl.bottom, f.w, f.h), frame);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), frame);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), frame);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(
                full,
                u,
                if f.active { 0xF5F3F0 } else { 0xF8F7F5 },
                if f.active { 0x8A8680 } else { 0x9D9994 },
            );
            c.ring(
                rc(full.left + u, full.top + u, full.right - u, full.bottom - u),
                u,
                if f.active { 0xE6E2DE } else { 0xEEEAE6 },
                if f.active { 0xB0ACA6 } else { 0xBFBBB5 },
            );
        }

        if f.active {
            c.gradient_v(
                bar,
                &[
                    (0xF1EFEC, 0.0),
                    (0xE7E4E0, 0.12),
                    (0xE0DCD8, 0.5),
                    (0xD8D4CF, 0.88),
                    (0xD3CFCA, 1.0),
                ],
            );
            c.fill(rc(bar.left, bar.top, bar.right, bar.top + u), 0xFBFAF8);
        } else {
            c.gradient_v(bar, &[(0xF6F4F2, 0.0), (0xECE9E6, 0.5), (0xE3E0DC, 1.0)]);
            c.fill(rc(bar.left, bar.top, bar.right, bar.top + u), 0xFDFCFB);
        }

        let btns = button_rects(f);
        let btn_right = btns.iter().map(|(_, r)| r.right).max().unwrap_or(bar.left);
        let text_left = btn_right + 4 * u;
        let text_right = bar.right - 8 * u;
        let font = c.font_smooth("Segoe UI", px(12, f.scale).max(c.sc(11)), true);
        c.text(
            &font,
            rc(
                text_left,
                bar.top,
                text_right.max(text_left + 1),
                bar.bottom,
            ),
            &f.title,
            if f.active { 0x2E2C2A } else { 0x908C87 },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in &btns {
            let down = f.pressed == Some(*hit);
            let hovered = f.hover == Some(*hit);
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            let cx = (r.left + r.right) / 2 + if down { u } else { 0 };
            let cy = (r.top + r.bottom) / 2 + if down { u } else { 0 };
            let radius = ((r.bottom - r.top - 7 * u).clamp(12 * u, 21 * u)) / 2;
            let (ring, top, bot, glyph) = if !f.active {
                if !enabled {
                    (0x6A6763, 0x84817D, 0x6E6B67, 0xB4B1AD)
                } else {
                    (0x5A5753, 0x8F8C88, 0x74716D, 0xD6D4D0)
                }
            } else if !enabled {
                (0x6E6B67, 0x7E7B77, 0x6A6763, 0xA8A5A1)
            } else if down {
                (0x2C2A28, 0x595652, 0x6B6864, 0xE2E0DD)
            } else if hovered {
                (0x2C2A28, 0x908D89, 0x64615E, 0xFFFFFF)
            } else {
                (0x2C2A28, 0x817E7A, 0x555350, 0xECEAE7)
            };
            orb(c, cx, cy, radius, ring, top, bot);
            draw_glyph(c, f, *hit, cx, cy, glyph, mix(top, bot, 0.45));
        }
    }
}
