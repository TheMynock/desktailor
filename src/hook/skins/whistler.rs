use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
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
    let bh = (bar.bottom - bar.top).max(1);
    let h = (bh - 7 * u).clamp(12 * u, 22 * u);
    let w = h + u;
    let gap = 2 * u;
    let y0 = bar.top + (bh - h) / 2;
    let right = bar.right - 4 * u;
    let close = rc(right - w, y0, right, y0 + h);
    let max_r = rc(close.left - gap - w, y0, close.left - gap, y0 + h);
    let min_r = rc(max_r.left - gap - w, y0, max_r.left - gap, y0 + h);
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
    let h = r.bottom - r.top;
    let g = (h * 9 / 20).max(7 * u);
    let t = (2 * u).max(1).min((h / 7).max(1));
    match hit {
        Hit::Min => {
            let y = cy + g * 2 / 5;
            c.fill(rc(cx - g / 2, y, cx - g / 2 + g, y + t), col);
        }
        Hit::Max => {
            let l = cx - g / 2;
            let top = cy - g / 2;
            let rr = l + g;
            let b = top + g;
            if f.maximized {
                let s = g * 3 / 4;
                let back = rc(rr - s, top - s / 2, rr, top - s / 2 + s);
                c.frame(back, t, col);
                let front = rc(l, b - s, l + s, b);
                c.fill(inset(front, t), under);
                c.frame(front, t, col);
            } else {
                c.frame(rc(l, top, rr, b), t, col);
            }
        }
        Hit::Close => c.cross(cx - t / 2, cy - t / 2, ((g - t) / 2).max(1), t, col),
        _ => {}
    }
}

fn draw_button(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let hovered = f.hover == Some(hit);
    let enabled = match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    };
    let (edge, top, bottom, lip, glyph) = if !f.active {
        if !enabled {
            (0x6F8FB0, 0xDAE5F3, 0xC4D4E6, 0xEDF4FB, 0xE8EFF7)
        } else if down {
            (0x5E7EA3, 0xC0D2E6, 0x9FB8D4, 0xDCE8F5, WHITE)
        } else if hovered {
            (0x5E7EA3, 0xF4F9FF, 0xDAE7F6, WHITE, WHITE)
        } else {
            (0x5E7EA3, 0xE9F2FC, 0xCBDBEC, 0xF8FBFF, 0xF7FAFE)
        }
    } else if !enabled {
        (0x2757A0, 0x7FB0EE, 0x5E92D9, 0xA7CBFA, 0xD3E3FA)
    } else if down {
        (0x1A4590, 0x3F79D8, 0x2A5CB8, 0x5A90E6, WHITE)
    } else if hovered {
        (0x1A4590, 0x9AC4FC, 0x5E98E8, 0xC2DDFE, WHITE)
    } else {
        (0x1A4AA0, 0x78B2F8, 0x3F7CDD, 0x9CC6FB, WHITE)
    };
    let rad = 2 * u;
    c.round_rect(r, rad, edge);
    let inner = inset(r, u);
    let ir = (rad - u).max(1);
    c.round_rect(inner, ir, top);
    let mid = inner.top + (inner.bottom - inner.top) / 2;
    c.round_rect(rc(inner.left, mid, inner.right, inner.bottom), ir, bottom);
    c.fill(
        rc(inner.left + u, mid - u, inner.right - u, mid + u),
        mix(top, bottom, 0.4),
    );
    if !down && enabled && inner.bottom - inner.top > 8 * u {
        c.fill(
            rc(
                inner.left + 2 * u,
                inner.top + u,
                inner.right - 2 * u,
                inner.top + 2 * u,
            ),
            lip,
        );
    }
    draw_glyph(c, f, hit, r, glyph, mix(top, bottom, 0.45));
}

/// Windows Whistler (Watercolor): the placeholder theme from the early
/// Windows XP beta builds. A bright blue caption with a darker blue band at
/// the right, the pixel checker motif at the seam, and glossy square blue
/// keycaps with white glyphs.
pub struct Whistler;

