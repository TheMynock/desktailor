//! Tiny shared-memory block: the host writes settings, hooked processes read
//! them. `host_pid` lets the DLL notice that the host died and detach itself.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, AtomicPtr, AtomicU32, Ordering};
use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT};
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};

#[repr(C)]
pub struct Shared {
    pub host_pid: AtomicU32,
    pub skin: AtomicU32,
    /// 1 = keep Windows' own frame geometry (fat caption), only repaint it.
    pub native_layout: AtomicU32,
    // The custom skin, added after the first three fields so an older hook
    // reads the fields it knows and ignores the rest.
    pub custom_caption: AtomicU32,
    pub custom_caption_inactive: AtomicU32,
    pub custom_text: AtomicU32,
    pub custom_text_inactive: AtomicU32,
    pub custom_border: AtomicU32,
    pub custom_button: AtomicU32,
    pub custom_glyph: AtomicU32,
    pub custom_close: AtomicU32,
    pub custom_close_glyph: AtomicU32,
    pub custom_height: AtomicU32,
    pub custom_thickness: AtomicU32,
    pub custom_font: AtomicU32,
    pub custom_bold: AtomicU32,
    pub custom_glyphs: AtomicU32,
    pub custom_title_align: AtomicU32,
    pub custom_button_side: AtomicU32,
    pub custom_button_order: AtomicU32,
    pub custom_button_style: AtomicU32,
    pub custom_button_bg: AtomicU32,
    pub custom_gradient: AtomicU32,
    pub custom_caption_end: AtomicU32,
    pub custom_caption_end_inactive: AtomicU32,
    pub custom_light_min: AtomicU32,
    pub custom_light_max: AtomicU32,
    pub custom_light_close: AtomicU32,
    pub custom_tab: AtomicU32,
    // The title bar layout: three zones packed three bits per part.
    pub custom_layout_left: AtomicU32,
    pub custom_layout_center: AtomicU32,
    pub custom_layout_right: AtomicU32,
    /// 0 always, 1 only on hover, 2 no glyph.
    pub custom_glyph_mode: AtomicU32,
    /// True: a click on the app icon opens the window menu.
    pub custom_icon_menu: AtomicU32,
    /// True: draw a shadow under the title text.
    pub custom_title_shadow: AtomicU32,
    /// Button width and gap in logical pixels.
    pub custom_button_width: AtomicU32,
    pub custom_button_gap: AtomicU32,
    /// Button fill colors on hover and while pressed.
    pub custom_hover: AtomicU32,
    pub custom_pressed: AtomicU32,
    /// What a double click on the caption does: 0 maximize, 1 roll up,
    /// 2 minimize, 3 nothing.
    pub double_click: AtomicU32,
    /// 0 solid, 1 glass, 2 frosted.
    pub custom_surface: AtomicU32,
    /// Rounded window corners in logical pixels, 0 to 24.
    pub custom_corner_radius: AtomicU32,
    /// The accent color in use, 0xRRGGBB, for the skins with an accent mark.
    pub accent: AtomicU32,
    /// The custom title bar accent options: frame, top line, title and hover.
    pub custom_accent_border: AtomicU32,
    pub custom_accent_line: AtomicU32,
    pub custom_accent_title: AtomicU32,
    pub custom_accent_hover: AtomicU32,
    /// Per-corner window rounding in logical pixels: top left, top right,
    /// bottom left and bottom right.
    pub custom_corner_tl: AtomicU32,
    pub custom_corner_tr: AtomicU32,
    pub custom_corner_bl: AtomicU32,
    pub custom_corner_br: AtomicU32,
}

// Parts of the custom title bar layout, packed four bits each in a zone.
pub const PART_TITLE: u32 = 1;
pub const PART_MIN: u32 = 2;
pub const PART_MAX: u32 = 3;
pub const PART_CLOSE: u32 = 4;
pub const PART_PIN: u32 = 5;
pub const PART_ROLLUP: u32 = 6;
pub const PART_ICON: u32 = 7;
pub const PART_MENU: u32 = 8;
pub const PART_HELP: u32 = 9;
pub const PART_BELOW: u32 = 10;
/// Most parts one zone number can hold. Four bits per part fit in a u32.
pub const ZONE_SLOTS: usize = 8;

