use std::path::PathBuf;
use std::process::Command;

fn main() {
    // Compiles ui/panel.slint into Rust code at build time. Nothing to install:
    // the Slint compiler is just a crate that Cargo builds for you.
    slint_build::compile("ui/panel.slint").expect("failed to compile ui/panel.slint");
    build_window_sizes();
    build_hooks();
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

/// Builds the 64-bit hook DLL beside the bar program, and the 32-bit hook DLL
/// and its helper for 32-bit programs (such as FreeOffice). The bar loads them
/// from its own folder. A copy of each file also goes in OUT_DIR, so the
/// program can restore any missing hook file from itself.
fn build_hooks() {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    // OUT_DIR sits under <target>/<profile>/build/; the profile folder holds
    // desktailor.exe and the hook files.
    let beside = out
        .ancestors()
        .find(|path| path.file_name().and_then(|name| name.to_str()) == Some("build"))
        .and_then(|build| build.parent())
        .expect("OUT_DIR has no profile folder")
        .to_path_buf();
    let target = std::env::var("TARGET").expect("TARGET");
    build_hook_package(
        &root,
        &out,
        &beside,
        "hook64",
        &target,
        "desktailor-hook64-target",
        &[("desktailor_hook.dll", "desktailor_hook.dll")],
    );
    build_hook_package(
        &root,
        &out,
        &beside,
        "hook32",
        "i686-pc-windows-msvc",
        "desktailor-hook32-target",
        &[
            ("desktailor_hook.dll", "desktailor_hook32.dll"),
            ("desktailor_titlebar32.exe", "desktailor_titlebar32.exe"),
        ],
    );
}

/// Copy a hook file into place, unless it already holds the same bytes. A
/// running Desktailor or an app with the hook DLL loaded locks the copy beside
/// the bar program, so an unchanged file is left alone. A changed file is
/// copied after a few retries, or by renaming the old file first.
fn copy_hook_file(src: &std::path::Path, dst: &std::path::Path) {
    if let (Ok(new), Ok(old)) = (std::fs::read(src), std::fs::read(dst)) {
        if new == old {
            return;
        }
    }
    for _ in 0..5 {
        if std::fs::copy(src, dst).is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    // Windows does not overwrite a loaded DLL, but it lets it be renamed.
    let old = dst.with_extension("old");
    let _ = std::fs::remove_file(&old);
    if std::fs::rename(dst, &old).is_ok() && std::fs::copy(src, dst).is_ok() {
        let _ = std::fs::remove_file(&old);
        return;
    }
    panic!(
        "could not copy {} to {}: the file is in use. Close Desktailor and every app it adds a title bar to, then build again.",
        src.display(),
        dst.display()
    );
}

/// Compiles one hook package and copies its files into OUT_DIR (for
/// include_bytes!) and beside the bar program (for loading in place).
fn build_hook_package(
    root: &std::path::Path,
    out: &std::path::Path,
    beside: &std::path::Path,
    package: &str,
    target: &str,
    target_dir_name: &str,
    files: &[(&str, &str)],
) {
    let manifest = root.join(package).join("Cargo.toml");
    // Keep the build path short: Windows still has a 260-character path limit
    // in the linker, and nested target folders can get long.
    let target_dir = std::env::temp_dir().join(target_dir_name);
    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.arg("build")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target")
        .arg(target)
        .arg("--target-dir")
        .arg(&target_dir);
    if release {
        cmd.arg("--release");
    }
    let status = cmd
        .status()
        .unwrap_or_else(|e| panic!("could not start cargo for {package}: {e}"));
    if !status.success() {
        if package == "hook32" {
            panic!(
                "could not build hook32 for i686-pc-windows-msvc; install the target with: rustup target add i686-pc-windows-msvc"
            );
        }
        panic!("could not build {package} for {target}");
    }
    let profile = if release { "release" } else { "debug" };
    let built = target_dir.join(target).join(profile);
    for (from, to) in files {
        let src = built.join(from);
        for dst in [out.join(to), beside.join(to)] {
            copy_hook_file(&src, &dst);
        }
    }
    let mut watched = vec![
        manifest,
        root.join(package).join("Cargo.toml"),
        root.join(package).join("Cargo.lock"),
        root.join(package).join("lib.rs"),
        root.join("src/hook"),
        root.join("src/hooklib.rs"),
    ];
    if package == "hook32" {
        watched.push(root.join("hook32/main.rs"));
    }
    for path in watched {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}
