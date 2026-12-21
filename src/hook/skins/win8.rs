use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{title_icon, FrameInfo, Hit, Skin};

const WHITE: u32 = 0xFFFFFF;

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = (bar.bottom - bar.top).max(1);
    let bw = (bh * 2).max(44 * u);
    let close = rc(bar.right - bw, bar.top, bar.right, bar.top + bh);
    let max_r = rc(close.left - bw, bar.top, close.left, bar.top + bh);
    let min_r = rc(max_r.left - bw, bar.top, max_r.left, bar.top + bh);
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        v.push((Hit::Max, max_r));
        v.push((Hit::Min, min_r));
    }
    v
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, col: u32, under: u32) {
    let u = c.u();
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    let g = 10 * u;
    let t = u.max(1);
    let (l, top, rr, b) = (cx - g / 2, cy - g / 2, cx + g / 2, cy + g / 2);
    match hit {
        Hit::Close => c.cross(cx - t / 2, cy - t / 2, ((g - t) / 2).max(1), t, col),
        Hit::Min => c.fill(rc(l + t, cy - t / 2, rr - t, cy - t / 2 + t), col),
        Hit::Max => {
            if f.maximized {
                let s = g * 3 / 4;
                c.frame(rc(rr - s, top, rr, top + s), t, col);
                let front = rc(l, b - s, l + s, b);
                c.fill(front, under);
                c.frame(front, t, col);
            } else {
                c.frame(rc(l, top, rr, b), t, col);
            }
        }
        _ => {}
    }
}

/// Windows 8: the flat, solid-colour caption that followed Aero. A thin
/// accent-coloured frame, plain left title and flat wide caption buttons.
pub struct Win8;

impl Skin for Win8 {
    fn name(&self) -> &'static str {
        "Windows 8"
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(23, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let (face, edge, text, glyph) = if f.active {
            (0x2B5C8F, 0x1E4670, WHITE, WHITE)
        } else {
            (0x7B8794, 0x66717C, 0xE6EAEE, 0xE6EAEE)
        };
        let glyph_off = if f.active { 0x9FB7D2 } else { 0xB8C1CA };

        c.fill(rc(0, 0, f.w, cl.top), face);
        c.fill(rc(0, cl.bottom, f.w, f.h), face);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), face);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), face);

        if f.border > 0 && !f.maximized {
            c.frame(rc(0, 0, f.w, f.h), u, edge);
        }

        c.fill(bar, face);

        let btns = button_rects(f);
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 8 * u;
        let font = c.font_smooth("Segoe UI", px(12, f.scale).max(c.sc(11)), false);
        let bar_h = bar.bottom - bar.top;
        let mut text_left = bar.left + 10 * u;
        let isz = (bar_h - 8 * u).clamp(10 * u, 18 * u);
        if let Some(ir) = title_icon(c, f, bar.left + 8 * u, bar.top + bar_h / 2, isz) {
            text_left = ir + 6 * u;
        }
        c.text(
            &font,
            rc(
                text_left,
                bar.top,
                text_right.max(text_left + 1),
                bar.bottom,
            ),
            &f.title,
            text,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            let down = f.pressed == Some(hit);
            let hovered = f.hover == Some(hit);
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            let under = if hit == Hit::Close && (down || hovered) && enabled {
                let col = if down { 0xB01020 } else { 0xE81123 };
                c.fill(r, col);
                col
            } else if down && enabled {
                let col = mix(face, 0x000000, 0.22);
                c.fill(r, col);
                col
            } else if hovered && enabled {
                let col = mix(face, WHITE, 0.12);
                c.fill(r, col);
                col
            } else {
                face
            };
            let col = if !enabled {
                glyph_off
            } else if hit == Hit::Close && under != face {
                WHITE
            } else {
                glyph
            };
            draw_glyph(c, f, hit, r, col, under);
        }
    }
}