/// Turn a config word ("title", "min", "max", "close", "pin", "rollup",
/// "icon", "menu", "help", "below") into a part code.
pub fn part_code(word: &str) -> u32 {
    match word.trim().to_lowercase().as_str() {
        "title" => PART_TITLE,
        "min" | "minimize" | "minimise" => PART_MIN,
        "max" | "maximize" | "maximise" => PART_MAX,
        "close" => PART_CLOSE,
        "pin" | "pinned" => PART_PIN,
        "rollup" | "roll-up" | "roll_up" | "shade" => PART_ROLLUP,
        "icon" | "app" | "appicon" | "app_icon" => PART_ICON,
        "menu" | "windowmenu" | "window_menu" | "sysmenu" => PART_MENU,
        "help" => PART_HELP,
        "below" | "bottom" | "alwaysbelow" | "always_below" => PART_BELOW,
        _ => 0,
    }
}

/// The config word of a part code.
pub fn part_word(part: u32) -> &'static str {
    match part {
        PART_TITLE => "title",
        PART_MIN => "min",
        PART_MAX => "max",
        PART_CLOSE => "close",
        PART_PIN => "pin",
        PART_ROLLUP => "rollup",
        PART_ICON => "icon",
        PART_MENU => "menu",
        PART_HELP => "help",
        PART_BELOW => "below",
        _ => "",
    }
}

/// Pack up to `ZONE_SLOTS` parts, in order, into one zone number.
pub fn pack_zone<'a>(words: impl IntoIterator<Item = &'a str>) -> u32 {
    let mut v = 0u32;
    for (i, word) in words.into_iter().take(ZONE_SLOTS).enumerate() {
        v |= (part_code(word) & 15) << (i * 4);
    }
    v
}

/// The parts of a packed zone, in order, with no empty slot.
pub fn zone_parts(v: u32) -> Vec<u32> {
    (0..ZONE_SLOTS)
        .map(|i| (v >> (i * 4)) & 15)
        .filter(|p| *p != 0)
        .collect()
}

/// A placed title bar part: its code, its zone (0 left, 1 center, 2 right)
/// and its rectangle (left, top, right, bottom).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PartRect {
    pub part: u32,
    pub zone: u32,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Lay out the parts of the custom title bar in its caption area. The title
