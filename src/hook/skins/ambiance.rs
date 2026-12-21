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

/// Ubuntu Ambiance: the dark charcoal Unity title bar with a centred light
/// title and round buttons on the left: an orange close button, then grey
/// minimize and maximize buttons with dark glyphs.
pub struct Ambiance;

impl Skin for Ambiance {
    fn name(&self) -> &'static str {
        "Ubuntu Ambiance"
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
        let frame = if f.active { 0x3D3B37 } else { 0x55524D };

        c.fill(rc(0, 0, f.w, cl.top), frame);
        c.fill(rc(0, cl.bottom, f.w, f.h), frame);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), frame);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), frame);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(
                full,
                u,
                if f.active { 0x5B5853 } else { 0x6A6762 },
                if f.active { 0x1B1A18 } else { 0x33312E },
            );
            c.ring(
                rc(full.left + u, full.top + u, full.right - u, full.bottom - u),
                u,
                if f.active { 0x4B4944 } else { 0x5E5C57 },
                if f.active { 0x2A2825 } else { 0x3E3C38 },
            );
        }

        if f.active {
            c.gradient_v(
                bar,
                &[
                    (0x5C5A53, 0.0),
                    (0x4E4C46, 0.35),
                    (0x474540, 0.7),
                    (0x413F3B, 1.0),
                ],
            );
            c.fill(rc(bar.left, bar.top, bar.right, bar.top + u), 0x66635C);
        } else {
            c.gradient_v(bar, &[(0x4F4D47, 0.0), (0x464440, 0.5), (0x3E3C38, 1.0)]);
            c.fill(rc(bar.left, bar.top, bar.right, bar.top + u), 0x5B5953);
        }

        let btns = button_rects(f);
        let btn_right = btns.iter().map(|(_, r)| r.right).max().unwrap_or(bar.left);
        let text_left = btn_right + 4 * u;
        let text_right = bar.right - 8 * u;
        let font = c.font_smooth("Segoe UI", px(12, f.scale).max(c.sc(11)), true);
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
                0x1A1917,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        c.text(
            &font,
            tr,
            &f.title,
            if f.active { 0xF2F1EF } else { 0xA9A6A1 },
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
            let close = *hit == Hit::Close;
            let cx = (r.left + r.right) / 2 + if down { u } else { 0 };
            let cy = (r.top + r.bottom) / 2 + if down { u } else { 0 };
            let radius = ((r.bottom - r.top - 7 * u).clamp(12 * u, 21 * u)) / 2;
            let (ring, top, bot, glyph) = if !f.active {
                if close {
                    (0x4A2E25, 0x9A6352, 0x7A4738, 0x3A1D13)
                } else {
                    (0x45433E, 0x75736E, 0x5E5C57, 0x2A2825)
                }
            } else if !enabled {
                if close {
                    (0x4A2E25, 0x9A6352, 0x7A4738, 0x5E3A2C)
                } else {
                    (0x3A3835, 0x6E6C67, 0x585651, 0x4E4C48)
                }
            } else if close {
                if down {
                    (0x53271A, 0xCF5E37, 0xA9461F, 0x3E1A0E)
                } else if hovered {
                    (0x5B2B1D, 0xFA8E68, 0xD86338, 0x4A2011)
                } else {
                    (0x5B2B1D, 0xEE7B54, 0xC8542C, 0x4A2011)
                }
            } else if down {
                (0x2E2C29, 0x605E59, 0x7E7C77, 0x242220)
            } else if hovered {
                (0x2E2C29, 0x9C9A94, 0x75736E, 0x2E2C29)
            } else {
                (0x2E2C29, 0x8C8A84, 0x63615C, 0x35332F)
            };
            orb(c, cx, cy, radius, ring, top, bot);
            draw_glyph(c, f, *hit, cx, cy, glyph, mix(top, bot, 0.45));
        }
    }
}
