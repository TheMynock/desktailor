//! A layout pack: one file that holds the saved layouts, the layout in use as
//! it is now, the saved launcher panel layouts, the saved title bars, the
//! custom wallpaper presets and the saved mouse pointer sets. A pack is a
//! small JSON file; binary files are kept in it as base64 text. Nothing else
//! is exported: the pins, the clipboard list and the caches stay out.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The pack format this program writes and reads.
const PACK_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Pack {
    desktailor_pack: u32,
    files: Vec<PackFile>,
}

#[derive(Serialize, Deserialize)]
struct PackFile {
    /// The file's place in the config folder, with forward slashes.
    path: String,
    /// The file's bytes as base64 text.
    data: String,
}

/// What an import did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    /// Files that were written.
    pub files: usize,
    /// Entries left out because their path or data was not allowed.
    pub skipped: usize,
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Put bytes into base64 text.
fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bytes = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((bytes[0] as u32) << 16) | ((bytes[1] as u32) << 8) | bytes[2] as u32;
        out.push(B64[((n >> 18) & 63) as usize] as char);
        out.push(B64[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Read base64 text back into bytes. None when the text is not base64.
fn b64_decode(text: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some((byte - b'A') as u32),
            b'a'..=b'z' => Some((byte - b'a') as u32 + 26),
            b'0'..=b'9' => Some((byte - b'0') as u32 + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().filter(|&&c| c == b'=').count();
        if pad > 2 || chunk[..4 - pad].contains(&b'=') {
            return None;
        }
        let mut n = 0u32;
        for &c in chunk {
            let v = if c == b'=' { 0 } else { value(c)? };
            n = (n << 6) | v;
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// True when a pack may hold this path: a file a user saved, inside one of
/// the folders a pack covers. Nothing outside those folders is read or
/// written, so a bad pack cannot touch another file.
fn allowed_path(rel: &str) -> bool {
    if rel.is_empty()
        || rel.contains('\\')
        || rel.contains(':')
        || rel.starts_with('/')
        || rel
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return false;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    match parts.as_slice() {
        [folder, name] if matches!(*folder, "layouts" | "panels" | "titlebars") => {
            real_stem(name, ".toml")
        }
        ["wallpaper", "presets", name] => real_stem(name, ".png"),
        ["cursors", set, name] => {
            *set != "previews"
                && *set != "default"
                && !set.starts_with('.')
                && real_stem(name, ".cur")
        }
        _ => false,
    }
}

/// True when the file name has the extension and a name before it.
fn real_stem(name: &str, extension: &str) -> bool {
    name.len() > extension.len()
        && !name.starts_with('.')
        && name.to_ascii_lowercase().ends_with(extension)
}

/// The files in one folder, of the given extensions, as pack entries.
fn collect_flat(from: &Path, rel_dir: &str, extensions: &[&str], out: &mut Vec<PackFile>) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| extensions.iter().any(|ok| ext.eq_ignore_ascii_case(ok)))
        })
        .collect();
    files.sort();
    for path in files {
        let Some(name) = path.file_name() else {
            continue;
        };
        let rel = format!("{rel_dir}/{}", name.to_string_lossy());
        if !allowed_path(&rel) {
            continue;
        }
        if let Ok(data) = std::fs::read(&path) {
            out.push(PackFile {
                path: rel,
                data: b64_encode(&data),
            });
        }
    }
}

/// Every file a pack holds from this config folder.
fn collect(dir: &Path) -> Vec<PackFile> {
    let mut out = Vec::new();
    for folder in ["layouts", "panels", "titlebars"] {
        collect_flat(&dir.join(folder), folder, &["toml"], &mut out);
    }
    collect_flat(
        &dir.join("wallpaper").join("presets"),
        "wallpaper/presets",
        &["png"],
        &mut out,
    );
    // Pointer sets: one folder for each set, holding its .cur files. The
    // previews and the generated default set are caches, not sets a user made.
    let cursors = dir.join("cursors");
    if let Ok(entries) = std::fs::read_dir(&cursors) {
        let mut sets: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "previews" && name != "default" && !name.starts_with('.'))
            .collect();
        sets.sort();
        for set in sets {
            collect_flat(
                &cursors.join(&set),
                &format!("cursors/{set}"),
                &["cur"],
                &mut out,
            );
        }
    }
    out
}

