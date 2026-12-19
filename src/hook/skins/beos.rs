use std::cell::RefCell;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    GetDC, ReleaseDC, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
};

use crate::gfx::{px, rc, Canvas};
use crate::skin::{FrameInfo, Hit, Skin, HT_TOP, HT_TOPLEFT, HT_TOPRIGHT};

// BeOS R5 colours, measured from the real desktop.
const FRAME: u32 = 0xD8D8D8;
const FRAME_IDLE: u32 = 0xE8E8E8;
const OUTLINE: u32 = 0x989898;
const LIGHT: u32 = 0xFCFCFC;
const SHADOW: u32 = 0x888888;
const SHADOW_IDLE: u32 = 0x989898;
const BOTTOM_SHADOW: u32 = 0x606060;
const TAB_ACTIVE: u32 = 0xFCC800;
const TAB_INACTIVE: u32 = 0xD8D8D8;
const TAB_HIGHLIGHT: u32 = 0xFCFC64;
const TAB_HIGHLIGHT_IDLE: u32 = 0xFCFCFC;
const INK_ACTIVE: u32 = 0x000000;
const INK_INACTIVE: u32 = 0x505050;

/// Logical sizes: the tab is 19 rows high, the body frame is 5 pixels wide,
/// and a control is 14 pixels square.
const BORDER: i32 = 5;
const TAB_H: i32 = 19;
const CONTROL: i32 = 14;

pub struct Beos;

