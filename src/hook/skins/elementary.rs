use windows::Win32::Foundation::RECT;

use crate::gfx::{px, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

use super::gtk::{self, Palette};

const PALETTE: Palette = Palette {
    top: 0xEFEFEF,
    upper: 0xE6E6E6,
    lower: 0xCFCFCF,
    bottom: 0xC5C5C5,
    line: 0x969696,
    border: 0x8C8C8C,
    text: 0x3B3B3B,
    text_inactive: 0x8B8B8B,
    glyph: 0x666666,
    glyph_inactive: 0xA8A8A8,
    glyph_disabled: 0xB4B4B4,
    pressed: 0xBEBEBE,
};

/// Older elementary: a light silver title bar with small grey close, minimize
/// and maximize glyphs on the left, and a centred title.
pub struct Elementary;

impl Skin for Elementary {
    fn name(&self) -> &'static str {
        "elementary"
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(24, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        gtk::buttons(f, true)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        gtk::paint(c, f, true, &PALETTE);
    }
}
