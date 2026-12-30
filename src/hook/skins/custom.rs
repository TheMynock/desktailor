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

fn luma(rgb: u32) -> f32 {
    let r = ((rgb >> 16) & 0xFF) as f32;
    let g = ((rgb >> 8) & 0xFF) as f32;
    let b = (rgb & 0xFF) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) / 255.0
}

/// The four window corner radii in pixels: top left, top right, bottom left
/// and bottom right. All zero when square or maximized.
fn corner_px(f: &FrameInfo, s: &CustomStyle) -> [i32; 4] {
    if f.maximized {
        return [0; 4];
    }
    s.corner_radii().map(|r| {
        let logical = (r as i32).clamp(0, 24);
        ((logical as f32) * f.scale).round().max(0.0) as i32
    })
}

/// The inset of one side of a rounded corner at row `y` of a shape `h` high,
/// with `top` and `bottom` corner radii on that side.
fn corner_inset(y: i32, h: i32, top: i32, bottom: i32) -> i32 {
    if h <= 0 {
        return 0;
    }
    let (rad, dy) = if top > 0 && y < top {
        (top, top - 1 - y)
    } else if bottom > 0 && y >= h - bottom {
        (bottom, y - (h - bottom))
    } else {
        return 0;
    };
    if dy > 0 {
        let d = (rad * rad - dy * dy).max(0) as f32;
        rad - d.sqrt().floor() as i32
    } else {
        0
    }
}

/// A rounded frame ring, `t` thick, drawn inside `r` in one colour. `radii`
/// are the four corner radii: top left, top right, bottom left, bottom right.
fn round_frame(c: &Canvas, r: RECT, t: i32, radii: [i32; 4], col: u32) {
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    if w <= 0 || h <= 0 || t <= 0 {
        return;
    }
    let cap = (w / 2).min(h / 2).max(0);
    let rad = radii.map(|v| v.clamp(0, cap));
    if rad.iter().all(|v| *v <= 0) {
        c.frame(r, t, col);
        return;
    }
    let inner_h = h - 2 * t;
    let inner_w = w - 2 * t;
    let inner_cap = (inner_w / 2).min(inner_h / 2).max(0);
    let inner = rad.map(|v| (v - t).max(0).min(inner_cap));
    for y in 0..h {
        let ol = corner_inset(y, h, rad[0], rad[2]);
        let or = corner_inset(y, h, rad[1], rad[3]);
        let left = r.left + ol;
        let right = r.right - or;
        if right <= left {
            continue;
        }
        let iy = y - t;
        if inner_h <= 0 || iy < 0 || iy >= inner_h {
            c.fill(rc(left, r.top + y, right, r.top + y + 1), col);
            continue;
        }
        let il = corner_inset(iy, inner_h, inner[0], inner[2]);
        let ir = corner_inset(iy, inner_h, inner[1], inner[3]);
        let il_abs = (r.left + t + il).max(left);
        let ir_abs = (r.right - t - ir).min(right);
        if il_abs > left {
            c.fill(rc(left, r.top + y, il_abs, r.top + y + 1), col);
        }
        if right > ir_abs {
            c.fill(rc(ir_abs, r.top + y, right, r.top + y + 1), col);
        }
    }
}

/// One row of the glass finish: an airy blue-gray tint, a bright glossy
/// sheen at the top, a deeper shade lower down, and a pale reflection strip
/// above the bottom edge.
fn glass_row(base: u32, t: f32) -> u32 {
    let lift = if luma(base) > 0.55 { 0.10 } else { 0.17 };
    let mut out = mix(base, 0x8FAAC4, lift);
    if t < 0.50 {
        let k = (1.0 - t / 0.50) * 0.40;
        out = mix(out, 0xFFFFFF, k);
    } else if t > 0.58 {
        let k = ((t - 0.58) / 0.42).clamp(0.0, 1.0) * 0.28;
        out = mix(out, 0x000000, k);
    }
    if t > 0.84 {
        let k = ((t - 0.84) / 0.16).clamp(0.0, 1.0) * 0.22;
        out = mix(out, 0xDCEAF6, k);
    }
    out
}

/// One row of the frosted finish: a soft milky veil, a little lighter at the
/// top, with faint grain and a pale reflection at the bottom so it reads as
/// frosted glass rather than flat paint.
fn frost_row(base: u32, t: f32, y: i32) -> u32 {
    let veil = 0.30 - 0.12 * t.clamp(0.0, 1.0);
    let tint = if luma(base) > 0.62 {
        0xF4F7FA
    } else {
        0xE6EEF6
    };
    let mut out = mix(base, tint, veil);
    if (y / 2) % 2 == 0 {
        out = mix(out, 0xFFFFFF, 0.035);
    } else {
        out = mix(out, 0x000000, 0.015);
    }
    if t > 0.82 {
        let k = ((t - 0.82) / 0.18).clamp(0.0, 1.0) * 0.12;
        out = mix(out, 0xFFFFFF, k);
    }
    out
}

