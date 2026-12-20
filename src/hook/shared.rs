//! Tiny shared-memory block: the host writes settings, hooked processes read
//! them. `host_pid` lets the DLL notice that the host died and detach itself.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, AtomicPtr, AtomicU32, Ordering};

use windows::core::{w, PCWSTR};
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
    /// 0 left, 1 centered.
    pub title_align: u32,
    /// 0 right side, 1 left side.
    pub button_side: u32,
    /// 0..5: place in the button order list.
    pub button_order: u32,
    /// 0 box buttons, 1 round stop lights.
    pub button_style: u32,
    /// False draws glyphs directly on the caption, without a button box.
    pub button_bg: bool,
    /// 0 solid, 1 left to right, 2 top to bottom.
    pub gradient: u32,
    pub caption_end: u32,
    pub caption_end_inactive: u32,
    /// The colors of the three stop lights: minimize, maximize, close.
    pub light_min: u32,
    pub light_max: u32,
    pub light_close: u32,
    /// 0 full width, 1 tab on the left, 2 tab on the right.
    pub tab: u32,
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
            title_align: 0,
            button_side: 0,
            button_order: 0,
            button_style: 0,
            button_bg: true,
            gradient: 0,
            caption_end: 0x3A444F,
            caption_end_inactive: 0x2A3138,
            light_min: 0xFEBC2E,
            light_max: 0x28C840,
            light_close: 0xFF5F57,
            tab: 0,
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
        self.custom_caption_end
            .store(s.caption_end, Ordering::SeqCst);
        self.custom_caption_end_inactive
            .store(s.caption_end_inactive, Ordering::SeqCst);
        self.custom_light_min.store(s.light_min, Ordering::SeqCst);
        self.custom_light_max.store(s.light_max, Ordering::SeqCst);
        self.custom_light_close
            .store(s.light_close, Ordering::SeqCst);
        self.custom_tab.store(s.tab, Ordering::SeqCst);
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
            title_align: self.custom_title_align.load(Ordering::Relaxed),
            button_side: self.custom_button_side.load(Ordering::Relaxed),
            button_order: self.custom_button_order.load(Ordering::Relaxed),
            button_style: self.custom_button_style.load(Ordering::Relaxed),
            button_bg: self.custom_button_bg.load(Ordering::Relaxed) != 0,
            gradient: self.custom_gradient.load(Ordering::Relaxed),
            caption_end: self.custom_caption_end.load(Ordering::Relaxed),
            caption_end_inactive: self.custom_caption_end_inactive.load(Ordering::Relaxed),
            light_min: self.custom_light_min.load(Ordering::Relaxed),
            light_max: self.custom_light_max.load(Ordering::Relaxed),
            light_close: self.custom_light_close.load(Ordering::Relaxed),
            tab: self.custom_tab.load(Ordering::Relaxed),
        }
    }
}

/// The custom skin's look as the host last wrote it. Uses the defaults when
/// there is no shared block yet.
pub fn read_custom() -> CustomStyle {
    unsafe { view().map(|s| s.custom()).unwrap_or_default() }
}

fn name() -> PCWSTR {
    w!("Local\\OfficiumseraTitleBarShared")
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
