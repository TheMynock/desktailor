use std::path::PathBuf;
use std::process::Command;

fn main() {
    // Compiles ui/panel.slint into Rust code at build time. Nothing to install:
    // the Slint compiler is just a crate that Cargo builds for you.
    slint_build::compile("ui/panel.slint").expect("failed to compile ui/panel.slint");
    build_window_sizes();
    build_hook32();
    build_icon();
}

/// Put the program icon into the Windows executable, so Explorer shows it.
fn build_icon() {
    println!("cargo:rerun-if-changed=assets/desktailor.ico");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        winresource::WindowsResource::new()
            .set_icon("assets/desktailor.ico")
            .compile()
            .expect("could not compile the program icon");
    }
}

/// Generate Rust constants from `ui/window_sizes.slint`, so popup.rs and the
/// Slint layout share one set of window sizes.
fn build_window_sizes() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let src = root.join("ui").join("window_sizes.slint");
    println!("cargo:rerun-if-changed={}", src.display());
    let text = std::fs::read_to_string(&src).expect("could not read ui/window_sizes.slint");
    let mut out = String::from("// Generated from ui/window_sizes.slint. Do not edit.\n");
    for line in text.lines() {
        let line = line.trim();
        let rest = line
            .strip_prefix("out property <length> ")
            .or_else(|| line.strip_prefix("out property <int> "));
        let Some(rest) = rest else { continue };
        let Some((name, value)) = rest.split_once(':') else {
            continue;
        };
        let value = value.trim().trim_end_matches(';').trim();
        let value = value.strip_suffix("px").unwrap_or(value);
        let Ok(number) = value.parse::<i32>() else {
            continue;
        };
        out.push_str(&format!(
            "pub const {}: i32 = {number};\n",
            name.trim().to_uppercase().replace('-', "_")
        ));
    }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out_dir.join("window_sizes.rs"), out).expect("could not write window_sizes.rs");
}

/// Builds the 32-bit hook DLL and its helper beside the bar program, so
/// 32-bit programs (such as FreeOffice) can be skinned too. The bar loads
/// them from its own folder, the same as the 64-bit hook DLL. A copy also
/// goes in OUT_DIR so the program can restore the files after an update from
/// a version that only copied the old hook DLL.
fn build_hook32() {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let manifest = root.join("hook32").join("Cargo.toml");
    // Keep the build path short: Windows still has a 260-character path limit
    // in the linker, and nested target folders can get long.
    let target_dir = std::env::temp_dir().join("desktailor-hook32-target");
    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.arg("build")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target")
        .arg("i686-pc-windows-msvc")
        .arg("--target-dir")
        .arg(&target_dir);
    if release {
        cmd.arg("--release");
    }
    let status = cmd
        .status()
        .expect("could not start cargo for the 32-bit hook");
    if !status.success() {
        panic!(
            "could not build hook32 for i686-pc-windows-msvc; install the target with: rustup target add i686-pc-windows-msvc"
        );
    }
    let profile = if release { "release" } else { "debug" };
    let built = target_dir.join("i686-pc-windows-msvc").join(profile);
    // OUT_DIR sits under <target>/<profile>/build/; the profile folder holds
    // desktailor.exe and the 64-bit hook DLL.
    let beside = out
        .ancestors()
        .find(|path| path.file_name().and_then(|name| name.to_str()) == Some("build"))
        .and_then(|build| build.parent())
        .expect("OUT_DIR has no profile folder")
        .to_path_buf();
    for (from, to) in [
        ("desktailor_hook.dll", "desktailor_hook32.dll"),
        ("desktailor_titlebar32.exe", "desktailor_titlebar32.exe"),
    ] {
        let src = built.join(from);
        for dst in [out.join(to), beside.join(to)] {
            std::fs::copy(&src, &dst).unwrap_or_else(|e| {
                panic!("could not copy {} to {}: {e}", src.display(), dst.display())
            });
        }
    }
    for path in [
        manifest,
        root.join("hook32/lib.rs"),
        root.join("hook32/main.rs"),
        root.join("src/hook"),
        root.join("src/hooklib.rs"),
    ] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}