/// Write the saved items of `config_dir` into one pack file. `active` is the
/// layout in use now (its name and its config text), which is put in the pack
/// as a saved layout of that name, also when it has changes that were never
/// saved. Gives the number of files in the pack.
pub fn export_file(
    config_dir: &Path,
    target: &Path,
    active: Option<(&str, &[u8])>,
) -> Result<usize, String> {
    let mut files = collect(config_dir);
    if let Some((name, data)) = active {
        let rel = format!("layouts/{name}.toml");
        if allowed_path(&rel) {
            files.retain(|file| file.path != rel);
            files.push(PackFile {
                path: rel,
                data: b64_encode(data),
            });
            files.sort_by(|a, b| a.path.cmp(&b.path));
        }
    }
    if files.is_empty() {
        return Err(
            "there are no saved layouts, panel layouts, title bars, wallpapers or pointer sets to export"
                .to_string(),
        );
    }
    let count = files.len();
    let pack = Pack {
        desktailor_pack: PACK_VERSION,
        files,
    };
    let text = serde_json::to_string_pretty(&pack).map_err(|e| e.to_string())?;
    std::fs::write(target, text).map_err(|e| e.to_string())?;
    Ok(count)
}

/// Read a pack file and write its items into `config_dir`. A file with a
/// saved name is replaced. Bad entries are left out and counted. A layout
/// that does not read is left out too, so a pack cannot break the layout list.
pub fn import_file(config_dir: &Path, source: &Path) -> Result<Summary, String> {
    let text = std::fs::read_to_string(source).map_err(|e| e.to_string())?;
    let pack: Pack = serde_json::from_str(&text)
        .map_err(|_| "the file is not a Desktailor layout pack".to_string())?;
    if pack.desktailor_pack != PACK_VERSION {
        return Err(format!(
            "the pack has version {}, but this program reads version {PACK_VERSION}",
            pack.desktailor_pack
        ));
    }
    let mut summary = Summary {
        files: 0,
        skipped: 0,
    };
    for file in pack.files {
        if !allowed_path(&file.path) {
            summary.skipped += 1;
            continue;
        }
        let Some(bytes) = b64_decode(&file.data) else {
            summary.skipped += 1;
            continue;
        };
        if file.path.starts_with("layouts/") && file.path.ends_with(".toml") {
            let Ok(text) = std::str::from_utf8(&bytes) else {
                summary.skipped += 1;
                continue;
            };
            if crate::config::Config::parse(text).is_err() {
                summary.skipped += 1;
                continue;
            }
        }
        let target = config_dir.join(&file.path);
        let Some(parent) = target.parent() else {
            summary.skipped += 1;
            continue;
        };
        if std::fs::create_dir_all(parent).is_err() || std::fs::write(&target, &bytes).is_err() {
            summary.skipped += 1;
            continue;
        }
        summary.files += 1;
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "officiumsera_test_pack_{name}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, data: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, data).unwrap();
    }

    #[test]
    fn base64_round_trips_and_rejects_junk() {
        for data in [
            &b""[..],
            b"a",
            b"ab",
            b"abc",
            b"hello world",
            &[0, 255, 128, 1, 2],
        ] {
            assert_eq!(b64_decode(&b64_encode(data)).as_deref(), Some(data));
        }
        assert_eq!(b64_encode(b"abc"), "YWJj");
        assert_eq!(b64_decode("YWJj"), Some(b"abc".to_vec()));
        assert_eq!(b64_decode("YWJ"), None);
        assert_eq!(b64_decode("YW*j"), None);
        assert_eq!(b64_decode("Y=Jj"), None);
    }

    #[test]
    fn a_pack_holds_only_the_saved_items() {
        for ok in [
            "layouts/My look.toml",
            "panels/minimal.toml",
            "titlebars/Dark.toml",
            "wallpaper/presets/aurora.png",
            "wallpaper/presets/aurora-thumb.png",
            "cursors/blue/arrow.cur",
        ] {
            assert!(allowed_path(ok), "{ok}");
        }
        for bad in [
            "",
            "config.toml",
            "layouts/current",
            "layouts/../config.toml",
            "../evil.toml",
            "layouts/sub/x.toml",
            "layouts/x.json",
            "cursors/previews/x.png",
            "cursors/default/arrow.cur",
            "cursors/../x.cur",
            "wallpaper/presets/../../x.png",
            "C:/Windows/x.toml",
            "layouts\\x.toml",
            "layouts/.hidden.toml",
        ] {
            assert!(!allowed_path(bad), "{bad}");
        }
    }

    #[test]
    fn export_then_import_copies_the_saved_items() {
        let from = temp_dir("from");
        let to = temp_dir("to");
        write(
            &from.join("layouts").join("Look.toml"),
            crate::config::DEFAULT_CONFIG.as_bytes(),
        );
        write(&from.join("layouts").join("current"), b"Look");
        write(&from.join("panels").join("panel.toml"), b"panel = 1\n");
        write(&from.join("titlebars").join("bar.toml"), b"skin = 1\n");
        write(
            &from.join("wallpaper").join("presets").join("sky.png"),
            b"PICTURE",
        );
        write(&from.join("cursors").join("blue").join("arrow.cur"), b"CUR");
        write(&from.join("cursors").join("blue").join("preview.png"), b"P");
        write(&from.join("cursors").join("previews").join("x.png"), b"P");
        write(&from.join("config.toml"), b"secret");
        let pack = from.join("pack.json");
        let count = export_file(&from, &pack, None).unwrap();
        assert_eq!(count, 5);
        let summary = import_file(&to, &pack).unwrap();
        assert_eq!(
            summary,
            Summary {
                files: 5,
                skipped: 0
            }
        );
        assert_eq!(
            std::fs::read(to.join("layouts/Look.toml")).unwrap(),
            crate::config::DEFAULT_CONFIG.as_bytes()
        );
        assert_eq!(
            std::fs::read(to.join("panels/panel.toml")).unwrap(),
            b"panel = 1\n"
        );
        assert_eq!(
            std::fs::read(to.join("titlebars/bar.toml")).unwrap(),
            b"skin = 1\n"
        );
        assert_eq!(
            std::fs::read(to.join("wallpaper/presets/sky.png")).unwrap(),
            b"PICTURE"
        );
        assert_eq!(
            std::fs::read(to.join("cursors/blue/arrow.cur")).unwrap(),
            b"CUR"
        );
        assert!(!to.join("config.toml").exists());
        assert!(!to.join("cursors/previews").exists());
        let _ = std::fs::remove_dir_all(&from);
        let _ = std::fs::remove_dir_all(&to);
    }

    #[test]
    fn a_bad_pack_is_refused_and_bad_entries_are_skipped() {
        let dir = temp_dir("bad");
        let pack = dir.join("pack.json");
        std::fs::write(&pack, "not json").unwrap();
        assert!(import_file(&dir, &pack).is_err());
        let wrong = Pack {
            desktailor_pack: 99,
            files: Vec::new(),
        };
        std::fs::write(&pack, serde_json::to_string(&wrong).unwrap()).unwrap();
        assert!(import_file(&dir, &pack).is_err());
        let mixed = Pack {
            desktailor_pack: PACK_VERSION,
            files: vec![
                PackFile {
                    path: "../outside.toml".into(),
                    data: b64_encode(b"x"),
                },
                PackFile {
                    path: "layouts/Broken.toml".into(),
                    data: b64_encode(b"this is not = [toml"),
                },
                PackFile {
                    path: "layouts/Good.toml".into(),
                    data: "not base64!".into(),
                },
                PackFile {
                    path: "panels/ok.toml".into(),
                    data: b64_encode(b"ok"),
                },
            ],
        };
        std::fs::write(&pack, serde_json::to_string(&mixed).unwrap()).unwrap();
        let summary = import_file(&dir, &pack).unwrap();
        assert_eq!(
            summary,
            Summary {
                files: 1,
                skipped: 3
            }
        );
        assert_eq!(std::fs::read(dir.join("panels/ok.toml")).unwrap(), b"ok");
        assert!(!dir.join("layouts/Good.toml").exists());
        assert!(!dir.parent().unwrap().join("outside.toml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_folder_has_nothing_to_export() {
        let dir = temp_dir("empty");
        let pack = dir.join("pack.json");
        assert!(export_file(&dir, &pack, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_puts_the_layout_in_use_in_the_pack() {
        let from = temp_dir("active_from");
        let to = temp_dir("active_to");
        write(&from.join("layouts").join("Mine.toml"), b"old = 1\n");
        let pack = from.join("pack.json");
        // The layout in use replaces a saved layout with the same name.
        let count = export_file(
            &from,
            &pack,
            Some(("Mine", crate::config::DEFAULT_CONFIG.as_bytes())),
        )
        .unwrap();
        assert_eq!(count, 1);
        let summary = import_file(&to, &pack).unwrap();
        assert_eq!(
            summary,
            Summary {
                files: 1,
                skipped: 0
            }
        );
        assert_eq!(
            std::fs::read(to.join("layouts/Mine.toml")).unwrap(),
            crate::config::DEFAULT_CONFIG.as_bytes()
        );
        // A layout in use with a new name is added next to the saved ones.
        let count = export_file(
            &from,
            &pack,
            Some(("Current", crate::config::DEFAULT_CONFIG.as_bytes())),
        )
        .unwrap();
        assert_eq!(count, 2);
        let to2 = temp_dir("active_to2");
        let summary = import_file(&to2, &pack).unwrap();
        assert_eq!(
            summary,
            Summary {
                files: 2,
                skipped: 0
            }
        );
        assert!(to2.join("layouts/Current.toml").exists());
        assert!(to2.join("layouts/Mine.toml").exists());
        let _ = std::fs::remove_dir_all(&from);
        let _ = std::fs::remove_dir_all(&to);
        let _ = std::fs::remove_dir_all(&to2);
    }
}