/// stretches across the free space of its zone; the buttons keep `button_w`,
/// with `gap` empty pixels between them. `pad` is the empty space at both
/// ends of the caption. Returns the title rectangle (when the title is on the
/// bar) and the button rectangles.
pub fn layout_titlebar(
    left: u32,
    center: u32,
    right: u32,
    area: (i32, i32, i32, i32),
    button_w: i32,
    gap: i32,
    pad: i32,
) -> (Option<PartRect>, Vec<PartRect>) {
    let zones = [zone_parts(left), zone_parts(center), zone_parts(right)];
    let (l, t, r, b) = area;
    let bw = button_w.max(1);
    let gap = gap.clamp(0, 64);
    let step = bw + gap;
    let pad = pad.max(0);
    let pgap = (pad / 2).max(1);
    let inner_l = l + pad;
    let inner_r = (r - pad).max(inner_l);
    let mid = (l + r) / 2;
    let count = |z: usize| zones[z].iter().filter(|p| **p != PART_TITLE).count() as i32;
    let span_n = |n: i32| if n > 0 { n * step - gap } else { 0 };
    let span = |z: usize| span_n(count(z));
    let mid_x = |lo: i32, hi: i32| -> i32 {
        let w = span(1);
        let hi = (hi - w).max(lo);
        (mid - w / 2).clamp(lo, hi)
    };
    let mk = |part: u32, zone: usize, x: i32, w: i32| PartRect {
        part,
        zone: zone as u32,
        left: x,
        top: t,
        right: x + w.max(0),
        bottom: b,
    };
    let mut out: Vec<PartRect> = Vec::new();
    let mut title: Option<PartRect> = None;
    let title_zone = (0..3).find(|&z| zones[z].contains(&PART_TITLE));
    let lw = span(0);
    let rw = span(2);
    let cw = span(1);
    match title_zone {
        Some(0) => {
            let before = zones[0].iter().position(|p| *p == PART_TITLE).unwrap() as i32;
            let after = count(0) - before;
            let start = inner_l + before * step;
            let hi = inner_r - rw - if rw > 0 { pgap } else { 0 };
            let boundary = if cw > 0 {
                mid_x(inner_l, hi) - pgap
            } else if rw > 0 {
                inner_r - rw - pgap
            } else {
                inner_r
            };
            let tw = (boundary - start - span_n(after)).max(0);
            title = Some(mk(PART_TITLE, 0, start, tw));
            let mut x = inner_l;
            for &part in &zones[0] {
                if part == PART_TITLE {
                    x = start + tw + if after > 0 { gap } else { 0 };
                } else {
                    out.push(mk(part, 0, x, bw));
                    x += step;
                }
            }
            let mut x = mid_x(inner_l, hi);
            for &part in &zones[1] {
                if part != PART_TITLE {
                    out.push(mk(part, 1, x, bw));
                    x += step;
                }
            }
            let mut x = inner_r - rw;
            for &part in &zones[2] {
                if part != PART_TITLE {
                    out.push(mk(part, 2, x, bw));
                    x += step;
                }
            }
        }
        Some(1) => {
            let free_l = inner_l + lw + if lw > 0 { pgap } else { 0 };
            let free_r = inner_r - rw - if rw > 0 { pgap } else { 0 };
            let tw = (free_r - free_l - cw).max(0);
            let group_w = cw + tw;
            let hi = (free_r - group_w).max(free_l);
            let gx = (mid - group_w / 2).clamp(free_l, hi);
            let mut x = gx;
            for &part in &zones[1] {
                if part == PART_TITLE {
                    title = Some(mk(PART_TITLE, 1, x, tw));
                    x += tw;
                } else {
                    out.push(mk(part, 1, x, bw));
                    x += step;
                }
            }
            let mut x = inner_l;
            for &part in &zones[0] {
                if part != PART_TITLE {
                    out.push(mk(part, 0, x, bw));
                    x += step;
                }
            }
            let mut x = inner_r - rw;
            for &part in &zones[2] {
                if part != PART_TITLE {
                    out.push(mk(part, 2, x, bw));
                    x += step;
                }
            }
        }
        Some(2) => {
            let before = zones[2].iter().position(|p| *p == PART_TITLE).unwrap() as i32;
            let after = count(2) - before;
            let title_end = inner_r - span_n(after);
            let lo = inner_l + lw + if lw > 0 { pgap } else { 0 };
            let boundary = if cw > 0 {
                mid_x(lo, inner_r) + cw + pgap
            } else if lw > 0 {
                inner_l + lw + pgap
            } else {
                inner_l
            };
            let tw = (title_end - boundary - span_n(before)).max(0);
            let title_start = title_end - tw;
            title = Some(mk(PART_TITLE, 2, title_start, tw));
            let mut x = title_start - span_n(before);
            for &part in &zones[2] {
                if part == PART_TITLE {
                    x = title_end + if after > 0 { gap } else { 0 };
                } else {
                    out.push(mk(part, 2, x, bw));
                    x += step;
                }
            }
            let mut x = inner_l;
            for &part in &zones[0] {
                if part != PART_TITLE {
                    out.push(mk(part, 0, x, bw));
                    x += step;
                }
            }
            let mut x = mid_x(lo, inner_r);
            for &part in &zones[1] {
                if part != PART_TITLE {
                    out.push(mk(part, 1, x, bw));
                    x += step;
                }
            }
        }
        _ => {
            let lo = inner_l + lw + if lw > 0 { pgap } else { 0 };
            let hi = inner_r - rw - if rw > 0 { pgap } else { 0 };
            let mut x = inner_l;
            for &part in &zones[0] {
                out.push(mk(part, 0, x, bw));
                x += step;
            }
            let mut x = mid_x(lo, hi);
            for &part in &zones[1] {
                out.push(mk(part, 1, x, bw));
                x += step;
            }
            let mut x = inner_r - rw;
            for &part in &zones[2] {
                out.push(mk(part, 2, x, bw));
                x += step;
            }
        }
    }
    (title, out)
}