fn inset(r: RECT, n: i32) -> RECT {
    rc(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

/// The tab fills the top band above the body frame. The real frame sizes
/// come from the window so the tab always meets the frame, whatever caption
/// height Windows uses.
fn tab_h(f: &FrameInfo) -> i32 {
    (f.bar_bottom - f.border).max(0)
}

fn title_font(scale: f32) -> i32 {
    px(12, scale).max(1)
}

thread_local! {
    static TAB_WIDTH: RefCell<(String, u32, bool, i32, i32)> =
        const { RefCell::new((String::new(), 0, false, 0, 0)) };
}

/// Width of the title in the tab font, measured on a screen DC.
fn title_width(f: &FrameInfo) -> i32 {
    if f.title.is_empty() {
        return 0;
    }
    unsafe {
        let dc = GetDC(None);
        if dc.is_invalid() {
            return 0;
        }
        let c = Canvas { dc, scale: f.scale };
        let font = c.font("Swiss 721", title_font(f.scale), true);
        let w = c.text_width(&font, &f.title);
        let _ = ReleaseDC(None, dc);
        w
    }
}

/// The tab grows with its title: the title starts 36 pixels in, the zoom
/// control sits 18 pixels from the right edge, and a little room stays after
/// the title. A tab is never wider than the window.
fn tab_width(f: &FrameInfo) -> i32 {
    if f.w <= 0 {
        return 0;
    }
    let key_scale = f.scale.to_bits();
    let hit = TAB_WIDTH.with(|c| {
        let c = c.borrow();
        if c.0 == f.title && c.1 == key_scale && c.2 == f.can_max && c.3 == f.w {
            Some(c.4)
        } else {
            None
        }
    });
    if let Some(w) = hit {
        return w;
    }
    let extra = if f.can_max { 72 } else { 54 };
    let w = (title_width(f) + px(extra, f.scale)).clamp(0, f.w);
    TAB_WIDTH.with(|c| *c.borrow_mut() = (f.title.clone(), key_scale, f.can_max, f.w, w));
    w
}

/// Close control: 4 pixels in from the tab's left and top, 14 pixels square.
fn close_rect(f: &FrameInfo, tab_w: i32) -> RECT {
    let s = f.scale;
    let size = px(CONTROL, s);
    let x = px(4, s).min(tab_w);
    let y = px(4, s).min((tab_h(f) - size).max(0));
    rc(x, y, (x + size).min(tab_w), y + size)
}

/// Zoom control: 18 pixels in from the tab's right edge (4 + 14). A narrow
/// tab drops it before it can touch the title.
fn zoom_rect(f: &FrameInfo, tab_w: i32) -> Option<RECT> {
    if !f.can_max {
        return None;
    }
    let s = f.scale;
    let size = px(CONTROL, s);
    let right = tab_w - px(4, s);
    let left = right - size;
    let title_left = px(36, s);
    if left < title_left + px(4, s) {
        return None;
    }
    let y = px(4, s).min((tab_h(f) - size).max(0));
    Some(rc(left, y, right, y + size))
}

fn button_rects(f: &FrameInfo) -> Vec<(Hit, RECT)> {
    let tab_w = tab_width(f);
    let mut v = Vec::new();
    if tab_w <= 0 {
        return v;
    }
    let close = close_rect(f, tab_w);
    if close.right > close.left {
        v.push((Hit::Close, close));
    }
    if let Some(zoom) = zoom_rect(f, tab_w) {
        v.push((Hit::Max, zoom));
    }
    v
}

fn draw_control(c: &Canvas, f: &FrameInfo, hit: Hit, r: RECT) {
    let u = c.u();
    let down = f.pressed == Some(hit);
    let face = if f.active { TAB_ACTIVE } else { TAB_INACTIVE };
    let light = if f.active {
        TAB_HIGHLIGHT
    } else {
        TAB_HIGHLIGHT_IDLE
    };
    let inner = if down { c.shade(face, -0.15) } else { face };
    c.fill(r, inner);
    if down {
        c.ring(r, u, OUTLINE, light);
    } else {
        c.ring(r, u, light, OUTLINE);
    }
    let off = if down { u } else { 0 };
    let bw = r.right - r.left;
    let bh = r.bottom - r.top;
    let cx = r.left + bw / 2 + off;
    let cy = r.top + bh / 2 + off;
    let gs = (bh * 9 / 16).max(3 * u);
    let col = if f.active { INK_ACTIVE } else { INK_INACTIVE };
    let half = (gs / 2).max(u);
    match hit {
        Hit::Close => {
            c.cross(cx - u, cy - u, half - u, 2 * u, col);
        }
        Hit::Max => {
            if f.maximized {
                let s = (gs * 3 / 4).max(4 * u);
                let back = rc(cx - half + s / 2, cy - half, cx + half, cy - half + s);
                c.frame(back, u, col);
                let front = rc(cx - half, cy - half + s / 2, cx - half + s, cy + half);
                c.fill(front, inner);
                c.frame(front, u, col);
            } else {
                c.frame(rc(cx - half, cy - half, cx + half, cy + half), u, col);
            }
        }
        _ => {}
    }
}

impl Skin for Beos {
    fn name(&self) -> &'static str {
        "BeOS"
    }

    fn border(&self, scale: f32) -> i32 {
        px(BORDER, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(TAB_H, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        button_rects(f)
    }

    fn shape(&self, f: &FrameInfo) -> Option<Vec<RECT>> {
        // The tab sits on the top-left corner above the body frame. Everything
        // right of the tab above the frame is real desktop, so the window
        // shape leaves it out.
        let th = tab_h(f);
        let tw = tab_width(f);
        let mut v = Vec::new();
        if tw > 0 && th > 0 {
            v.push(rc(0, 0, tw, th));
        }
        v.push(rc(0, th, f.w, f.h));
        Some(v)
    }

    fn hit(&self, f: &FrameInfo, x: i32, y: i32) -> Option<Hit> {
        let th = tab_h(f);
        let tw = tab_width(f);
        if y < th && x < tw {
            // The whole tab is the drag handle; buttons were checked first.
            return Some(Hit::Caption);
        }
        // The top of the body frame, below the tab, is the top resize edge.
        if !f.maximized && y >= th && y < f.bar().bottom {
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
        let u = c.u();
        let s = f.scale;
        let th = tab_h(f);
        let tw = tab_width(f);

        // The body frame: a bevel ring around the client area, starting below
        // the tab row. The area right of the tab above the frame is cut out by
        // the window shape. The fill also covers the band between the tab and
        // the client on a maximized window, so no empty pixels stay black.
        {
            let body = rc(0, th, f.w, f.h);
            let (mid, dark) = if f.active {
                (FRAME, SHADOW)
            } else {
                (FRAME_IDLE, SHADOW_IDLE)
            };
            let b = f.border.max(1);
            let t = u.min(b);
            c.fill(body, mid);
            if f.border > 0 && !f.maximized {
                c.frame(body, t, OUTLINE);
                if f.active {
                    c.fill(
                        rc(body.left, body.bottom - t, body.right, body.bottom),
                        BOTTOM_SHADOW,
                    );
                }
                c.ring(inset(body, t), t, LIGHT, dark);
                c.frame(inset(body, b - t), t, OUTLINE);
            }
        }

        // The tab, flush with the window's top-left corner.
        if tw > 0 && th > 0 {
            let tab = rc(0, 0, tw, th);
            let face = if f.active { TAB_ACTIVE } else { TAB_INACTIVE };
            c.fill(tab, face);
            c.frame(tab, u.min(tw / 2).min(th / 2).max(1), OUTLINE);
            let inner = inset(tab, u);
            let hi = if f.active {
                TAB_HIGHLIGHT
            } else {
                TAB_HIGHLIGHT_IDLE
            };
            if inner.right > inner.left && inner.bottom > inner.top {
                c.fill(rc(inner.left, inner.top, inner.right, inner.top + u), hi);
            }
        }

        // Title: 36 pixels from the tab's left edge, 12-pixel bold text.
        let title_left = px(36, s);
        let zoom = zoom_rect(f, tw);
        let title_right = zoom.map(|r| r.left).unwrap_or(tw) - px(6, s);
        if title_right > title_left {
            let font = c.font("Swiss 721", title_font(s), true);
            c.text(
                &font,
                rc(title_left, 0, title_right, th),
                &f.title,
                if f.active { INK_ACTIVE } else { INK_INACTIVE },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        for (hit, r) in button_rects(f) {
            draw_control(c, f, hit, r);
        }
    }
}
