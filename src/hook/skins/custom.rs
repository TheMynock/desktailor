use std::cell::RefCell;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    GetDC, ReleaseDC, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER,
};

use crate::gfx::{mix, px, rc, Canvas};
use crate::shared::{self, CustomStyle};
use crate::skin::{FrameInfo, Hit, Skin, HT_TOP, HT_TOPLEFT, HT_TOPRIGHT};

/// The user's own title bar: colors, caption height, border, title font and
/// button glyphs come from the settings window through shared memory.
pub struct Custom;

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

fn button_width(f: &FrameInfo, s: &CustomStyle) -> i32 {
    px((s.button_width as i32).clamp(24, 80), f.scale).max(20)
}

fn button_gap(f: &FrameInfo, s: &CustomStyle) -> i32 {
    px((s.button_gap as i32).clamp(0, 16), f.scale)
}

/// The hit of a layout part, or None for the title.
fn hit_of(part: u32) -> Option<Hit> {
    match part {
        shared::PART_MIN => Some(Hit::Min),
        shared::PART_MAX => Some(Hit::Max),
        shared::PART_CLOSE => Some(Hit::Close),
        shared::PART_PIN => Some(Hit::Pin),
        shared::PART_ROLLUP => Some(Hit::Rollup),
        shared::PART_ICON => Some(Hit::Icon),
        shared::PART_MENU => Some(Hit::Menu),
        shared::PART_HELP => Some(Hit::Help),
        shared::PART_BELOW => Some(Hit::Below),
        _ => None,
    }
}

/// True when the window offers this button.
fn can_show(f: &FrameInfo, hit: Hit) -> bool {
    match hit {
        Hit::Min => f.can_min,
        Hit::Max => f.can_max,
        _ => true,
    }
}

/// The three zones with the buttons this window cannot show left out.
fn zones(f: &FrameInfo, s: &CustomStyle) -> (u32, u32, u32) {
    let filt = |zone: u32| -> u32 {
        let mut out = 0u32;
        let mut i = 0;
        for part in shared::zone_parts(zone) {
            let keep = match hit_of(part) {
                Some(hit) => can_show(f, hit),
                None => true,
            };
            if keep {
                out |= (part & 15) << (i * 4);
                i += 1;
            }
        }
        out
    };
    (
        filt(s.layout_left),
        filt(s.layout_center),
        filt(s.layout_right),
    )
}

/// The title rectangle (with its zone) and the buttons, left to right.
type Placed = (Option<(u32, RECT)>, Vec<(Hit, RECT)>);

fn layout(f: &FrameInfo, s: &CustomStyle) -> Placed {
    let area = button_area(f, s);
    let (left, center, right) = zones(f, s);
    let (title, parts) = shared::layout_titlebar(
        left,
        center,
        right,
        (area.left, area.top, area.right, area.bottom),
        button_width(f, s),
        button_gap(f, s),
        px(8, f.scale),
    );
    let title = title.map(|r| (r.zone, rc(r.left, r.top, r.right, r.bottom)));
    let btns = parts
        .into_iter()
        .filter_map(|r| {
            let hit = hit_of(r.part)?;
            Some((hit, rc(r.left, r.top, r.right, r.bottom)))
        })
        .collect();
    (title, btns)
}

fn count_buttons(f: &FrameInfo, s: &CustomStyle) -> i32 {
    let (l, c, r) = zones(f, s);
    [l, c, r]
        .iter()
        .map(|z| {
            shared::zone_parts(*z)
                .iter()
                .filter(|p| hit_of(**p).is_some())
                .count() as i32
        })
        .sum()
}

