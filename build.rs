use std::path::PathBuf;
use std::process::Command;

fn main() {
    // Compiles ui/panel.slint into Rust code at build time. Nothing to install:
    // the Slint compiler is just a crate that Cargo builds for you.
    slint_build::compile("ui/panel.slint").expect("failed to compile ui/panel.slint");
    build_window_sizes();
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let tag = hook_tag(&root);
    println!("cargo:rustc-env=DESKTAILOR_HOOK_TAG={tag}");
    build_hooks(&root, &tag);
    build_icon();
}

/// A short tag for this hook build, from the hook sources and their lock
/// files. The hook DLL file names carry it, so a new build never injects its
/// DLL under the name of an older one that another program still has loaded.
fn hook_tag(root: &std::path::Path) -> String {
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in [
        "src/hooklib.rs",
        "src/hook",
        "hook64/lib.rs",
        "hook64/Cargo.toml",
        "hook64/Cargo.lock",
        "hook32/main.rs",
        "hook32/lib.rs",
        "hook32/Cargo.toml",
        "hook32/Cargo.lock",
        "Cargo.lock",
    ] {
        collect_files(&root.join(entry), &mut files);
    }
    files.sort();
    let mut h: u64 = 0xcbf29ce484222325;
    for file in files {
        let rel = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        for b in rel.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        if let Ok(bytes) = std::fs::read(&file) {
            for b in bytes {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
    }
    format!("{:08x}", (h ^ (h >> 32)) as u32)
}

fn collect_files(path: &std::path::Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        out.push(path.to_path_buf());
    } else if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            collect_files(&entry.path(), out);
        }
    }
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
fn build_hooks(root: &std::path::Path, tag: &str) {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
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
        root,
        &out,
        &beside,
        "hook64",
        &target,
        "desktailor-hook64-target",
        tag,
        &[("desktailor_hook.dll", "hook.dll", "desktailor_hook_{tag}.dll")],
    );
    build_hook_package(
        root,
        &out,
        &beside,
        "hook32",
        "i686-pc-windows-msvc",
        "desktailor-hook32-target",
        tag,
        &[
            ("desktailor_hook.dll", "hook32.dll", "desktailor_hook32_{tag}.dll"),
            (
                "desktailor_titlebar32.exe",
                "helper32.exe",
                "desktailor_titlebar32.exe",
            ),
        ],
    );
    let hook_name = format!("desktailor_hook_{tag}.dll");
    let hook32_name = format!("desktailor_hook32_{tag}.dll");
    let names = format!(
        "// Generated by build.rs. Do not edit.\npub const HOOK_DLL_NAME: &str = \"{hook_name}\";\npub const HOOK32_DLL_NAME: &str = \"{hook32_name}\";\n"
    );
    std::fs::write(out.join("hook_build.rs"), names).expect("could not write hook_build.rs");
    std::fs::write(
        beside.join("hook-names.txt"),
        format!("{hook_name}\n{hook32_name}\n"),
    )
    .expect("could not write hook-names.txt");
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
#[allow(clippy::too_many_arguments)]
fn build_hook_package(
    root: &std::path::Path,
    out: &std::path::Path,
    beside: &std::path::Path,
    package: &str,
    target: &str,
    target_dir_name: &str,
    tag: &str,
    files: &[(&str, &str, &str)],
) {
    let manifest = root.join(package).join("Cargo.toml");
    // Keep the build path short: Windows still has a 260-character path limit
    // in the linker, and nested target folders can get long.
    let target_dir = std::env::temp_dir().join(target_dir_name);
    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.env("DESKTAILOR_HOOK_TAG", tag);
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
    for (from, embed, beside_name) in files {
        let src = built.join(from);
        copy_hook_file(&src, &out.join(embed));
        copy_hook_file(&src, &beside.join(beside_name.replace("{tag}", tag)));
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
