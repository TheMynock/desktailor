mod amiga;
mod aqua;
mod beos;
mod cde;
mod custom;
mod elementary;
mod gnome;
mod gtk;
mod kde1;
mod nextstep;
mod platinum;
mod slate;
mod system7;
mod vista;
mod win10;
mod win31;
mod win7;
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
            Box::new(slate::Slate),
            Box::new(beos::Beos),
            Box::new(nextstep::NextStep),
            Box::new(win31::Win31),
            Box::new(cde::Cde),
            Box::new(amiga::Amiga),
            Box::new(kde1::Kde1),
            Box::new(platinum::Platinum),
            Box::new(vista::Vista),
            Box::new(custom::Custom),
        ]
    })
}

pub fn count() -> usize {
    list().len()
}