/// The look of the custom skin, as the host writes it into the shared block.
/// Colors are 0xRRGGBB.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CustomStyle {
    pub caption: u32,
    pub caption_inactive: u32,
    pub text: u32,
    pub text_inactive: u32,
    pub border: u32,
    pub button: u32,
    pub glyph: u32,
    pub close: u32,
    pub close_glyph: u32,
    /// Caption height in logical pixels, 18 to 48.
    pub caption_h: u32,
    /// Frame thickness in logical pixels, 1 to 4.
    pub border_w: u32,
    /// 0 Segoe UI, 1 Arial, 2 Tahoma, 3 Verdana.
    pub font: u32,
    pub bold: bool,
    /// 0 lines, 1 bold, 2 classic, 3 triangles.
    pub glyphs: u32,
    /// 0 always, 1 only on hover, 2 no glyph.
    pub glyph_mode: u32,
    /// 0 left, 1 centered.
    pub title_align: u32,
    /// 0 right side, 1 left side.
    pub button_side: u32,
    /// 0..5: place in the button order list.
    pub button_order: u32,
    /// 0 box buttons, 1 round stop lights, 2 small square buttons,
    /// 3 vertical bars that hang from the top edge.
    pub button_style: u32,
    /// False draws glyphs directly on the caption, without a button box.
    pub button_bg: bool,
    /// 0 solid, 1 left to right, 2 top to bottom.
    pub gradient: u32,
    /// 0 solid, 1 glass, 2 frosted.
    pub surface: u32,
    pub caption_end: u32,
    pub caption_end_inactive: u32,
    /// The colors of the three stop lights and the vertical bars: minimize,
    /// maximize, close.
    pub light_min: u32,
    pub light_max: u32,
    pub light_close: u32,
    /// 0 full width, 1 tab on the left, 2 tab on the right.
    pub tab: u32,
    /// Rounded window corners in logical pixels, 0 to 24.
    pub corner_radius: u32,
    /// The left, center and right title bar zones, packed four bits per part.
    pub layout_left: u32,
    pub layout_center: u32,
    pub layout_right: u32,
    /// True: a click on the app icon opens the window menu.
    pub icon_menu: bool,
    /// True: draw a shadow under the title text.
    pub title_shadow: bool,
    /// Button width and gap in logical pixels.
    pub button_width: u32,
    pub button_gap: u32,
    /// Button fill colors on hover and while pressed.
    pub hover: u32,
    pub pressed: u32,
    /// True: the frame uses the accent color when the window is active.
    pub accent_border: bool,
    /// True: a thin accent line along the top of the caption or tab.
    pub accent_line: bool,
    /// True: the title text uses the accent color when the window is active.
    pub accent_title: bool,
    /// True: the button hover fill uses the accent color.
    pub accent_hover: bool,
    /// Per-corner window rounding in logical pixels, 0 to 24: top left, top
    /// right, bottom left and bottom right.
    pub corner_tl: u32,
    pub corner_tr: u32,
    pub corner_bl: u32,
    pub corner_br: u32,
}

impl CustomStyle {
    /// The four corner radii in logical pixels: top left, top right, bottom
    /// left and bottom right. A look that only sets `corner_radius` keeps its
    /// old rounded corners on all four sides.
    pub fn corner_radii(&self) -> [u32; 4] {
        if self.corner_tl == 0
            && self.corner_tr == 0
            && self.corner_bl == 0
            && self.corner_br == 0
            && self.corner_radius > 0
        {
            [self.corner_radius; 4]
        } else {
            [self.corner_tl, self.corner_tr, self.corner_bl, self.corner_br]
        }
    }
}

