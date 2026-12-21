use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{title_icon, FrameInfo, Hit, Skin};

const WHITE: u32 = 0xFFFFFF;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bw = 28 * u;
    let close = rc(bar.right - bw, bar.top, bar.right, bar.bottom);
    let max_r = rc(close.left - bw, bar.top, close.left, bar.bottom);
    let min_r = rc(max_r.left - bw, bar.top, max_r.left, bar.bottom);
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
        Hit::Min => c.fill(rc(l + t, cy, rr - t, cy + t), col),
        Hit::Max => {
            if f.maximized {
                let s = g * 3 / 4;
                c.frame(rc(rr - s, top, rr, top + s), t, col);
                let front = rc(l, b - s, l + s, b);
                c.fill(front, under);
                c.frame(front, t, col);
            } else {
                c.frame(rc(l, top, rr, b), t, col);
                c.fill(rc(l, top, rr, top + t + u / 2), col);
            }
        }
        _ => {}
    }
}

/// Windows Longhorn (Plex): the all-blue concept style from the early
/// Longhorn builds. A deep blue glass caption with the title centred and
/// buttons that sit inside the bar.
pub struct Longhorn;

impl Skin for Longhorn {
    fn name(&self) -> &'static str {
        "Windows Longhorn"
    }

    fn border(&self, scale: f32) -> i32 {
        px(4, scale)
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

        let frame = if f.active { 0x1C4A86 } else { 0xA7B6C8 };
        c.fill(rc(0, 0, f.w, cl.top), frame);
        c.fill(rc(0, cl.bottom, f.w, f.h), frame);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), frame);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), frame);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(
                full,
                u,
                if f.active { 0x12305B } else { 0x7E8DA0 },
                if f.active { 0x0D2549 } else { 0x8D9CAF },
            );
            c.ring(
                inset(full, u),
                u,
                if f.active { 0x6CA2DD } else { 0xDCE5EF },
                if f.active { 0x143A6C } else { 0xB4C2D3 },
            );
        }

        let face = if f.active { 0x245CA8 } else { 0xC8D4E3 };
        if f.active {
            c.gradient_v(
                bar,
                &[
                    (0x6BA5E8, 0.0),
                    (0x3E7BC7, 0.22),
                    (0x245CA8, 0.55),
                    (0x184586, 0.85),
                    (0x1C4E93, 1.0),
                ],
            );
            c.fill(rc(bar.left, bar.top, bar.right, bar.top + u), 0x93BFF2);
            let sheen_h = ((bar.bottom - bar.top) * 42 / 100).max(2 * u);
            c.fill(
                rc(bar.left + u, bar.top + u, bar.right - u, bar.top + sheen_h),
                0x5A94DB,
            );
        } else {
            c.gradient_v(bar, &[(0xE6EDF5, 0.0), (0xCFDBE9, 0.4), (0xB6C5D8, 1.0)]);
        }

        let btns = button_rects(f);
        for (hit, r) in &btns {
            let down = f.pressed == Some(*hit);
            let hovered = f.hover == Some(*hit);
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            if *hit == Hit::Close && (down || hovered) && enabled {
                let col = if down { 0xA82E24 } else { 0xD44B3C };
                c.fill(*r, col);
            } else if down && enabled {
                c.fill(*r, mix(face, 0x000000, 0.28));
            } else if hovered && enabled {
                c.fill(*r, mix(face, WHITE, if f.active { 0.16 } else { 0.1 }));
            }
            // The thin seam between two buttons.
            c.fill(
                rc(r.left, r.top + 2 * u, r.left + u, r.bottom - 2 * u),
                if f.active { 0x163C72 } else { 0x97A8BA },
            );
        }
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 6 * u;
        let bar_h = bar.bottom - bar.top;
        let isz = (bar_h - 10 * u).clamp(10 * u, 20 * u);
        let _ = title_icon(c, f, bar.left + 8 * u, bar.top + bar_h / 2, isz);
        let text_left = bar.left + 8 * u;
        let font = c.font_smooth("Segoe UI", px(13, f.scale).max(c.sc(11)), true);
        let tr = rc(
            text_left,
            bar.top,
            text_right.max(text_left + 1),
            bar.bottom,
        );
        if f.active {
            let mut sh = tr;
            sh.top += u;
            c.text(
                &font,
                sh,
                &f.title,
                0x0E2A55,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        c.text(
            &font,
            tr,
            &f.title,
            if f.active { WHITE } else { 0x38495C },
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
            let under = if hit == Hit::Close && (down || hovered) && enabled {
                if down {
                    0xA82E24
                } else {
                    0xD44B3C
                }
            } else {
                face
            };
            let col = if !enabled {
                if f.active {
                    0x7F9DC4
                } else {
                    0xDCE4EE
                }
            } else if f.active || hit == Hit::Close {
                WHITE
            } else {
                0x2C3E52
            };
            draw_glyph(c, f, hit, r, col, under);
        }
    }
}
