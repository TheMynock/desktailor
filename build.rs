fn main() {
    // Compiles ui/panel.slint into Rust code at build time. Nothing to install:
    // the Slint compiler is just a crate that Cargo builds for you.
    slint_build::compile("ui/panel.slint").expect("failed to compile ui/panel.slint");
}
