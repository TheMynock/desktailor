use std::cell::RefCell;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    GetDC, ReleaseDC, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{mix, px, rc, Canvas};
use crate::shared::{self, CustomStyle};
use crate::skin::{FrameInfo, Hit, Skin, HT_TOP, HT_TOPLEFT, HT_TOPRIGHT};

/// The user's own title bar: colors, caption height, border, title font and
/// button glyphs come from the settings window through shared memory.
pub struct Custom;

/// The six button orders, left to right. The numbers match the config file.
const ORDERS: [[Hit; 3]; 6] = [
    [Hit::Min, Hit::Max, Hit::Close],
    [Hit::Min, Hit::Close, Hit::Max],
    [Hit::Max, Hit::Min, Hit::Close],
    [Hit::Max, Hit::Close, Hit::Min],
    [Hit::Close, Hit::Min, Hit::Max],
    [Hit::Close, Hit::Max, Hit::Min],
];

fn font_name(code: u32) -> &'static str {
    match code {
        1 => "Arial",
        2 => "Tahoma",
        3 => "Verdana",
        _ => "Segoe UI",
    }
}

/// Height of the tab row: the caption height. Zero when there is no tab.
fn tab_h(f: &FrameInfo) -> i32 {
    (f.bar_bottom - f.border).max(0)
}

thread_local! {
    static TITLE_W: RefCell<(String, u32, u32, bool, i32, i32)> =
        const { RefCell::new((String::new(), 0, 0, false, 0, 0)) };
}

/// Logical caption height used for the title font: the tab height when there
/// is a tab, otherwise the caption strip height.
fn area_h(f: &FrameInfo, s: &CustomStyle) -> i32 {
    if s.tab != 0 {
        tab_h(f)
    } else {
        (f.bar_bottom - f.bar().top).max(0)
    }
}

fn title_font_px(f: &FrameInfo, s: &CustomStyle) -> i32 {
    let size = ((area_h(f, s) as f32) * 0.46) as i32;
    size.max((11.0 * f.scale).round() as i32)
}

/// Width of the title in the caption font, measured on a screen DC.
fn title_width(f: &FrameInfo, s: &CustomStyle) -> i32 {
    if f.title.is_empty() {
        return 0;
    }
    let size = title_font_px(f, s);
    let key = (
        f.title.clone(),
        f.scale.to_bits(),
        s.font,
        s.bold,
        size,
        f.w,
    );
    let hit = TITLE_W.with(|c| {
        let c = c.borrow();
        if c.0 == key.0 && c.1 == key.1 && c.2 == key.2 && c.3 == key.3 && c.4 == key.4 {
            Some(c.5)
        } else {
            None
        }
    });
    if let Some(w) = hit {
        return w;
    }
    unsafe {
        let dc = GetDC(None);
        if dc.is_invalid() {
            return 0;
        }
        let c = Canvas { dc, scale: f.scale };
        let font = c.font_smooth(font_name(s.font), size, s.bold);
        let w = c.text_width(&font, &f.title);
        let _ = ReleaseDC(None, dc);
        TITLE_W.with(|c| {
            let mut c = c.borrow_mut();
            *c = (key.0, key.1, key.2, key.3, key.4, w);
        });
        w
    }
}

fn button_width(f: &FrameInfo) -> i32 {
    px(44, f.scale).max(28)
}

/// The buttons shown, in their left-to-right order.
fn button_order(f: &FrameInfo, s: &CustomStyle) -> Vec<Hit> {
    let order = ORDERS[(s.button_order as usize).min(ORDERS.len() - 1)];
    order
        .iter()
        .copied()
        .filter(|h| match h {
            Hit::Min => f.can_min,
            Hit::Max => f.can_max,
            _ => true,
        })
        .collect()
}

/// The tab width: the title plus the buttons and some padding, like the BeOS
/// tab, but never wider than the window.
fn tab_width(f: &FrameInfo, s: &CustomStyle) -> i32 {
    if s.tab == 0 || f.w <= 0 {
        return f.w;
    }
    let count = button_order(f, s).len() as i32;
    let need = title_width(f, s) + count * button_width(f) + 2 * px(10, f.scale);
    need.clamp(px(90, f.scale), f.w)
}

