use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{title_icon, FrameInfo, Hit, Skin};

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;

pub struct Win7;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

// Aero's caption buttons hang from the top of the bar as one strip: the close
// button is wider, the other two are equal, and the group sits 6 px from the
// right edge. Each face is 20 px high.
fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let bar = f.bar();
    let bh = (20 * u).min((bar.bottom - bar.top).max(10 * u));
    let y0 = bar.top;
    let close_w = 46 * u;
    let other_w = 27 * u;
    let end = 6 * u;
    let close = rc(bar.right - end - close_w, y0, bar.right - end, y0 + bh);
    let max_r = rc(close.left - other_w, y0, close.left, y0 + bh);
    let min_r = rc(max_r.left - other_w, y0, max_r.left, y0 + bh);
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
    let gs = (bh * 9 / 20).max(7 * u);
    let th = (2 * u).max(1);
    let half = ((gs - th) / 2).max(1);
    let draw = |color: u32, dx: i32, dy: i32| {
        let rr = |x0: i32, y0: i32, x1: i32, y1: i32| rc(x0 + dx, y0 + dy, x1 + dx, y1 + dy);
        match hit {
            Hit::Close => c.cross(cx - th / 2 + dx, cy - th / 2 + dy, half, th, color),
            Hit::Min => {
                let w = (gs + 2 * u).max(8 * u);
                c.fill(
                    rr(cx - w / 2, cy - th / 2, cx + w / 2, cy + th - th / 2),
                    color,
                );
            }
            Hit::Max => {
                if f.maximized {
                    let s = (gs * 3 / 4).max(5 * u);
                    let back = rr(cx + u, cy - gs / 2, cx + u + s, cy - gs / 2 + s);
                    c.frame(back, th, color);
                    let front = rr(cx - gs / 2, cy + u, cx - gs / 2 + s, cy + u + s);
                    c.frame(front, th, color);
                } else {
                    let l = cx - gs / 2;
                    let t = cy - gs / 2;
                    c.frame(rr(l, t, l + gs, t + (gs * 9 / 10).max(6 * u)), th, color);
                    c.fill(rr(l, t, l + gs, t + th + u), color);
                }
            }
            _ => {}
        }
    };
    // A dark outline all round keeps the white glyph readable on every glass
    // colour, as Aero did.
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
            Hit::Close => (0xE6C9C7, 0xCFABA8, 0xB58F8C),
            _ => (0xDDE5EF, 0xC6D1DF, 0xAFBCCB),
        }
    } else if !enabled {
        (0xC9D4E1, 0xB0BDCC, 0x98A6B6)
    } else if hit == Hit::Close {
        if down {
            (0xCE5A50, 0xA9362E, 0x81241E)
        } else {
            (0xF0B0A8, 0xD96056, 0xB63A31)
        }
    } else if down {
        (0x7E9CBE, 0x52739A, 0x3B587C)
    } else {
        (0xC0D2E6, 0x8FAAC9, 0x6984A4)
    };
    c.gradient_v(r, &[(top, 0.0), (mid, 0.48), (bot, 1.0)]);
    // Shared one-pixel edges, a bright lip at the top, and a slight gloss.
    let edge = mix(bot, BLACK, 0.45);
    c.fill(rc(r.left, r.top, r.left + u, r.bottom), edge);
    c.fill(rc(r.left, r.bottom - u, r.right, r.bottom), edge);
    c.fill(
        rc(r.left + u, r.top, r.right, r.top + u),
        mix(top, WHITE, 0.5),
    );
    if !down {
        let gloss = rc(
            r.left + u,
            r.top + u,
            r.right - u,
            r.top + (r.bottom - r.top) / 2,
        );
        c.gradient_v(gloss, &[(mix(top, WHITE, 0.32), 0.0), (mid, 1.0)]);
    }
    let glyph = if !enabled {
        0xAEBBC9
    } else if f.active {
        WHITE
    } else {
        0xEDF2F8
    };
    let outline = if f.active { 0x182942 } else { 0x617388 };
    draw_glyph(c, f, hit, r, glyph, outline);
}

impl Skin for Win7 {
    fn name(&self) -> &'static str {
        "Windows 7 Aero"
    }

    fn border(&self, scale: f32) -> i32 {
        px(5, scale)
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

        let active_stops = [
            (0xD9EAFB, 0.0),
            (0xAACBEB, 0.14),
            (0x729ED2, 0.45),
            (0x5E88BC, 0.78),
            (0x7DA4D0, 0.93),
            (0xA8C8E8, 1.0),
        ];
        let inactive_stops = [
            (0xF4F8FC, 0.0),
            (0xDEE8F2, 0.30),
            (0xC8D5E4, 0.72),
            (0xBFCDDC, 0.92),
            (0xD8E3ED, 1.0),
        ];
        let stops = if f.active {
            &active_stops[..]
        } else {
            &inactive_stops[..]
        };

        // The glass ring around the client. GDI cannot blur the desktop behind
        // it, so the glass is a blue-silver gradient with a bright inner edge
        // and a dark outer rim.
        let frame_col = if f.active { 0x6A96C6 } else { 0xD4DFEA };
        c.fill(rc(0, 0, f.w, cl.top), frame_col);
        c.fill(rc(0, cl.bottom, f.w, f.h), frame_col);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), frame_col);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), frame_col);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.frame(full, u, if f.active { 0x1C2D46 } else { 0x6E7D90 });
            c.ring(
                inset(full, u),
                u,
                if f.active { 0xE3F0FD } else { 0xF6F9FC },
                if f.active { 0x3C618F } else { 0x93A3B5 },
            );
        }

        // Window title glass, brighter near the top.
        c.gradient_v(bar, stops);
        c.fill(
            rc(bar.left, bar.top, bar.right, bar.top + u),
            if f.active { 0xF0F8FF } else { 0xFFFFFF },
        );

        let btns = button_rects(f);
        let text_right = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right) - 6 * u;
        let px = (((bar.bottom - bar.top) as f32) * 0.5) as i32;
        let font = c.font_smooth("Segoe UI", px.max(c.sc(12)), false);
        let bar_h = bar.bottom - bar.top;
        let mut text_left = bar.left + 8 * u;
        let isz = (bar_h - 8 * u).clamp(10 * u, 20 * u);
        if let Some(ir) = title_icon(c, f, bar.left + 6 * u, bar.top + bar_h / 2, isz) {
            text_left = ir + 6 * u;
        }
        let tr = rc(
            text_left,
            bar.top,
            text_right.max(text_left + 1),
            bar.bottom,
        );
        // Aero's title is left-aligned, regular weight, white with a dark glow.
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
                    0x16243A,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }
        c.text(
            &font,
            tr,
            &f.title,
            if f.active { WHITE } else { 0x2F3F52 },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        for (hit, r) in btns {
            paint_button(c, f, hit, r);
        }
    }
}