impl Skin for Whistler {
    fn name(&self) -> &'static str {
        "Windows Whistler"
    }

    fn border(&self, scale: f32) -> i32 {
        px(4, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(24, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let frame = if f.active { 0x004E98 } else { 0x7C9BC4 };

        c.fill(rc(0, 0, f.w, cl.top), frame);
        c.fill(rc(0, cl.bottom, f.w, f.h), frame);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), frame);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), frame);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.ring(
                full,
                u,
                if f.active { 0x3D82CF } else { 0xA9BBD0 },
                if f.active { 0x003066 } else { 0x5D7696 },
            );
            c.ring(
                inset(full, u),
                u,
                if f.active { 0x6EA7EB } else { 0xDCE6F1 },
                if f.active { 0x0A4FA6 } else { 0x8FA3BC },
            );
        }

        let btns = button_rects(f);
        let btn_left = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right);
        let bar_w = (bar.right - bar.left).max(1);
        let bar_h = (bar.bottom - bar.top).max(1);
        // The darker blue band starts just left of the buttons and fades in
        // over a short blend, with the checker motif across the seam.
        let dark_left = (btn_left - 62 * u)
            .max(bar.left + bar_w * 3 / 5)
            .min(btn_left - 6 * u)
            .max(bar.left);
        let blend = (14 * u).max(2);
        let x_blend0 = dark_left - blend / 2;
        let x_blend1 = dark_left + blend / 2;
        let xb0 = x_blend0.clamp(bar.left, bar.right);
        let xb1 = x_blend1.clamp(xb0, bar.right);

        let (b_top, b_mid, b_bot, d_top, d_mid, d_bot, hi_b, hi_d) = if f.active {
            (
                0x67A8FF, 0x5497FF, 0x4C8DF3, 0x4B8BE8, 0x3272D3, 0x2C69CB, 0x93C8FF, 0x6CA5F4,
            )
        } else {
            (
                0xDCE9F8, 0xCFE0F3, 0xC5D7EC, 0xC0D2E8, 0xB2C7E1, 0xABC0DC, 0xEEF5FC, 0xD8E4F2,
            )
        };
        if xb0 > bar.left {
            c.gradient_v(
                rc(bar.left, bar.top, xb0, bar.bottom),
                &[(b_top, 0.0), (b_mid, 0.2), (b_mid, 0.85), (b_bot, 1.0)],
            );
        }
        if xb1 > xb0 {
            c.gradient_h(
                rc(xb0, bar.top, xb1, bar.bottom),
                &[(b_mid, 0.0), (d_mid, 1.0)],
            );
        }
        if bar.right > xb1 {
            c.gradient_v(
                rc(xb1, bar.top, bar.right, bar.bottom),
                &[(d_top, 0.0), (d_mid, 0.5), (d_bot, 1.0)],
            );
        }

        // The Watercolor checker motif: a small grid of light and dark
        // squares that fades away at its corners.
        let cell = 4 * u;
        let pitch = 6 * u;
        let cols = 5;
        let rows = 4;
        let grid_w = cols * pitch - (pitch - cell);
        let grid_h = rows * pitch - (pitch - cell);
        let gx0 = dark_left - grid_w / 2 + u;
        let gy0 = bar.top + (bar_h - grid_h) / 2;
        for r in 0..rows {
            for cc in 0..cols {
                let dx = (cc as f32 - 2.0) / 2.6;
                let dy = (r as f32 - 1.5) / 2.1;
                let fade = (1.0 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                if fade < 0.08 {
                    continue;
                }
                let x = gx0 + cc * pitch;
                let y = gy0 + r * pitch;
                if x < bar.left || x + cell > bar.right || y < bar.top || y + cell > bar.bottom {
                    continue;
                }
                let t = ((x - x_blend0) as f32 / blend as f32).clamp(0.0, 1.0);
                let base = mix(b_mid, d_mid, t);
                let col = if (cc + r) % 2 == 0 {
                    mix(base, WHITE, (if f.active { 0.42 } else { 0.5 }) * fade)
                } else {
                    mix(base, if f.active { 0x1A52B4 } else { 0x5C7CA6 }, 0.5 * fade)
                };
                c.fill(rc(x, y, x + cell, y + cell), col);
            }
        }

        c.fill(rc(bar.left, bar.top, xb1, bar.top + u), hi_b);
        c.fill(rc(xb1, bar.top, bar.right, bar.top + u), hi_d);
        let lo_b = mix(b_bot, WHITE, 0.3);
        let lo_d = mix(d_bot, WHITE, 0.3);
        c.fill(rc(bar.left, bar.bottom - u, xb1, bar.bottom), lo_b);
        c.fill(rc(xb1, bar.bottom - u, bar.right, bar.bottom), lo_d);

        let mut text_left = bar.left + 10 * u;
        let isz = (bar_h - 9 * u).clamp(10 * u, 20 * u);
        if let Some(ir) = title_icon(c, f, bar.left + 6 * u, bar.top + bar_h / 2, isz) {
            text_left = ir + 6 * u;
        }
        let text_right = (btn_left - 46 * u).max(text_left + 1);
        let font = c.font("Tahoma", px(13, f.scale).max(c.sc(11)), true);
        let tr = rc(text_left, bar.top, text_right, bar.bottom);
        if f.active {
            let mut sh = tr;
            sh.left += u;
            sh.top += u;
            c.text(
                &font,
                sh,
                &f.title,
                0x0B3D84,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        c.text(
            &font,
            tr,
            &f.title,
            if f.active { WHITE } else { 0x46597A },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            draw_button(c, f, hit, r);
        }
    }
}
