use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER};

use crate::gfx::{px, rc, unit, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

const BLACK: u32 = 0x000000;
const WHITE: u32 = 0xFFFFFF;

/// Held close/zoom box: a 11x11 pixel pattern measured from System 7.5.
const PRESSED: [&str; 11] = [
    "###########",
    "#....#....#",
    "#.#..#..#.#",
    "#..#.#.#..#",
    "#.........#",
    "####...####",
    "#.........#",
    "#..#.#.#..#",
    "#.#..#..#.#",
    "#....#....#",
    "###########",
];

pub struct System7;

/// Outline and stripe thickness: one design pixel, rounded to the display.
fn line(scale: f32) -> i32 {
    px(1, scale).max(1)
}

fn interior(f: &FrameInfo) -> RECT {
    let t = line(f.scale);
    let bar = f.bar();
    // White paper runs from under the outer top outline down to the bottom rule.
    rc(bar.left, t, bar.right, bar.bottom - t)
}

fn box_size(f: &FrameInfo) -> i32 {
    let inner = interior(f);
    let y0 = px(4, f.scale);
    let available = (inner.bottom - y0).max(px(7, f.scale));
    px(11, f.scale).min(available)
}

impl Skin for System7 {
    fn name(&self) -> &'static str {
        "Mac System 7"
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        // Windows keeps a minimum 3px frame, so the caption is chosen to make
        // the whole title band 19 design pixels, as measured from System 7.5.
        let frame = px(1, scale).max(3 * unit(scale));
        (px(19, scale) - frame).max(px(10, scale))
    }

    // Close box on the left, zoom box on the right. Both vanish when the
    // window is inactive, as System 7 did.
    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        if !f.active {
            return Vec::new();
        }
        let bs = box_size(f);
        let y0 = px(4, f.scale);
        // Measured from System 7.5: 9 px from each window edge, 4 px from the
        // top.
        let close = rc(px(9, f.scale), y0, px(9, f.scale) + bs, y0 + bs);
        let mut v = vec![(Hit::Close, close)];
        if f.can_max {
            let x1 = f.w - px(9, f.scale);
            v.push((Hit::Max, rc(x1 - bs, y0, x1, y0 + bs)));
        }
        v
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let t = line(f.scale);
        let cl = f.client;
        let bar = f.bar();
        let inner = interior(f);
        let s = f.scale;

        c.fill(rc(0, 0, f.w, cl.top), WHITE);
        c.fill(rc(0, cl.bottom, f.w, f.h), WHITE);
        c.fill(rc(0, cl.top, cl.left, cl.bottom), WHITE);
        c.fill(rc(cl.right, cl.top, f.w, cl.bottom), WHITE);

        if f.border > 0 && !f.maximized {
            c.frame(rc(0, 0, f.w, f.h), t, BLACK);
        }
        // The one-pixel rule between the title band and the content.
        c.fill(rc(bar.left, bar.bottom - t, bar.right, bar.bottom), BLACK);

        if f.active {
            // Six stripes, two design pixels apart, starting four design
            // pixels from the top, inset two from the outline. The last stripe
            // stays above the bottom rule at fractional display scales.
            let stripe_l = px(2, s);
            let stripe_r = (f.w - px(2, s)).max(stripe_l);
            let start = px(4, s);
            let pitch = px(2, s).max(t + 1);
            let last_ok = bar.bottom - 2 * t;
            for i in 0..6 {
                let y = start + i * pitch;
                if y + t > last_ok {
                    break;
                }
                c.fill(rc(stripe_l, y, stripe_r, y + t), BLACK);
            }
        }

        let btns = self.buttons(f);
        if f.active {
            for (_, r) in &btns {
                // One column of paper around each box interrupts the stripes.
                c.fill(rc(r.left - t, r.top, r.right + t, r.bottom), WHITE);
            }
        }

        // Title in Chicago (a free lookalike is used when it is installed),
        // centred in the client width; a long title clips at the 64-pixel
        // reservation the System 7 Window Manager kept for the boxes.
        let client_w = (cl.right - cl.left).max(0);
        let max_adv = (client_w - px(64, s)).max(0);
        let band = (bar.bottom - bar.top) as f32;
        let font_px = ((band - t as f32) * 0.48) as i32;
        let font = c.font("ChicagoFLF", font_px.max(c.sc(11)), false);
        let tw = c.text_width(&font, &f.title).min(max_adv);
        if tw > 0 {
            let x0 = cl.left + (client_w - tw) / 2;
            if f.active {
                let pad = px(6, s);
                c.fill(rc(x0 - pad, inner.top, x0 + tw + pad, inner.bottom), WHITE);
            }
            c.text(
                &font,
                rc(x0, inner.top, x0 + tw, inner.bottom),
                &f.title,
                BLACK,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }

        for (hit, r) in btns {
            if f.pressed == Some(hit) {
                c.fill(r, WHITE);
                let bw = r.right - r.left;
                let bh = r.bottom - r.top;
                // Scale the 11x11 pattern with nearest-neighbor sampling.
                for (row, line) in PRESSED.iter().enumerate() {
                    let y0 = r.top + row as i32 * bh / 11;
                    let y1 = r.top + (row as i32 + 1) * bh / 11;
                    for (col, ch) in line.chars().enumerate() {
                        if ch == '#' {
                            let x0 = r.left + col as i32 * bw / 11;
                            let x1 = r.left + (col as i32 + 1) * bw / 11;
                            c.fill(rc(x0, y0, x1, y1), BLACK);
                        }
                    }
                }
            } else {
                c.fill(r, WHITE);
                c.frame(r, t, BLACK);
                if hit == Hit::Max {
                    // The zoom box holds a miniature 7x7 square in its top-left
                    // corner, sharing the outer box's top and left edges.
                    let k = px(6, s);
                    let x = r.left + k;
                    let y = r.top + k;
                    c.fill(rc(x, r.top + t, x + t, r.top + k + t), BLACK);
                    c.fill(rc(r.left + t, y, r.left + k + t, y + t), BLACK);
                }
            }
        }
    }
}