fn caption_row(s: &CustomStyle, a: u32, b: u32, t: f32, y: i32) -> u32 {
    let base = match s.gradient {
        1 => mix(a, b, t),
        2 => mix(a, b, t),
        _ => a,
    };
    match s.surface {
        1 => glass_row(base, t),
        2 => frost_row(base, t, y),
        _ => base,
    }
}

fn fill_caption(c: &Canvas, r: RECT, s: &CustomStyle, active: bool) {
    let (a, b) = caption_colors(s, active);
    let h = (r.bottom - r.top).max(1);
    // A horizontal gradient with glass or frosted keeps the gradient and adds
    // the top highlight line; row-by-row blending would be too slow on a wide
    // caption.
    if s.gradient == 1 {
        c.gradient_h(r, &[(a, 0.0), (b, 1.0)]);
        match s.surface {
            1 => {
                c.fill(
                    rc(r.left, r.top, r.right, r.top + 1),
                    mix(mix(a, b, 0.5), 0xFFFFFF, 0.44),
                );
                c.fill(
                    rc(r.left, r.bottom - 1, r.right, r.bottom),
                    mix(mix(a, b, 0.5), 0xDCEAF6, 0.26),
                );
            }
            2 => {
                let mid = mix(a, b, 0.5);
                let tint = if luma(mid) > 0.62 { 0xF2F5F9 } else { 0xE2EAF2 };
                c.fill(
                    rc(r.left, r.top, r.right, r.top + 1),
                    mix(mid, 0xFFFFFF, 0.54),
                );
                c.fill(
                    rc(r.left, r.bottom - 1, r.right, r.bottom),
                    mix(mid, tint, 0.30),
                );
            }
            _ => {}
        }
        return;
    }
    if s.surface == 0 {
        match s.gradient {
            2 => c.gradient_v(r, &[(a, 0.0), (b, 1.0)]),
            _ => c.fill(r, a),
        }
        return;
    }
    for y in 0..h {
        let t = if h <= 1 {
            0.0
        } else {
            y as f32 / (h - 1) as f32
        };
        let col = caption_row(s, a, b, t, y);
        c.fill(rc(r.left, r.top + y, r.right, r.top + y + 1), col);
    }
    // A bright inner edge along the top sells the glass or frosted finish.
    let base = caption_row(s, a, b, 0.0, 0);
    let k = if s.surface == 1 { 0.46 } else { 0.56 };
    c.fill(
        rc(r.left, r.top, r.right, r.top + 1),
        mix(base, 0xFFFFFF, k),
    );
}

/// A title bar look that uses the custom style. The Custom skin reads the
/// style from the shared block; the built-in Gruvbox and Dracula title bars
/// keep a fixed copy.
pub trait Look: Send + Sync {
    fn name(&self) -> &'static str;
    fn style(&self) -> CustomStyle;
}

