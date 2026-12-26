use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const WHITE: u32 = 0xFFFFFF;
const ACCENT: u32 = 0x3DAEE9;

struct Colors {
    bar: u32,
    frame: u32,
    text: u32,
    chip: u32,
    chip_edge: u32,
    mark: u32,
    group: u32,
    glyph: u32,
    glyph_disabled: u32,
}

const ACTIVE: Colors = Colors {
    bar: 0x1E2328,
    frame: 0x363F49,
    text: WHITE,
    chip: 0x2A323A,
    chip_edge: 0x3A444F,
    mark: ACCENT,
    group: 0x414C58,
    glyph: 0xE4EBF2,
    glyph_disabled: 0x5B6672,
};

const INACTIVE: Colors = Colors {
    bar: 0x191D22,
    frame: 0x2B333B,
    text: 0x8793A0,
    chip: 0x22282E,
    chip_edge: 0x2E363F,
    mark: 0x52606E,
    group: 0x343E48,
    glyph: 0x768391,
    glyph_disabled: 0x46505A,
};

/// Dock: the title sits in a raised chip that echoes the bar's module slots,
/// and the buttons share one outlined group with narrow dividers.
pub struct Dock;

fn group_rect(f: &FrameInfo) -> RECT {
    let u = unit(f.scale);
    let bar = f.bar();
    let bw = 41 * u;
    let w = 3 * bw + 2 * u;
    rc(
        bar.right - 5 * u - w,
        bar.top + 5 * u,
        bar.right - 5 * u,
        bar.bottom - 5 * u,
    )
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let u = unit(f.scale);
    let g = group_rect(f);
    let inner = rc(g.left + u, g.top + u, g.right - u, g.bottom - u);
    let bw = (inner.right - inner.left) / 3;
    let close = rc(inner.right - bw, inner.top, inner.right, inner.bottom);
    let max_r = rc(close.left - bw, inner.top, close.left, inner.bottom);
    let min_r = rc(max_r.left - bw, inner.top, max_r.left, inner.bottom);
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

impl Skin for Dock {
    fn name(&self) -> &'static str {
        "Dock"
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(34, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let u = c.u();
        let cl = f.client;
        let bar = f.bar();
        let p = if f.active { &ACTIVE } else { &INACTIVE };

        c.fill(rc(0, 0, f.w, cl.top), p.bar);
        c.fill(rc(0, cl.bottom, f.w, f.h), p.bar);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), p.bar);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), p.bar);

        if f.border > 0 && !f.maximized {
            let full = rc(0, 0, f.w, f.h);
            c.frame(full, u, p.frame);
        }

        c.fill(bar, p.bar);

        let btns = button_rects(f);
        let g = group_rect(f);
        let text_limit = g.left - 8 * u;

        // The title chip: a raised slot with the accent mark, like a bar module.
        let font = c.font_smooth("Segoe UI", px(13, f.scale).max(c.sc(11)), true);
        let tw = if f.title.is_empty() {
            0
        } else {
            c.text_width(&font, &f.title)
        };
        let chip_x = bar.left + 6 * u;
        let mark_w = 4 * u;
        let mark_gap = 10 * u;
        let left_pad = 4 * u;
        let right_pad = 12 * u;
        let need = left_pad + mark_w + mark_gap + tw + right_pad;
        let room = (text_limit - chip_x).max(0);
        let chip = rc(
            chip_x,
            bar.top + 5 * u,
            chip_x + need.min(room),
            bar.bottom - 5 * u,
        );
        if chip.right > chip.left {
            let rad = 5 * u;
            c.round_rect(chip, rad, p.chip_edge);
            let inner = rc(chip.left + u, chip.top + u, chip.right - u, chip.bottom - u);
            c.round_rect(inner, (rad - u).max(1), p.chip);
            let mx = chip.left + left_pad;
            let mh = 18 * u;
            let my = bar.top + (bar.bottom - bar.top - mh) / 2;
            // The mark follows the Windows accent color; an inactive window
            // shows a muted mix.
            let accent = crate::shared::read_accent().unwrap_or(p.mark);
            let mark = if f.active {
                accent
            } else {
                mix(accent, p.chip, 0.55)
            };
            c.round_rect(rc(mx, my, mx + mark_w, my + mh), 2 * u, mark);
            c.text(
                &font,
                rc(
                    mx + mark_w + mark_gap,
                    chip.top,
                    chip.right - 4 * u,
                    chip.bottom,
                ),
                &f.title,
                p.text,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        // One outlined group holds the buttons, with a divider between them.
        let g_rad = 5 * u;
        c.round_rect(g, g_rad, p.group);
        let gi = rc(g.left + u, g.top + u, g.right - u, g.bottom - u);
        c.round_rect(gi, (g_rad - u).max(1), p.bar);
        for (hit, r) in &btns {
            let down = f.pressed == Some(*hit);
            let hovered = f.hover == Some(*hit);
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            let ix = r.left.max(gi.left);
            let ir = rc(ix, gi.top, r.right.min(gi.right), gi.bottom);
            let close_hot = *hit == Hit::Close && (hovered || down) && enabled;
            if close_hot {
                let col = if down { 0xBA3832 } else { 0xD9443C };
                c.round_rect(ir, 3 * u, col);
            } else if down && enabled {
                c.round_rect(ir, 3 * u, mix(p.bar, 0x000000, 0.28));
            } else if hovered && enabled {
                c.round_rect(ir, 3 * u, 0x303A45);
            }
            let col = if !enabled {
                p.glyph_disabled
            } else if close_hot {
                WHITE
            } else {
                p.glyph
            };
            draw_glyph(c, f, *hit, ir, col, p.bar);
        }
        // The dividers go on top, so a hover fill does not hide them.
        let mut lefts: Vec<i32> = btns.iter().map(|(_, r)| r.left).collect();
        lefts.sort_unstable();
        for pair in lefts.windows(2) {
            let x = pair[1];
            c.fill(rc(x, gi.top + 2 * u, x + u, gi.bottom - 2 * u), p.group);
        }
    }
}
