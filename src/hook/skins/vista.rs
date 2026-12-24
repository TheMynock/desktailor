use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{title_icon, FrameInfo, Hit, Skin};

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;

pub struct Vista;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = ((bar.bottom - bar.top) - 4 * u).clamp(12 * u, 28 * u);
    let y0 = bar.top + 2 * u;
    let close_w = 42 * u;
    let other_w = 30 * u;
    let end = 6 * u;
    let close = rc(bar.right - end - close_w, y0, bar.right - end, y0 + bh);
    let max_r = rc(
        close.left - 2 * u - other_w,
        y0,
        close.left - 2 * u,
        y0 + bh,
    );
    let min_r = rc(
        max_r.left - 2 * u - other_w,
        y0,
        max_r.left - 2 * u,
        y0 + bh,
    );
    let mut v = vec![(Hit::Close, close)];
    if f.can_min || f.can_max {
        v.push((Hit::Max, max_r));
        v.push((Hit::Min, min_r));
    }
    v
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, col: u32, outline: u32) {
    let u = c.u();
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2;
    let cy = r.top + bh / 2;
    let gs = (bh * 3 / 5).max(6 * u);
    let th = (2 * u).max(1);
    let half = ((gs - th) / 2).max(2);
    let draw = |color: u32, dx: i32, dy: i32| {
        let rr = |x0: i32, y0: i32, x1: i32, y1: i32| rc(x0 + dx, y0 + dy, x1 + dx, y1 + dy);
        match hit {
            Hit::Close => c.cross(cx - th / 2 + dx, cy - th / 2 + dy, half, th, color),
            Hit::Min => {
                let w = (gs + u).max(5 * u);
                c.fill(
                    rr(cx - w / 2, cy + gs / 2 - th, cx + w / 2, cy + gs / 2),
                    color,
                );
            }
            Hit::Max => {
                if f.maximized {
                    let s = (gs * 3 / 4).max(4 * u);
                    let back = rr(cx + u, cy - gs / 2, cx + u + s, cy - gs / 2 + s);
                    c.frame(back, th, color);
                    let front = rr(cx - gs / 2, cy + u, cx - gs / 2 + s, cy + u + s);
                    c.frame(front, th, color);
                } else {
                    let l = cx - gs / 2;
                    let t = cy - gs / 2;
                    c.frame(rr(l, t, l + gs, t + gs), th, color);
                    c.fill(rr(l, t, l + gs, t + th + u / 2), color);
                }
            }
            _ => {}
        }
    };
    for (dx, dy) in [
        (-u, 0),
        (u, 0),
        (0, -u),
        (0, u),
        (-u, -u),
        (u, -u),
        (-u, u),
        (u, u),
    ] {
        draw(outline, dx, dy);
    }
    draw(col, 0, 0);
}

fn paint_button(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    let (top, mid, bot) = if !f.active {
        match hit {
            Hit::Close => (0xF2D4D2, 0xE0B5B2, 0xC79A97),
            _ => (0xE8EDF3, 0xD2DAE4, 0xB9C3CF),
        }
    } else if !enabled {
        (0xD2D9E2, 0xB8C2CE, 0x9FABB9)
    } else if hit == Hit::Close {
        if down {
            (0xD46A60, 0xB03C34, 0x86261F)
        } else {
            (0xF6B8B0, 0xE07065, 0xBA4036)
        }
    } else if down {
        (0x86A0BC, 0x5B7A9A, 0x405B7C)
    } else {
        (0xCEDCEB, 0x9DB4CC, 0x7189A4)
    };
    c.gradient_v(r, &[(top, 0.0), (mid, 0.45), (bot, 1.0)]);
    let edge = mix(bot, BLACK, 0.4);
    c.frame(r, u, edge);
    // Glossy top half, as on Vista's glass buttons.
    if !down {
        let gloss = rc(
            r.left + u,
            r.top + u,
            r.right - u,
            r.top + (r.bottom - r.top) / 2,
        );
        c.gradient_v(
            gloss,
            &[(mix(top, WHITE, 0.55), 0.0), (mix(mid, WHITE, 0.15), 1.0)],
        );
    }
    let glyph = if !enabled {
        0xC2CCD8
    } else if f.active {
        WHITE
    } else {
        0xF2F6FA
    };
    let outline = if f.active { 0x1B2B40 } else { 0x6A7A8D };
    draw_glyph(c, f, hit, r, glyph, outline);
}