impl<T: Look> Skin for T {
    fn name(&self) -> &'static str {
        Look::name(self)
    }

    fn border(&self, scale: f32) -> i32 {
        let s = Look::style(self);
        px((s.border_w as i32).clamp(1, 4), scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        let s = Look::style(self);
        px((s.caption_h as i32).clamp(18, 48), scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        let s = Look::style(self);
        layout(f, &s).1
    }

    fn shape(&self, f: &FrameInfo) -> Option<Vec<RECT>> {
        let s = Look::style(self);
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

    fn corner_radii(&self, f: &FrameInfo) -> [i32; 4] {
        let s = Look::style(self);
        corner_px(f, &s)
    }

    fn hit(&self, f: &FrameInfo, x: i32, y: i32) -> Option<Hit> {
        let s = Look::style(self);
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
        let s: CustomStyle = Look::style(self);
        let cl = f.client;
        let bar = f.bar();
        let tab = s.tab.min(2);
        let rad = corner_px(f, &s);
        let (cap1, cap2) = caption_colors(&s, f.active);
        let face = cap1;
        // The accent color in use, for the optional accent parts of the skin.
        let accent = shared::read_accent().unwrap_or(0x3DAEE9);
        let title_col = if f.active { s.text } else { s.text_inactive };
        let title_col = if s.accent_title && f.active {
            accent
        } else {
            title_col
        };
        let border = if f.active {
            if s.accent_border {
                accent
            } else {
                s.border
            }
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
                if rad.iter().any(|v| *v > 0) {
                    round_frame(c, full, t_border, rad, border);
                } else {
                    c.frame(full, t_border, border);
                }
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

        // A thin accent line along the top of the caption or tab.
        if s.accent_line && f.active {
            let line = px(2, f.scale).max(1);
            let top = if tab == 0 { bar } else { tab_rect(f, &s) };
            c.fill(rc(top.left, top.top, top.right, top.top + line), accent);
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
        let bars = s.button_style == 3;
        let border_top = if !f.maximized && f.border > 0 {
            t_border
        } else {
            0
        };
        let hover_col = if f.active {
            if s.accent_hover {
                accent
            } else {
                s.hover
            }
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
            let hovered = hovered && !down && enabled && !lights && !bars;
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
            } else if bars {
                // Thick vertical bars that start at the top of the title bar,
                // below the border, and run about three quarters of the way
                // down. Each one has its own color, like the stop lights.
                let top = r.top.max(border_top);
                let avail = (r.bottom - top).max(1);
                let h = ((avail * 3 + 2) / 4).max(2);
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
                let w = px(8, f.scale)
                    .max(4)
                    .min((r.right - r.left - px(4, f.scale)).max(4));
                let x = (r.left + r.right) / 2 - w / 2;
                c.fill(rc(x, top, x + w, top + h), col);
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

    fn has_part(&self, part: u32) -> bool {
        let s = Look::style(self);
        [s.layout_left, s.layout_center, s.layout_right]
            .iter()
            .any(|z| shared::zone_parts(*z).contains(&part))
    }

    fn icon_menu(&self) -> bool {
        Look::style(self).icon_menu
    }
}

impl Look for Custom {
    fn name(&self) -> &'static str {
        "Custom"
    }

    fn style(&self) -> CustomStyle {
        shared::read_custom()
    }
}

/// A built-in title bar drawn with the custom style: fixed colors, height,
/// border and button style, the same as one of the built-in layouts.
pub struct Builtin {
    pub name: &'static str,
    pub look: fn() -> CustomStyle,
}

impl Look for Builtin {
    fn name(&self) -> &'static str {
        self.name
    }

    fn style(&self) -> CustomStyle {
        (self.look)()
    }
}

/// The settings the three built-in color-scheme looks share: a 24-pixel
/// caption, a 2-pixel border, bold Segoe UI title on the left, Minimize,
/// Maximize and Close on the right, and vertical bar buttons.
fn builtin_style() -> CustomStyle {
    CustomStyle {
        caption_h: 24,
        border_w: 2,
        font: 0,
        bold: true,
        glyphs: 0,
        glyph_mode: 0,
        button_style: 3,
        button_bg: false,
        button_width: 24,
        button_gap: 0,
        gradient: 0,
        surface: 0,
        tab: 0,
        corner_radius: 0,
        layout_left: shared::pack_zone(["title"]),
        layout_center: 0,
        layout_right: shared::pack_zone(["min", "max", "close"]),
        icon_menu: true,
        title_shadow: false,
        ..CustomStyle::default()
    }
}

/// Gruvbox Dark: a warm charcoal caption with cream text.
pub fn gruvbox_dark() -> CustomStyle {
    CustomStyle {
        caption: 0x3C3836,
        caption_inactive: 0x32302F,
        caption_end: 0x282828,
        caption_end_inactive: 0x282828,
        text: 0xFBF1C7,
        text_inactive: 0xA89984,
        border: 0x504945,
        button: 0x504945,
        glyph: 0xEBDBB2,
        close: 0xCC241D,
        close_glyph: 0xFBF1C7,
        hover: 0x665C54,
        pressed: 0x1D2021,
        light_min: 0xFABD2F,
        light_max: 0xB8BB26,
        light_close: 0xFB4934,
        ..builtin_style()
    }
}

/// Gruvbox Light: a soft cream caption with dark warm gray text.
pub fn gruvbox_light() -> CustomStyle {
    CustomStyle {
        caption: 0xEBDBB2,
        caption_inactive: 0xD5C4A1,
        caption_end: 0xD5C4A1,
        caption_end_inactive: 0xD5C4A1,
        text: 0x282828,
        text_inactive: 0x7C6F64,
        border: 0xA89984,
        button: 0xD5C4A1,
        glyph: 0x3C3836,
        close: 0xCC241D,
        close_glyph: 0xFBF1C7,
        hover: 0xBDAE93,
        pressed: 0xA89984,
        light_min: 0xB57614,
        light_max: 0x79740E,
        light_close: 0x9D0006,
        ..builtin_style()
    }
}

/// Dracula: a purple-gray caption with a lavender border, and bar buttons in
/// the pale peach, mint and orchid of the Dracula title bar.
pub fn dracula() -> CustomStyle {
    CustomStyle {
        caption: 0x282A36,
        caption_inactive: 0x21222C,
        caption_end: 0x44475A,
        caption_end_inactive: 0x282A36,
        text: 0xF8F8F2,
        text_inactive: 0x6272A4,
        border: 0x9571C3,
        button: 0x44475A,
        glyph: 0xF8F8F2,
        close: 0xCE83DF,
        close_glyph: 0xF8F8F2,
        hover: 0x6272A4,
        pressed: 0x191A21,
        light_min: 0xF5C4A1,
        light_max: 0x84F2B6,
        light_close: 0xCE83DF,
        ..builtin_style()
    }
}
