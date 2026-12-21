use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{title_icon, FrameInfo, Hit, Skin};

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;

pub struct WinXp;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bar_h = bar.bottom - bar.top;
    let bs = (bar_h - 4 * u).clamp(10 * u, 21 * u);
    let y0 = bar.top + (bar_h - bs) / 2;
    let x_close = bar.right - 3 * u - bs;
    let mut v = vec![(Hit::Close, rc(x_close, y0, x_close + bs, y0 + bs))];
    if f.can_min || f.can_max {
        let x_max = x_close - 2 * u - bs;
        let x_min = x_max - bs;
        v.push((Hit::Max, rc(x_max, y0, x_max + bs, y0 + bs)));
        v.push((Hit::Min, rc(x_min, y0, x_min + bs, y0 + bs)));
    }
    v
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, down: bool) {
    let u = c.u();
    let off = if down { u } else { 0 };
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2 + off;
    let cy = r.top + bh / 2 + off;
    let gs = (bh * 9 / 16).max(5 * u);
    let th = (2 * u).max(1);
    let (l, t, rr, b) = (cx - gs / 2, cy - gs / 3, cx + gs / 2, cy + gs / 2);
    let shadow = mix(BLACK, 0x000040, 0.4);
    let draw = |col: u32, dx: i32, dy: i32| {
        let r = |x0: i32, y0: i32, x1: i32, y1: i32| rc(x0 + dx, y0 + dy, x1 + dx, y1 + dy);
        match hit {
            Hit::Close => {
                c.cross(
                    cx - th / 2 + dx,
                    cy - th / 2 + dy,
                    (gs / 2 - u).max(1),
                    th,
                    col,
                );
            }
            Hit::Min => {
                c.fill(r(l, b - 2 * u, l + gs * 5 / 9, b), col);
            }
            Hit::Max => {
                if f.maximized {
                    let s = gs * 3 / 4;
                    c.frame(r(rr - s, t, rr, t + s), u, col);
                    c.frame(r(l, b - s, l + s, b), u, col);
                } else {
                    c.frame(r(l, t, rr, b), u, col);
                    c.fill(r(l, t, rr, t + 2 * u), col);
                }
            }
            _ => {}
        }
    };
    // A small dark shadow under the white glyph gives the Luna look.
    draw(shadow, off + u, off + u);
    draw(WHITE, off, off);
}

fn draw_button(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    let rect = if down { inset(r, 1) } else { r };
    let (top, mid, bot) = if !f.active {
        match hit {
            Hit::Close => (0xD79B9E, 0xC98A8D, 0xB57478),
            _ => (0x8FA9E6, 0x7E97D6, 0x6D84C4),
        }
    } else if !enabled {
        (0xB7B7B7, 0xA0A0A0, 0x8A8A8A)
    } else if hit == Hit::Close {
        if down {
            (0xB6382F, 0x9C2B24, 0x7E211B)
        } else {
            (0xF29A90, 0xE05A50, 0xB93930)
        }
    } else if down {
        (0x6F8FD8, 0x3460C8, 0x2549A6)
    } else {
        (0x8EB4FA, 0x4375DF, 0x2B58C4)
    };
    c.fill(rect, mid);
    c.gradient_v(rect, &[(top, 0.0), (mid, 0.45), (bot, 1.0)]);
    c.ring(rect, u, mix(top, WHITE, 0.45), mix(bot, BLACK, 0.35));
    if !down {
        // Thin highlight near the top edge.
        c.fill(
            rc(
                rect.left + 2 * u,
                rect.top + u,
                rect.right - 2 * u,
                rect.top + 2 * u,
            ),
            mix(top, WHITE, 0.5),
        );
    }
    draw_glyph(c, f, hit, rect, down);
}

impl Skin for WinXp {
    fn name(&self) -> &'static str {
        "Windows XP Luna"
    }

    fn border(&self, scale: f32) -> i32 {
        px(4, scale)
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

        let border_col = if f.active { 0x0054E3 } else { 0x7A96D6 };
        c.fill(rc(0, 0, f.w, cl.top), border_col);
        c.fill(rc(0, cl.bottom, f.w, f.h), border_col);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), border_col);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), border_col);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.frame(full, u, if f.active { 0x003C9D } else { 0x627FBE });
            c.ring(
                inset(full, u),
                u,
                if f.active { 0x2E7BEA } else { 0x9CB2E2 },
                if f.active { 0x003399 } else { 0x5472B4 },
            );
        }

        if f.active {
            c.gradient_v(
                bar,
                &[
                    (0x0A3FD0, 0.0),
                    (0x3D95FF, 0.09),
                    (0x2A6AE0, 0.32),
                    (0x235BD8, 0.62),
                    (0x1C4BBE, 0.90),
                    (0x0E38A2, 1.0),
                ],
            );
        } else {
            c.gradient_v(
                bar,
                &[
                    (0x8CA9E8, 0.0),
                    (0xAEC4F1, 0.09),
                    (0x88A5E2, 0.55),
                    (0x6D89C9, 1.0),
                ],
            );
        }
        // A light lip along the top of the plastic title bar.
        c.fill(
            rc(bar.left, bar.top, bar.right, bar.top + u),
            if f.active { 0x62A5FF } else { 0xBDD0F3 },
        );

        let btns = button_rects(f);
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 3 * u;
        let px = (((bar.bottom - bar.top) as f32) * 0.47) as i32;
        let font = c.font_smooth("Trebuchet MS", px.max(c.sc(12)), true);
        let bar_h = bar.bottom - bar.top;
        let mut text_left = bar.left + 5 * u;
        let isz = (bar_h - 7 * u).clamp(10 * u, 20 * u);
        if let Some(ir) = title_icon(c, f, bar.left + 4 * u, bar.top + bar_h / 2, isz) {
            text_left = ir + 4 * u;
        }
        let tr = rc(
            text_left,
            bar.top,
            text_right.max(text_left + 1),
            bar.bottom,
        );
        let shadow = if f.active { 0x0A2C7A } else { 0x5C75AD };
        let mut sh = tr;
        sh.left += u;
        sh.top += u;
        c.text(
            &font,
            sh,
            &f.title,
            shadow,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        c.text(
            &font,
            tr,
            &f.title,
            if f.active { WHITE } else { 0xF0F4FF },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_button(c, f, hit, r);
        }
    }
}
