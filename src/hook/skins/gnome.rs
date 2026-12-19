use windows::Win32::Foundation::RECT;

use crate::gfx::{px, Canvas};
use crate::skin::{FrameInfo, Hit, Skin};

use super::gtk::{self, Palette};

const PALETTE: Palette = Palette {
    top: 0xEAEAEA,
    upper: 0xDEDEDE,
    lower: 0xC4C4C4,
    bottom: 0xB8B8B8,
    line: 0x858585,
    border: 0x7C7C7C,
    text: 0x2E2E2E,
    text_inactive: 0x808080,
    glyph: 0x4D4D4D,
    glyph_inactive: 0xA0A0A0,
    glyph_disabled: 0xB0B0B0,
    pressed: 0xB2B2B2,
};

/// Older GNOME: the same light silver style, with minimize, maximize and close
/// on the right in Windows order.
pub struct Gnome;

impl Skin for Gnome {
    fn name(&self) -> &'static str {
        "GNOME"
    }

    fn border(&self, scale: f32) -> i32 {
        px(1, scale)
    }

    fn caption(&self, scale: f32) -> i32 {
        px(24, scale)
    }

    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)> {
        gtk::buttons(f, false)
    }

    fn paint(&self, c: &Canvas, f: &FrameInfo) {
        gtk::paint(c, f, false, &PALETTE);
    }
}