impl Default for CustomStyle {
    fn default() -> Self {
        CustomStyle {
            caption: 0x252A30,
            caption_inactive: 0x20252A,
            text: 0xFFFFFF,
            text_inactive: 0x8D99A6,
            border: 0x3A424B,
            button: 0x2E353D,
            glyph: 0xDBE3EB,
            close: 0xC4423A,
            close_glyph: 0xFFFFFF,
            caption_h: 29,
            border_w: 1,
            font: 0,
            bold: true,
            glyphs: 0,
            glyph_mode: 0,
            title_align: 0,
            button_side: 0,
            button_order: 0,
            button_style: 0,
            button_bg: true,
            gradient: 0,
            surface: 0,
            caption_end: 0x3A444F,
            caption_end_inactive: 0x2A3138,
            light_min: 0xFEBC2E,
            light_max: 0x28C840,
            light_close: 0xFF5F57,
            tab: 0,
            corner_radius: 0,
            layout_left: pack_zone(["title"]),
            layout_center: 0,
            layout_right: pack_zone(["min", "max", "close"]),
            icon_menu: true,
            title_shadow: false,
            button_width: 44,
            button_gap: 0,
            hover: 0x3D4852,
            pressed: 0x1B2026,
            accent_border: false,
            accent_line: false,
            accent_title: false,
            accent_hover: false,
            corner_tl: 0,
            corner_tr: 0,
            corner_bl: 0,
            corner_br: 0,
        }
    }
}

impl Shared {
    /// Copy the custom skin's look into the shared block. Host side only.
    pub fn write_custom(&self, s: &CustomStyle) {
        self.custom_caption.store(s.caption, Ordering::SeqCst);
        self.custom_caption_inactive
            .store(s.caption_inactive, Ordering::SeqCst);
        self.custom_text.store(s.text, Ordering::SeqCst);
        self.custom_text_inactive
            .store(s.text_inactive, Ordering::SeqCst);
        self.custom_border.store(s.border, Ordering::SeqCst);
        self.custom_button.store(s.button, Ordering::SeqCst);
        self.custom_glyph.store(s.glyph, Ordering::SeqCst);
        self.custom_close.store(s.close, Ordering::SeqCst);
        self.custom_close_glyph
            .store(s.close_glyph, Ordering::SeqCst);
        self.custom_height.store(s.caption_h, Ordering::SeqCst);
        self.custom_thickness.store(s.border_w, Ordering::SeqCst);
        self.custom_font.store(s.font, Ordering::SeqCst);
        self.custom_bold.store(u32::from(s.bold), Ordering::SeqCst);
        self.custom_glyphs.store(s.glyphs, Ordering::SeqCst);
        self.custom_title_align
            .store(s.title_align, Ordering::SeqCst);
        self.custom_button_side
            .store(s.button_side, Ordering::SeqCst);
        self.custom_button_order
            .store(s.button_order, Ordering::SeqCst);
        self.custom_button_style
            .store(s.button_style, Ordering::SeqCst);
        self.custom_button_bg
            .store(u32::from(s.button_bg), Ordering::SeqCst);
        self.custom_gradient.store(s.gradient, Ordering::SeqCst);
        self.custom_surface.store(s.surface, Ordering::SeqCst);
        self.custom_caption_end
            .store(s.caption_end, Ordering::SeqCst);
        self.custom_caption_end_inactive
            .store(s.caption_end_inactive, Ordering::SeqCst);
        self.custom_light_min.store(s.light_min, Ordering::SeqCst);
        self.custom_light_max.store(s.light_max, Ordering::SeqCst);
        self.custom_light_close
            .store(s.light_close, Ordering::SeqCst);
        self.custom_tab.store(s.tab, Ordering::SeqCst);
        self.custom_corner_radius
            .store(s.corner_radius, Ordering::SeqCst);
        self.custom_layout_left
            .store(s.layout_left, Ordering::SeqCst);
        self.custom_layout_center
            .store(s.layout_center, Ordering::SeqCst);
        self.custom_layout_right
            .store(s.layout_right, Ordering::SeqCst);
        self.custom_glyph_mode.store(s.glyph_mode, Ordering::SeqCst);
        self.custom_icon_menu
            .store(u32::from(s.icon_menu), Ordering::SeqCst);
        self.custom_title_shadow
            .store(u32::from(s.title_shadow), Ordering::SeqCst);
        self.custom_button_width
            .store(s.button_width, Ordering::SeqCst);
        self.custom_button_gap.store(s.button_gap, Ordering::SeqCst);
        self.custom_hover.store(s.hover, Ordering::SeqCst);
        self.custom_pressed.store(s.pressed, Ordering::SeqCst);
        self.custom_accent_border
            .store(u32::from(s.accent_border), Ordering::SeqCst);
        self.custom_accent_line
            .store(u32::from(s.accent_line), Ordering::SeqCst);
        self.custom_accent_title
            .store(u32::from(s.accent_title), Ordering::SeqCst);
        self.custom_accent_hover
            .store(u32::from(s.accent_hover), Ordering::SeqCst);
        self.custom_corner_tl.store(s.corner_tl, Ordering::SeqCst);
        self.custom_corner_tr.store(s.corner_tr, Ordering::SeqCst);
        self.custom_corner_bl.store(s.corner_bl, Ordering::SeqCst);
        self.custom_corner_br.store(s.corner_br, Ordering::SeqCst);
    }