/// The tab width: the title plus the buttons and some padding, like the BeOS
/// tab, but never wider than the window.
fn tab_width(f: &FrameInfo, s: &CustomStyle) -> i32 {
    if s.tab == 0 || f.w <= 0 {
        return f.w;
    }
    // The layout keeps `pad` at both ends and a half-pad gap around the
    // title, so the tab must hold those too for the full title to fit.
    let pad = px(8, f.scale);
    let gap = (pad / 2).max(1);
    let n = count_buttons(f, s);
    let need = title_width(f, s)
        + n * (button_width(f, s) + button_gap(f, s))
        + 2 * pad
        + 2 * gap
        + px(2, f.scale);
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
    // Pin and Roll up are extra buttons: their shapes stay the same in every
    // glyph style, with the chosen stroke weight.
    if matches!(hit, Hit::Pin | Hit::Rollup) {
        let t = match style {
            1 | 2 => px(2, f.scale).max(2),
            _ => u.max(1),
        };
        let top = cy - g / 2;
        match hit {
            Hit::Pin => {
                let cap = (t + px(1, f.scale)).max(2);
                c.fill(rc(cx - g / 2, top, cx + g / 2, top + cap), col);
                let body = px(2, f.scale).max(2);
                let neck = cy + px(1, f.scale);
                c.fill(rc(cx - body, top + cap, cx + body, neck), col);
                let needle = px(1, f.scale).max(1);
                let bottom = cy + g / 2 + px(1, f.scale);
                c.fill(rc(cx - needle, neck, cx + needle, bottom), col);
            }
            Hit::Rollup => {
                let bar = t.max(px(2, f.scale));
                c.fill(rc(cx - g / 2, top, cx + g / 2, top + bar), col);
                let th = px(5, f.scale).max(3);
                let tw = px(8, f.scale).max(5);
                let mid = top + bar + px(1, f.scale) + th / 2;
                triangle(c, cx, mid, tw, th, f.rolled, col);
            }
            _ => {}
        }
        return;
    }
    // Menu, Help and Always below keep their shapes in every glyph style.
    if matches!(hit, Hit::Menu | Hit::Help | Hit::Below) {
        let t = match style {
            1 | 2 => px(2, f.scale).max(2),
            _ => u.max(1),
        };
        match hit {
            Hit::Menu => {
                let bar = t.max(1);
                let gg = px(10, f.scale).max(7);
                let step = ((gg - bar) / 2).max(1);
                for i in 0..3 {
                    let y = cy - gg / 2 + i * step;
                    c.fill(rc(cx - gg / 2, y, cx + gg / 2, y + bar), col);
                }
            }
            Hit::Help => {
                let size = px(13, f.scale).max(10);
                let font = c.font_smooth("Segoe UI", size, true);
                c.text(
                    &font,
                    r,
                    "?",
                    col,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            Hit::Below => {
                let tw = px(10, f.scale).max(7);
                let th = px(5, f.scale).max(3);
                let bar = px(2, f.scale).max(1);
                let mid = cy - bar / 2 - px(1, f.scale);
                triangle(c, cx, mid, tw, th, true, col);
                c.fill(
                    rc(cx - tw / 2, cy + th / 2, cx + tw / 2, cy + th / 2 + bar),
                    col,
                );
            }
            _ => {}
        }
        return;
    }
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
        layout(f, &s).1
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
                // Body sides and bottom, and the top edge outside the tab.
                let tb = t_border;
                c.fill(rc(body.left, body.top, body.left + tb, body.bottom), border);
                c.fill(
                    rc(body.right - tb, body.top, body.right, body.bottom),
                    border,
                );
                c.fill(
                    rc(body.left, body.bottom - tb, body.right, body.bottom),
                    border,
                );
                // The top edge starts under the tab's side, so the inside
                // corner is filled and the border lines join.
                if tab == 1 {
                    c.fill(
                        rc(t.right - tb, body.top, body.right, body.top + tb),
                        border,
                    );
                } else {
                    c.fill(rc(body.left, body.top, t.left + tb, body.top + tb), border);
                }
                // The tab's top and sides. Its bottom edge stays open, so no
                // line runs between the tab and the window body.
                c.fill(rc(t.left, t.top, t.right, t.top + tb), border);
                c.fill(rc(t.left, t.top, t.left + tb, t.bottom), border);
                c.fill(rc(t.right - tb, t.top, t.right, t.bottom), border);
            }
        }

        // The title where the layout puts it, aligned to its zone.
        let (title_rect, btns) = layout(f, &s);
        if let Some((zone, r)) = title_rect {
            if r.right > r.left && !f.title.is_empty() {
                let size = title_font_px(f, &s);
                let font = c.font_smooth(font_name(s.font), size.max(c.sc(11)), s.bold);
                let align = match zone {
                    1 => DT_CENTER,
                    2 => DT_RIGHT,
                    _ => DT_LEFT,
                };
                let flags = align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX;
                if s.title_shadow {
                    let off = c.u().max(1);
                    let sh = rc(r.left + off, r.top + off, r.right + off, r.bottom + off);
                    c.text(&font, sh, &f.title, mix(cap1, 0x000000, 0.6), flags);
                }
                c.text(&font, r, &f.title, title_col, flags);
            }
        }

        let lights = s.button_style == 1;
        let squares = s.button_style == 2;
        let border_top = if !f.maximized && f.border > 0 {
            t_border
        } else {
            0
        };
        let hover_col = if f.active {
            s.hover
        } else {
            mix(s.hover, s.caption_inactive, 0.45)
        };
        let press_col = if f.active {
            s.pressed
        } else {
            mix(s.pressed, s.caption_inactive, 0.45)
        };
        for (hit, r) in btns {
            if hit == Hit::Icon {
                // The app icon sits centered in its button. Windows that have
                // no icon get the window box glyph instead.
                let side = px(16, f.scale)
                    .max(8)
                    .min((r.bottom - r.top - px(4, f.scale)).max(8));
                let cx = (r.left + r.right) / 2;
                let cy = (r.top + r.bottom) / 2;
                let boxr = rc(
                    cx - side / 2,
                    cy - side / 2,
                    cx - side / 2 + side,
                    cy - side / 2 + side,
                );
                if !c.draw_icon(f.icon, boxr) {
                    let ink = if f.active {
                        glyph
                    } else {
                        mix(glyph, s.caption_inactive, 0.35)
                    };
                    draw_glyph(c, f, Hit::Menu, r, ink, face, s.glyphs);
                }
                continue;
            }
            let down = f.pressed == Some(hit);
            let enabled = match hit {
                Hit::Min => f.can_min,
                Hit::Max => f.can_max,
                _ => true,
            };
            let toggle_on = (hit == Hit::Pin && f.pinned)
                || (hit == Hit::Rollup && f.rolled)
                || (hit == Hit::Below && f.below);
            let hovered = f.hover == Some(hit);
            let hovered = hovered && !down && enabled && !lights;
            let show_glyph = match s.glyph_mode {
                1 => f.hover == Some(hit),
                2 => false,
                _ => true,
            };
            if lights {
                let base = match hit {
                    Hit::Min => s.light_min,
                    Hit::Max => s.light_max,
                    Hit::Close => s.light_close,
                    _ => s.button,
                };
                let base = if toggle_on {
                    mix(base, glyph, 0.35)
                } else {
                    base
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
                if show_glyph {
                    let ink = if enabled {
                        mix(col, 0x000000, 0.62)
                    } else {
                        mix(col, face, 0.6)
                    };
                    draw_glyph(c, f, hit, r, ink, col, s.glyphs);
                }
            } else if squares {
                // Small square buttons in the button and close colors, with
                // the chosen glyph color. Classic glyphs and grey colors give
                // a Windows 9x look.
                let base = if hit == Hit::Close { close } else { button };
                let base = if toggle_on {
                    mix(base, glyph, 0.32)
                } else {
                    base
                };
                let base = if f.active {
                    base
                } else {
                    mix(base, s.caption_inactive, 0.55)
                };
                let hcol = if hit == Hit::Close {
                    mix(close, hover_col, 0.55)
                } else {
                    hover_col
                };
                let pcol = if hit == Hit::Close {
                    mix(close, press_col, 0.6)
                } else {
                    press_col
                };
                let col = if down {
                    pcol
                } else if hovered {
                    hcol
                } else if enabled {
                    base
                } else {
                    mix(base, face, 0.5)
                };
                let cx = (r.left + r.right) / 2;
                // Keep the square clear of the top border line and the edges of
                // a short caption, also inside a tab.
                let top = r.top.max(border_top);
                let avail = (r.bottom - top).max(1);
                let pad = px(2, f.scale).max(1);
                let side = px(14, f.scale).max(8).min((avail - 2 * pad).max(6));
                let cy = top + avail / 2;
                let half = side / 2;
                c.fill(
                    rc(cx - half, cy - half, cx - half + side, cy - half + side),
                    col,
                );
                if show_glyph {
                    let ink = if hit == Hit::Close {
                        close_glyph
                    } else {
                        glyph
                    };
                    let ink = if enabled { ink } else { mix(ink, col, 0.55) };
                    draw_glyph(c, f, hit, r, ink, col, s.glyphs);
                }
            } else {
                let base = if hit == Hit::Close { close } else { button };
                let base = if toggle_on {
                    mix(base, glyph, 0.32)
                } else {
                    base
                };
                let hcol = if hit == Hit::Close {
                    mix(close, hover_col, 0.55)
                } else {
                    hover_col
                };
                let pcol = if hit == Hit::Close {
                    mix(close, press_col, 0.6)
                } else {
                    press_col
                };
                let bg = if down {
                    pcol
                } else if hovered {
                    hcol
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
                } else if down || hovered {
                    let tint = if down { s.pressed } else { s.hover };
                    c.fill(r, mix(under, tint, 0.55));
                }
                let ink = if hit == Hit::Close {
                    close_glyph
                } else {
                    glyph
                };
                let col = if enabled { ink } else { mix(ink, under, 0.55) };
                let clear = if s.button_bg { bg } else { under };
                if show_glyph {
                    draw_glyph(c, f, hit, r, col, clear, s.glyphs);
                }
            }
        }
    }
}
