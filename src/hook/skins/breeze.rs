use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const WHITE: u32 = 0xFFFFFF;

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = (bar.bottom - bar.top).max(1);
    let bw = 34 * u;
    let close = rc(
        bar.right - 4 * u - bw,
        bar.top,
        bar.right - 4 * u,
        bar.top + bh,
    );
    let max_r = rc(close.left - bw, bar.top, close.left, bar.top + bh);
    let min_r = rc(max_r.left - bw, bar.top, max_r.left, bar.top + bh);
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        v.push((Hit::Max, max_r));
        v.push((Hit::Min, min_r));
    }
    v
}

/// A thin chevron: down for minimize, up for maximize.
fn chevron(c: &Canvas, cx: i32, cy: i32, half: i32, t: i32, col: u32, down: bool) {
    let half = half.max(2);
    for i in -half..=half {
        let k = i.abs();
        let y = if down {
            cy - half / 2 + k
        } else {
            cy + half / 2 - k
        };
        c.fill(rc(cx + i, y, cx + i + t, y + t), col);
    }
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, col: u32) {
    let u = c.u();
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    let t = (u * 3 / 2).max(1);
    match hit {
        Hit::Close => c.cross(cx - t / 2, cy - t / 2, 4 * u, t, col),
        Hit::Min => chevron(c, cx, cy, 5 * u, t, col, true),
        Hit::Max => {
            if f.maximized {
                chevron(c, cx, cy - 2 * u, 3 * u, t, col, false);
                chevron(c, cx, cy + 2 * u, 3 * u, t, col, true);
            } else {
                chevron(c, cx, cy, 5 * u, t, col, false);
            }
        }
        _ => {}
    }
}

/// KDE Breeze: a light, flat plasma title bar with a centred dark title and
/// thin line glyphs: a down chevron, an up chevron and a cross. A round
/// coloured disc marks the hovered or pressed button.
pub struct Breeze;

impl Skin for Breeze {
    fn name(&self) -> &'static str {
        "KDE Breeze"
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(28, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let face = if f.active { 0xDEE0E2 } else { 0xECEEEF };
        let line = if f.active { 0xC4C7CA } else { 0xD3D6D9 };
        let text = if f.active { 0x232629 } else { 0x8A8F94 };
        let glyph = if f.active { 0x4B4E51 } else { 0x8F9499 };
        let glyph_off = if f.active { 0xB9BDC0 } else { 0xC7CBCE };

        c.fill(rc(0, 0, f.w, cl.top), face);
        c.fill(rc(0, cl.bottom, f.w, f.h), face);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), face);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), face);

        if f.border > 0 && !f.maximized {
            c.frame(rc(0, 0, f.w, f.h), u, line);
        }

        c.fill(bar, face);
        c.fill(
            rc(bar.left, bar.top, bar.right, bar.top + u),
            if f.active { 0xFDFDFD } else { 0xF4F5F6 },
        );
        c.fill(rc(bar.left, bar.bottom - u, bar.right, bar.bottom), line);

        let btns = button_rects(f);
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 4 * u;
        let font = c.font_smooth("Segoe UI", px(12, f.scale).max(c.sc(11)), true);
        c.text(
            &font,
            rc(
                bar.left + 8 * u,
                bar.top,
                text_right.max(bar.left + 8 * u + 1),
                bar.bottom,
            ),
            &f.title,
            text,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            let down = f.pressed == Some(hit);
            let hovered = f.hover == Some(hit);
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            let cx = (r.left + r.right) / 2;
            let cy = (r.top + r.bottom) / 2;
            let radius = ((r.bottom - r.top) * 36 / 100).max(6 * u);
            let hot = (hovered || down) && enabled;
            if hot {
                let base = if hit == Hit::Close {
                    0xDA4453
                } else {
                    0x3DAEE9
                };
                let col = if down {
                    mix(base, 0x000000, 0.22)
                } else {
                    base
                };
                c.circle(cx, cy, radius, col);
            }
            let col = if !enabled {
                glyph_off
            } else if hot {
                WHITE
            } else {
                glyph
            };
            draw_glyph(c, f, hit, r, col);
        }
    }
}