    fn custom(&self) -> CustomStyle {
        CustomStyle {
            caption: self.custom_caption.load(Ordering::Relaxed),
            caption_inactive: self.custom_caption_inactive.load(Ordering::Relaxed),
            text: self.custom_text.load(Ordering::Relaxed),
            text_inactive: self.custom_text_inactive.load(Ordering::Relaxed),
            border: self.custom_border.load(Ordering::Relaxed),
            button: self.custom_button.load(Ordering::Relaxed),
            glyph: self.custom_glyph.load(Ordering::Relaxed),
            close: self.custom_close.load(Ordering::Relaxed),
            close_glyph: self.custom_close_glyph.load(Ordering::Relaxed),
            caption_h: self.custom_height.load(Ordering::Relaxed),
            border_w: self.custom_thickness.load(Ordering::Relaxed),
            font: self.custom_font.load(Ordering::Relaxed),
            bold: self.custom_bold.load(Ordering::Relaxed) != 0,
            glyphs: self.custom_glyphs.load(Ordering::Relaxed),
            glyph_mode: self.custom_glyph_mode.load(Ordering::Relaxed),
            title_align: self.custom_title_align.load(Ordering::Relaxed),
            button_side: self.custom_button_side.load(Ordering::Relaxed),
            button_order: self.custom_button_order.load(Ordering::Relaxed),
            button_style: self.custom_button_style.load(Ordering::Relaxed),
            button_bg: self.custom_button_bg.load(Ordering::Relaxed) != 0,
            gradient: self.custom_gradient.load(Ordering::Relaxed),
            surface: self.custom_surface.load(Ordering::Relaxed),
            caption_end: self.custom_caption_end.load(Ordering::Relaxed),
            caption_end_inactive: self.custom_caption_end_inactive.load(Ordering::Relaxed),
            light_min: self.custom_light_min.load(Ordering::Relaxed),
            light_max: self.custom_light_max.load(Ordering::Relaxed),
            light_close: self.custom_light_close.load(Ordering::Relaxed),
            tab: self.custom_tab.load(Ordering::Relaxed),
            corner_radius: self.custom_corner_radius.load(Ordering::Relaxed),
            layout_left: self.custom_layout_left.load(Ordering::Relaxed),
            layout_center: self.custom_layout_center.load(Ordering::Relaxed),
            layout_right: self.custom_layout_right.load(Ordering::Relaxed),
            icon_menu: self.custom_icon_menu.load(Ordering::Relaxed) != 0,
            title_shadow: self.custom_title_shadow.load(Ordering::Relaxed) != 0,
            button_width: self.custom_button_width.load(Ordering::Relaxed),
            button_gap: self.custom_button_gap.load(Ordering::Relaxed),
            hover: self.custom_hover.load(Ordering::Relaxed),
            pressed: self.custom_pressed.load(Ordering::Relaxed),
            accent_border: self.custom_accent_border.load(Ordering::Relaxed) != 0,
            accent_line: self.custom_accent_line.load(Ordering::Relaxed) != 0,
            accent_title: self.custom_accent_title.load(Ordering::Relaxed) != 0,
            accent_hover: self.custom_accent_hover.load(Ordering::Relaxed) != 0,
            corner_tl: self.custom_corner_tl.load(Ordering::Relaxed),
            corner_tr: self.custom_corner_tr.load(Ordering::Relaxed),
            corner_bl: self.custom_corner_bl.load(Ordering::Relaxed),
            corner_br: self.custom_corner_br.load(Ordering::Relaxed),
        }
    }
}

