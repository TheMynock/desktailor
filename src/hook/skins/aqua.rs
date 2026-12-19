use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;

pub struct Aqua;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = bar.bottom - bar.top;
    let radius = ((bh * 25) / 100).max(4 * u);
    let cy = bar.top + bh / 2;
    let gap = 2 * radius + 4 * u;
    let first = bar.left + 8 * u + radius;
    let rect = |cx: i32| {
        rc(
            cx - radius - u,
            cy - radius - u,
            cx + radius + u + 1,
            cy + radius + u + 1,
        )
    };
    let mut v = vec![(Hit::Close, rect(first))];
    if f.can_min || f.can_max {
        // Mac traffic lights, left to right: close, minimize, zoom.
        v.push((Hit::Min, rect(first + gap)));
        v.push((Hit::Max, rect(first + 2 * gap)));
    }
    v
}

fn circle_centre(r: RECT) -> (i32, i32) {
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn draw_light(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let (cx, cy) = circle_centre(r);
    let radius = (r.right - r.left) / 2 - u;
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    let down = f.pressed == Some(hit);
    let base = if !f.active || !enabled {
        0xC5C9CE
    } else {
        match hit {
            Hit::Close => 0xFF5F57,
            Hit::Min => 0xFEBC2E,
            Hit::Max => 0x28C840,
            _ => 0xC5C9CE,
        }
    };
    let base = if down { mix(base, BLACK, 0.25) } else { base };
    let (ox, oy) = if down { (u, u) } else { (0, 0) };
    // A soft ring under the light gives it the Aqua shine.
    c.circle(cx + ox, cy + oy, radius + u, mix(base, BLACK, 0.25));
    c.circle(cx + ox, cy + oy, radius, base);
    if f.active && enabled && !down {
        c.circle(
            cx - radius / 3 + ox,
            cy - radius / 3 + oy,
            (radius / 3).max(1),
            mix(base, WHITE, 0.55),
        );
        c.circle(
            cx - radius / 2 + ox,
            cy - radius / 2 + oy,
            (radius / 5).max(1),
            WHITE,
        );
    }
    // On a pressed light show a small dark glyph, as Aqua did.
    if down && f.active && enabled {
        let g = (radius * 7 / 10).max(4);
        let th = u.max(1);
        match hit {
            Hit::Close => {
                c.cross(cx - th, cy - th, g / 2, th * 2, mix(base, BLACK, 0.65));
            }
            Hit::Min => {
                c.fill(
                    rc(cx - g / 2, cy, cx + g / 2, cy + th),
                    mix(base, BLACK, 0.65),
                );
            }
            Hit::Max => {
                c.frame(
                    rc(cx - g / 2, cy - g / 2, cx + g / 2, cy + g / 2),
                    th,
                    mix(base, BLACK, 0.65),
                );
            }
            _ => {}
        }
    }
}

impl Skin for Aqua {
    fn name(&self) -> &'static str {
        "Mac OS X Aqua"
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

        c.fill(rc(0, 0, f.w, cl.top), 0xD8DBDF);
        c.fill(rc(0, cl.bottom, f.w, f.h), 0xD8DBDF);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), 0xD8DBDF);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), 0xD8DBDF);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.frame(full, u, if f.active { 0x61666D } else { 0x9A9FA6 });
            c.ring(
                inset(full, u),
                u,
                if f.active { 0xF2F3F4 } else { WHITE },
                if f.active { 0x8A9099 } else { 0xB8BCC2 },
            );
        }

        if f.active {
            c.gradient_v(
                bar,
                &[
                    (0xECEDEF, 0.0),
                    (0xD8DBDF, 0.25),
                    (0xC2C6CC, 0.55),
                    (0xCED1D6, 0.80),
                    (0xE8E9EB, 1.0),
                ],
            );
            // Subtle horizontal pinstripes of classic Aqua.
            let mut y = bar.top + 2 * u;
            while y + u < bar.bottom {
                c.fill(rc(bar.left + u, y, bar.right - u, y + u), 0xD3D7DC);
                y += 3 * u;
            }
        } else {
            c.gradient_v(
                bar,
                &[
                    (0xF6F6F7, 0.0),
                    (0xE9EAEC, 0.35),
                    (0xDDE0E3, 0.7),
                    (0xEDEEEF, 1.0),
                ],
            );
        }
        c.fill(
            rc(bar.left, bar.top, bar.right, bar.top + u),
            if f.active { WHITE } else { 0xFBFBFC },
        );

        let btns = button_rects(f);
        let text_left = btns
            .iter()
            .map(|(_, r)| r.right + 3 * u)
            .max()
            .unwrap_or(bar.left)
            + 4 * u;
        let px = (((bar.bottom - bar.top) as f32) * 0.48) as i32;
        let font = c.font_smooth("Segoe UI", px.max(c.sc(12)), true);
        let tr = rc(text_left, bar.top, bar.right - 6 * u, bar.bottom);
        let mut sh = tr;
        sh.top += u;
        c.text(
            &font,
            sh,
            &f.title,
            WHITE,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        c.text(
            &font,
            tr,
            &f.title,
            if f.active { 0x1B1B1D } else { 0x74777C },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_light(c, f, hit, r);
        }
    }
}
