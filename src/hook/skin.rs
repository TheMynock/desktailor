use windows::Win32::Foundation::RECT;

use crate::gfx::Canvas;

// WM_NCHITTEST codes for resizing.
pub const HT_LEFT: u32 = 10;
pub const HT_RIGHT: u32 = 11;
pub const HT_TOP: u32 = 12;
pub const HT_TOPLEFT: u32 = 13;
pub const HT_TOPRIGHT: u32 = 14;
pub const HT_BOTTOM: u32 = 15;
pub const HT_BOTTOMLEFT: u32 = 16;
pub const HT_BOTTOMRIGHT: u32 = 17;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Close,
    Min,
    Max,
    Pin,
    Rollup,
    Icon,
    Menu,
    Help,
    Below,
    Caption,
    Edge(u32),
    Client,
}

/// True for the title bar buttons the hook handles itself, rather than letting
/// Windows run the native caption button.
pub fn is_button_hit(hit: Hit) -> bool {
    matches!(
        hit,
        Hit::Close
            | Hit::Min
            | Hit::Max
            | Hit::Pin
            | Hit::Rollup
            | Hit::Icon
            | Hit::Menu
            | Hit::Help
            | Hit::Below
    )
}

/// Everything a skin needs to draw one frame. Coordinates are window-local
/// pixels (0,0 = top-left of the window). `client` is the hole in the middle.
/// If the window has a menu bar it sits between `bar_bottom` and `client.top`;
/// the host code clips it out, so skins may paint over it freely.
#[derive(Clone)]
pub struct FrameInfo {
    pub w: i32,
    pub h: i32,
    pub border: i32,
    pub client: RECT,
    pub bar_bottom: i32,
    pub scale: f32,
    pub active: bool,
    pub maximized: bool,
    pub can_min: bool,
    pub can_max: bool,
    /// True while the window is always on top.
    pub pinned: bool,
    /// True while the window is rolled up to its title bar.
    pub rolled: bool,
    pub title: String,
    pub hover: Option<Hit>,
    /// Only Some while the mouse is still over the pressed button.
    pub pressed: Option<Hit>,
    /// The window's small icon, as a raw HICON, or 0 when it has none.
    pub icon: isize,
    /// True while the Always below button keeps the window at the bottom.
    pub below: bool,
}

/// Draw the window icon at `x`, centered on `cy`, in a square of `size`.
/// Returns the x where the title can start after the icon, or None when the
/// window has no icon to draw.
pub fn title_icon(c: &Canvas, f: &FrameInfo, x: i32, cy: i32, size: i32) -> Option<i32> {
    let r = RECT {
        left: x,
        top: cy - size / 2,
        right: x + size,
        bottom: cy - size / 2 + size,
    };
    if c.draw_icon(f.icon, r) {
        Some(r.right)
    } else {
        None
    }
}

impl FrameInfo {
    /// The caption strip: below the top border, above the menu/client.
    pub fn bar(&self) -> RECT {
        RECT {
            left: self.border,
            top: self.border,
            right: self.w - self.border,
            bottom: self.bar_bottom,
        }
    }
}

pub trait Skin: Send + Sync {
    fn name(&self) -> &'static str;
    /// Frame thickness on the left, right, top and bottom.
    fn border(&self, scale: f32) -> i32;
    /// Caption bar height (excluding the border).
    fn caption(&self, scale: f32) -> i32;
    fn buttons(&self, f: &FrameInfo) -> Vec<(Hit, RECT)>;
    /// Draw only into the ring around `f.client`.
    fn paint(&self, c: &Canvas, f: &FrameInfo);
    /// The shape of the whole window, as rectangles in window coordinates, or
    /// None for the full rectangle. A window is clipped to this shape: pixels
    /// outside it show the desktop and the mouse passes through them.
    fn shape(&self, _f: &FrameInfo) -> Option<Vec<RECT>> {
        None
    }
    /// The window's rounded corner radii in pixels: top left, top right,
    /// bottom left and bottom right. 0 is square.
    fn corner_radii(&self, _f: &FrameInfo) -> [i32; 4] {
        [0; 4]
    }
    /// A hit test override for a frame that is not a plain border. None keeps
    /// the usual button, border and caption rules.
    fn hit(&self, _f: &FrameInfo, _x: i32, _y: i32) -> Option<Hit> {
        None
    }
    /// True when the title bar layout holds this part. Only the skins that
    /// lay out their own parts (the custom look) can say yes.
    fn has_part(&self, _part: u32) -> bool {
        false
    }
    /// True when a click on the app icon opens the window menu.
    fn icon_menu(&self) -> bool {
        true
    }
}

fn contains(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub fn hit_test(skin: &dyn Skin, f: &FrameInfo, x: i32, y: i32) -> Hit {
    if contains(&f.client, x, y) {
        return Hit::Client;
    }
    for (hit, r) in skin.buttons(f) {
        if contains(&r, x, y) {
            return hit;
        }
    }
    if let Some(hit) = skin.hit(f, x, y) {
        return hit;
    }
    if !f.maximized {
        let g = f.border.max((5.0 * f.scale) as i32);
        let c = g * 3;
        let (l, r) = (x < g, x >= f.w - g);
        let (t, b) = (y < g, y >= f.h - g);
        let (lc, rc) = (x < c, x >= f.w - c);
        let (tc, bc) = (y < c, y >= f.h - c);
        let code = if (t && lc) || (l && tc) {
            HT_TOPLEFT
        } else if (t && rc) || (r && tc) {
            HT_TOPRIGHT
        } else if (b && lc) || (l && bc) {
            HT_BOTTOMLEFT
        } else if (b && rc) || (r && bc) {
            HT_BOTTOMRIGHT
        } else if t {
            HT_TOP
        } else if b {
            HT_BOTTOM
        } else if l {
            HT_LEFT
        } else if r {
            HT_RIGHT
        } else {
            0
        };
        if code != 0 {
            return Hit::Edge(code);
        }
    }
    if y < f.bar().bottom {
        return Hit::Caption;
    }
    Hit::Client
}