/// The custom skin's look as the host last wrote it. Uses the defaults when
/// there is no shared block yet.
pub fn read_custom() -> CustomStyle {
    unsafe { view().map(|s| s.custom()).unwrap_or_default() }
}

/// What a double click on the caption does: 0 maximize, 1 roll up, 2 minimize,
/// 3 nothing.
pub fn read_double_click() -> u32 {
    unsafe {
        view()
            .map(|s| s.double_click.load(Ordering::Relaxed))
            .unwrap_or(0)
    }
}

/// The accent color in use, 0xRRGGBB, or None when the host has not set one.
pub fn read_accent() -> Option<u32> {
    unsafe {
        view()
            .map(|s| s.accent.load(Ordering::Relaxed))
            .filter(|c| *c != 0)
    }
}

/// The build tag from build.rs. The shared block name and the window state
/// property carry it, so an older hook DLL still loaded in a program keeps to
/// its own block and its own state.
pub const HOOK_TAG: &str = env!("DESKTAILOR_HOOK_TAG");

fn name() -> PCWSTR {
    static NAME: OnceLock<Vec<u16>> = OnceLock::new();
    let wide = NAME.get_or_init(|| {
        format!("Local\\OfficiumseraTitleBarShared_{HOOK_TAG}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    });
    PCWSTR(wide.as_ptr())
}

// ---------- host side ----------

pub unsafe fn create() -> Option<&'static Shared> {
    let h = CreateFileMappingW(
        INVALID_HANDLE_VALUE,
        None,
        PAGE_READWRITE,
        0,
        size_of::<Shared>() as u32,
        name(),
    )
    .ok()?; // handle intentionally leaked: keeps the section alive
    let v = MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, size_of::<Shared>());
    if v.Value.is_null() {
        return None;
    }
    let p = v.Value as *const Shared;
    (*p).host_pid.store(GetCurrentProcessId(), Ordering::SeqCst);
    Some(&*p)
}

// ---------- DLL side ----------

static VIEW: AtomicPtr<Shared> = AtomicPtr::new(null_mut());
static HPROC: AtomicIsize = AtomicIsize::new(0);
static HPID: AtomicU32 = AtomicU32::new(0);

unsafe fn view() -> Option<&'static Shared> {
    let mut p = VIEW.load(Ordering::Acquire);
    if p.is_null() {
        let h = OpenFileMappingW(FILE_MAP_READ.0, false, name()).ok()?;
        let v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, size_of::<Shared>());
        if v.Value.is_null() {
            return None;
        }
        p = v.Value as *mut Shared;
        VIEW.store(p, Ordering::Release);
    }
    Some(&*p)
}

/// (skin index, native_layout)
pub fn read() -> (usize, bool) {
    unsafe {
        match view() {
            Some(s) => (
                s.skin.load(Ordering::Relaxed) as usize,
                s.native_layout.load(Ordering::Relaxed) != 0,
            ),
            None => (0, false),
        }
    }
}

/// True while the host process is still running.
pub unsafe fn host_alive() -> bool {
    let Some(v) = view() else { return false };
    let pid = v.host_pid.load(Ordering::SeqCst);
    if pid == 0 {
        return false;
    }
    if HPID.load(Ordering::SeqCst) != pid {
        // New host instance (or first call): (re)open its process handle.
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return false;
        };
        let old = HPROC.swap(h.0 as isize, Ordering::SeqCst);
        if old != 0 {
            let _ = CloseHandle(HANDLE(old as *mut c_void));
        }
        HPID.store(pid, Ordering::SeqCst);
    }
    let h = HANDLE(HPROC.load(Ordering::SeqCst) as *mut c_void);
    WaitForSingleObject(h, 0) == WAIT_TIMEOUT
}