fn tab_rect(f: &FrameInfo, s: &CustomStyle) -> RECT {
    let th = tab_h(f);
    let tw = tab_width(f, s);
    if s.tab == 2 {
        rc(f.w - tw, 0, f.w, th)
    } else {
        rc(0, 0, tw, th)
    }
}

/// The area the buttons and title share: the tab, or the whole caption strip.
fn button_area(f: &FrameInfo, s: &CustomStyle) -> RECT {
    if s.tab != 0 {
        tab_rect(f, s)
    } else {
        f.bar()
    }
}

fn button_rects(f: &FrameInfo, s: &CustomStyle) -> Vec<(Hit, RECT)> {
    let area = button_area(f, s);
    let hits = button_order(f, s);
    let bw = button_width(f);
    let total = bw * hits.len() as i32;
    let start = if s.button_side == 1 {
        area.left
    } else {
        area.right - total
    };
    let mut v = Vec::new();
    for (i, hit) in hits.into_iter().enumerate() {
        let l = (start + i as i32 * bw).clamp(area.left, (area.right - bw).max(area.left));
        v.push((hit, rc(l, area.top, l + bw, area.bottom)));
    }
    v
}

fn cross_glyph(c: &Canvas, cx: i32, cy: i32, size: i32, t: i32, col: u32) {
    let half = ((size - t) / 2).max(1);
    c.cross(cx - t / 2, cy - t / 2, half, t, col);
}

/// A small filled triangle. Down points like the tray chevron; up points the
/// other way.
fn triangle(c: &Canvas, cx: i32, cy: i32, w: i32, h: i32, down: bool, col: u32) {
    let w = w.max(3);
    let h = h.max(2);
    let top = cy - h / 2;
    for i in 0..h {
        let t = if down { h - 1 - i } else { i } as f32;
        let half = (((w / 2) as f32) * (t + 0.5) / h as f32).ceil() as i32;
        let half = half.clamp(1, w / 2);
        c.fill(rc(cx - half, top + i, cx + half, top + i + 1), col);
    }
}

/// A window box: an outline with a thick top edge, as Windows 9x drew it.
fn window_box(c: &Canvas, r: RECT, t: i32, col: u32) {
    c.frame(r, t, col);
    c.fill(rc(r.left, r.top, r.right, r.top + 2 * t), col);
}

fn draw_glyph(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT, col: u32, bg: u32, style: u32) {
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    let u = c.u();
    let g = px(10, f.scale).max(7);
    match style {
        // Triangles: down for minimize, up for maximize, as Slate Line draws.
        3 => {
            let th = px(6, f.scale).max(4);
            let tw = px(10, f.scale).max(7);
            match hit {
                Hit::Min => triangle(c, cx, cy, tw, th, true, col),
                Hit::Max => {
                    if f.maximized {
                        let gap = px(2, f.scale).max(2);
                        let one = px(4, f.scale).max(3);
                        let top = cy - (2 * one + gap) / 2;
                        triangle(c, cx, top + one / 2, tw, one, false, col);
                        let second = top + one + gap;
                        triangle(c, cx, second + one / 2, tw, one, true, col);
                    } else {
                        triangle(c, cx, cy, tw, th, false, col);
                    }
                }
                Hit::Close => {
                    let xs = px(9, f.scale).max(6);
                    let t = px(2, f.scale).max(2);
                    cross_glyph(c, cx, cy, xs, t, col);
                }
                _ => {}
            }
        }
        // Classic: box glyphs with a thick title edge, like Windows 9x.
        2 => {
            let t = px(2, f.scale).max(2);
            let (l, top, rr, b) = (cx - g / 2, cy - g / 2, cx + g / 2, cy + g / 2);
            match hit {
                Hit::Min => c.fill(rc(l, b - 2 * t, rr, b), col),
                Hit::Max => {
                    if f.maximized {
                        let s = g * 3 / 4;
                        let back = rc(rr - s, top, rr, top + s);
                        window_box(c, back, t, col);
                        let front = rc(l, b - s, l + s, b);
                        c.fill(front, bg);
                        window_box(c, front, t, col);
                    } else {
                        window_box(c, rc(l, top, rr, b), t, col);
                    }
                }
                Hit::Close => {
                    let xs = px(8, f.scale).max(6);
                    cross_glyph(c, cx, cy, xs, t, col);
                }
                _ => {}
            }
        }
        // Lines and Bold: flat strokes, with the chosen thickness.
        _ => {
            let bold = style == 1;
            let t = if bold {
                px(2, f.scale).max(2)
            } else {
                u.max(1)
            };
            let g = if bold { px(9, f.scale).max(6) } else { g };
            let (l, top, rr, b) = (cx - g / 2, cy - g / 2, cx + g / 2, cy + g / 2);
            match hit {
                Hit::Min => c.fill(rc(l + t, cy - t / 2, rr - t, cy - t / 2 + t), col),
                Hit::Max => {
                    if f.maximized {
                        let s = g * 3 / 4;
                        let back = rc(rr - s, top, rr, top + s);
                        let front = rc(l, b - s, l + s, b);
                        c.frame(back, t, col);
                        c.fill(front, bg);
                        c.frame(front, t, col);
                    } else {
                        c.frame(rc(l, top, rr, b), t, col);
                    }
                }
                Hit::Close => {
                    let xs = if bold {
                        px(9, f.scale).max(7)
                    } else {
                        px(8, f.scale).max(6)
                    };
                    cross_glyph(c, cx, cy, xs, t, col);
                }
                _ => {}
            }
        }
    }
}

