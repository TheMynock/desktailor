mod ambiance;
mod amiga;
mod aqua;
mod beos;
mod breeze;
mod cde;
mod custom;
mod dock;
mod elementary;
mod gnome;
mod gtk;
mod ink;
mod kde1;
mod longhorn;
mod nextstep;
mod os2;
mod plate;
mod platinum;
mod radiance;
mod slate;
mod system7;
mod vista;
mod whistler;
mod win10;
mod win31;
mod win7;
mod win8;
mod win9x;
mod winxp;

use std::sync::OnceLock;

use crate::skin::Skin;

pub fn list() -> &'static [Box<dyn Skin>] {
    static L: OnceLock<Vec<Box<dyn Skin>>> = OnceLock::new();
    L.get_or_init(|| {
        vec![
            Box::new(win9x::Win9x),
            Box::new(system7::System7),
            Box::new(winxp::WinXp),
            Box::new(win7::Win7),
            Box::new(win10::Win10 { dark: false }),
            Box::new(win10::Win10 { dark: true }),
            Box::new(aqua::Aqua),
            Box::new(elementary::Elementary),
            Box::new(gnome::Gnome),
            Box::new(slate::Slate { light: false }),
            Box::new(beos::Beos),
            Box::new(nextstep::NextStep),
            Box::new(win31::Win31),
            Box::new(cde::Cde),
            Box::new(amiga::Amiga),
            Box::new(kde1::Kde1),
            Box::new(platinum::Platinum),
            Box::new(vista::Vista),
            Box::new(plate::Plate),
            Box::new(dock::Dock),
            Box::new(ink::Ink),
            Box::new(whistler::Whistler),
            Box::new(longhorn::Longhorn),
            Box::new(win8::Win8),
            Box::new(breeze::Breeze),
            Box::new(ambiance::Ambiance),
            Box::new(radiance::Radiance),
            Box::new(os2::Os2),
            Box::new(custom::Custom),
            Box::new(custom::Builtin {
                name: "Gruvbox Dark",
                look: custom::gruvbox_dark,
            }),
            Box::new(custom::Builtin {
                name: "Gruvbox Light",
                look: custom::gruvbox_light,
            }),
            Box::new(custom::Builtin {
                name: "Dracula",
                look: custom::dracula,
            }),
            Box::new(slate::Slate { light: true }),
        ]
    })
}

pub fn count() -> usize {
    list().len()
}