impl Skin for Vista {
    fn name(&self) -> &'static str {
        "Windows Vista Aero"
    }

    fn border(&self, scale: f32) -> i32 {
        px(6, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(30, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let frame = if f.active { 0x4C7097 } else { 0xABB7C4 };

        c.fill(rc(0, 0, f.w, cl.top), frame);
        c.fill(rc(0, cl.bottom, f.w, f.h), frame);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), frame);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), frame);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.frame(full, u, if f.active { 0x14202E } else { 0x7C8794 });
            c.ring(
                inset(full, u),
                u,
                if f.active { 0xDCEBF9 } else { 0xF8FAFD },
                if f.active { 0x3E648C } else { 0x99A6B4 },
            );
        }

        // Tall glass title bar: dark blue glass when active, pale silver when not.
        if f.active {
            c.gradient_v(
                bar,
                &[
                    (0xCAE0F1, 0.0),
                    (0x95B7D4, 0.16),
                    (0x668EB3, 0.48),
                    (0x4C759B, 0.80),
                    (0x638AB0, 0.93),
                    (0x8CADCE, 1.0),
                ],
            );
        } else {
            c.gradient_v(
                bar,
                &[
                    (0xF1F5F9, 0.0),
                    (0xDCE6F0, 0.32),
                    (0xC5D3E0, 0.72),
                    (0xCFDBE6, 0.90),
                    (0xE2EAF2, 1.0),
                ],
            );
        }
        // A soft glass sheen along the upper third.
        let sheen_h = ((bar.bottom - bar.top) * 45 / 100).max(2 * u);
        c.fill(
            rc(bar.left, bar.top, bar.right, bar.top + u),
            if f.active { 0xEEF7FF } else { 0xFFFFFF },
        );
        c.gradient_v(
            rc(bar.left + u, bar.top + u, bar.right - u, bar.top + sheen_h),
            if f.active {
                &[(0xC4DDF1, 0.0), (0x8FB0D0, 1.0)]
            } else {
                &[(0xF8FAFC, 0.0), (0xDCE5EF, 1.0)]
            },
        );
        c.fill(
            rc(
                bar.left + u,
                bar.top + sheen_h,
                bar.right - u,
                bar.top + sheen_h + u,
            ),
            if f.active { 0x9ABAD8 } else { 0xD5DEE8 },
        );

        let btns = button_rects(f);
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 8 * u;
        let font_px = (((bar.bottom - bar.top) as f32) * 0.46) as i32;
        let font = c.font_smooth("Segoe UI", font_px.max(c.sc(12)), false);
        let bar_h = bar.bottom - bar.top;
        let mut text_left = bar.left + 10 * u;
        let isz = (bar_h * 2 / 3).clamp(10 * u, 22 * u);
        if let Some(ir) = title_icon(c, f, bar.left + 8 * u, bar.top + bar_h / 2, isz) {
            text_left = ir + 6 * u;
        }
        let tr = rc(
            text_left,
            bar.top,
            text_right.max(text_left + 1),
            bar.bottom,
        );
        if f.active {
            for (dx, dy) in [(-u, 0), (u, 0), (0, u), (u, u)] {
                let mut sh = tr;
                sh.left += dx;
                sh.right += dx;
                sh.top += dy;
                sh.bottom += dy;
                c.text(
                    &font,
                    sh,
                    &f.title,
                    0x10202F,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }
        c.text(
            &font,
            tr,
            &f.title,
            if f.active { WHITE } else { 0x2C3B4B },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            paint_button(c, f, hit, r);
        }
    }
}