/// The two caption colours of the gradient or the solid fill.
fn caption_colors(s: &CustomStyle, active: bool) -> (u32, u32) {
    if active {
        (s.caption, s.caption_end)
    } else {
        (s.caption_inactive, s.caption_end_inactive)
    }
}

fn fill_caption(c: &Canvas, r: RECT, s: &CustomStyle, active: bool) {
    let (a, b) = caption_colors(s, active);
    match s.gradient {
        1 => c.gradient_h(r, &[(a, 0.0), (b, 1.0)]),
        2 => c.gradient_v(r, &[(a, 0.0), (b, 1.0)]),
        _ => c.fill(r, a),
    }
}

impl Skin for Custom {
    fn name(&self) -> &'static str {
        "Custom"
    }

    fn border(&self, scale: f32) -> i32 {
        let s = shared::read_custom();
        px((s.border_w as i32).clamp(1, 4), scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        let s = shared::read_custom();
        px((s.caption_h as i32).clamp(18, 48), scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        let s = shared::read_custom();
        button_rects(f, &s)
    }

    fn shape(&self, f: &FrameInfo) -> Option<Vec<RECT>> {
        let s = shared::read_custom();
        if s.tab == 0 || f.w <= 0 || f.h <= 0 {
            return None;
        }
        let th = tab_h(f);
        if th <= 0 {
            return None;
        }
        // The tab sits above the body. The rest of the top strip is cut away,
        // so the desktop shows there and clicks pass through it.
        Some(vec![tab_rect(f, &s), rc(0, th, f.w, f.h)])
    }

    fn hit(&self, f: &FrameInfo, x: i32, y: i32) -> Option<Hit> {
        let s = shared::read_custom();
        if s.tab == 0 {
            return None;
        }
        let th = tab_h(f);
        let t = tab_rect(f, &s);
        if y < th {
            if x >= t.left && x < t.right {
                return Some(Hit::Caption);
            }
            return Some(Hit::Client);
        }
        // The top of the body frame, below the tab, is the top resize edge.
        if !f.maximized && y >= th && y < f.bar_bottom {
            let g = f.border.max((5.0 * f.scale) as i32);
            let code = if x < g {
                HT_TOPLEFT
            } else if x >= f.w - g {
                HT_TOPRIGHT
            } else {
                HT_TOP
            };
            return Some(Hit::Edge(code));
        }
        None
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        let s: CustomStyle = shared::read_custom();
        let cl = f.client;
        let bar = f.bar();
        let tab = s.tab.min(2);
        let (cap1, cap2) = caption_colors(&s, f.active);
        let face = cap1;
        let title_col = if f.active { s.text } else { s.text_inactive };
        let border = if f.active {
            s.border
        } else {
            mix(s.border, s.caption_inactive, 0.4)
        };
        let button = if f.active {
            s.button
        } else {
            mix(s.button, s.caption_inactive, 0.45)
        };
        let close = if f.active {
            s.close
        } else {
            mix(s.close, s.caption_inactive, 0.45)
        };
        let glyph = if f.active {
            s.glyph
        } else {
            mix(s.glyph, s.text_inactive, 0.35)
        };
        let close_glyph = if f.active {
            s.close_glyph
        } else {
            mix(s.close_glyph, s.text_inactive, 0.35)
        };
        let t_border = px((s.border_w as i32).clamp(1, 4), f.scale);

        if tab == 0 {
            // Frame around the client area, then the caption strip.
            c.fill(rc(0, 0, f.w, cl.top), face);
            c.fill(rc(0, cl.bottom, f.w, f.h), face);
            c.fill(rc(0, cl.top, cl.left, cl.bottom), face);
            c.fill(rc(cl.right, cl.top, f.w, cl.bottom), face);
            fill_caption(c, bar, &s, f.active);
            if f.border > 0 && !f.maximized {
                let full = rc(0, 0, f.w, f.h);
                c.frame(full, t_border, border);
            }
        } else {
            // A tab above the body. The window shape cuts away the rest of
            // the top strip.
            let th = tab_h(f);
            let body = rc(0, th, f.w, f.h);
            let t = tab_rect(f, &s);
            c.fill(body, face);
            fill_caption(c, t, &s, f.active);
            if f.border > 0 && !f.maximized {
                c.frame(body, t_border, border);
                c.frame(t, t_border, border);
            }
        }

        // The title: between the buttons and the free edge of the caption or
        // the tab. Centered when asked, otherwise left aligned.
        let area = button_area(f, &s);
        let btns = button_rects(f, &s);
        let pad = px(10, f.scale);
        let (text_left, text_right) = if tab != 0 {
            let t = tab_rect(f, &s);
            if s.button_side == 1 {
                let right_btn = btns.iter().map(|(_, r)| r.right).max().unwrap_or(t.left);
                (right_btn + px(4, f.scale), t.right - px(6, f.scale))
            } else {
                let left_btn = btns.iter().map(|(_, r)| r.left).min().unwrap_or(t.right);
                (t.left + px(6, f.scale), left_btn - px(4, f.scale))
            }
        } else if s.button_side == 1 {
            let right = btns.iter().map(|(_, r)| r.right).max().unwrap_or(bar.left);
            (right + px(6, f.scale), bar.right - pad)
        } else {
            let left = btns.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right);
            (bar.left + pad, left - px(6, f.scale))
        };
        if text_right > text_left && !f.title.is_empty() {
            let size = title_font_px(f, &s);
            let font = c.font_smooth(font_name(s.font), size.max(c.sc(11)), s.bold);
            let align = if s.title_align == 1 {
                DT_CENTER
            } else {
                DT_LEFT
            };
            c.text(
                &font,
                rc(text_left, area.top, text_right, area.bottom),
                &f.title,
                title_col,
                align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        let lights = s.button_style == 1;
        for (hit, r) in btns {
            let down = f.pressed == Some(hit);
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            if lights {
                let base = match hit {
                    Hit::Min => s.light_min,
                    Hit::Max => s.light_max,
                    _ => s.light_close,
                };
                let base = if f.active {
                    base
                } else {
                    mix(base, s.caption_inactive, 0.55)
                };
                let col = if down {
                    mix(base, 0x000000, 0.28)
                } else if enabled {
                    base
                } else {
                    mix(base, face, 0.5)
                };
                let cx = (r.left + r.right) / 2;
                let cy = (r.top + r.bottom) / 2;
                let radius = px(6, f.scale).max(4);
                c.circle(cx, cy, radius, col);
                let ink = if enabled {
                    mix(col, 0x000000, 0.62)
                } else {
                    mix(col, face, 0.6)
                };
                draw_glyph(c, f, hit, r, ink, col, s.glyphs);
            } else {
                let base = if hit == Hit::Close { close } else { button };
                let bg = if down {
                    mix(base, 0x000000, 0.28)
                } else {
                    base
                };
                let under = if s.gradient != 0 {
                    mix(cap1, cap2, 0.5)
                } else {
                    face
                };
                if s.button_bg {
                    c.fill(r, bg);
                } else if down {
                    c.fill(r, mix(under, 0x000000, 0.22));
                }
                let ink = if hit == Hit::Close {
                    close_glyph
                } else {
                    glyph
                };
                let col = if enabled { ink } else { mix(ink, under, 0.55) };
                let clear = if s.button_bg { bg } else { under };
                draw_glyph(c, f, hit, r, col, clear, s.glyphs);
            }
        }
    }
}
