# Desktailor

Desktailor is a configurable desktop bar for Windows 10 and 11. It replaces or
sits beside the Windows taskbar, and it can also give other windows the title
bars and borders of other systems, such as Windows 95, BeOS, Amiga, macOS and
GNOME.

It is written in Rust and draws its interface with Slint. The configuration is
a plain TOML file in `%APPDATA%\desktailor`, and the settings window changes
that file for you.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="promo/github-readme-hero-1280x640.png">
  <source media="(prefers-color-scheme: light)" srcset="promo/github-readme-hero-light-1280x640.png">
  <img alt="Desktailor: a configurable desktop bar for Windows 10 and 11. The Windows 11 layout, with the layout editor open." src="promo/github-readme-hero-1280x640.png">
</picture>

## Features

- Full-length bars, docks and island pills on any screen edge. Up to four
  bars per monitor, with multi-monitor support.
- Modules for the clock, tasks, launcher, search, tray icons, volume, weather,
  virtual pet, system monitor, virtual desktops, notes, clipboard manager,
  stopwatch and calendar.
- Tooltips on the modules, and a right-click menu on each module with its own
  settings page and quick actions.
- A built-in music player with its own playlist window. It plays MP3, FLAC,
  WAV, OGG, Opus and M4A files, and reads `.m3u`, `.m3u8` and `.pls` playlists.
- Title bar skins that repaint the frames of other programs, for 64-bit and
  32-bit programs.
- More than 30 built-in layouts for classic desktop looks, or make your own,
  plus custom colors, fonts, transparency and a layout editor.
- Wallpapers that change with the layout, and a title bar designer for your
  own title bar skin.
- Update checks from GitHub releases.

## Screenshots

**Layouts.** Bars can be full-length bars, docks or island pills. Put them on
any side, up to four per monitor.

![Desktailor bar layouts](promo/showcase-bars-1600x900.png)

**Title bar skins.** The same Notepad window with different skins.

![Desktailor title bar skins](promo/showcase-titlebars-1600x900.png)

**Settings, layout editor and title bar designer.**

![Desktailor settings, layout editor and title bar designer](promo/showcase-windows-1600x900.png)

**Modules.** Choose the modules you want and arrange them on the bar.

![Desktailor modules](promo/showcase-modules-1600x900.png)

## Download

To use Desktailor, download the latest release zip from the
[Releases page](https://github.com/TheMynock/desktailor/releases). It holds
four files:

- `desktailor.exe`
- `desktailor_hook_<id>.dll` (the 64-bit hook DLL; the `<id>` tag is part of the file name)
- `desktailor_hook32_<id>.dll` (the 32-bit hook DLL)
- `support\desktailor_titlebar32.exe`

Unpack the zip into a folder and run `desktailor.exe`. Keep the files together.
You do not need Rust, Visual Studio or any other build tool. Desktailor runs on
Windows 10 or 11 on a 64-bit PC.

## Requirements to build from source

The list below is only for building Desktailor from source code. Skip it if
you use the release zip.

- Windows 10 or 11 on a 64-bit PC.
- The [Rust toolchain](https://rustup.rs/) for Windows, with the MSVC toolchain.
- Visual Studio Build Tools with the "Desktop development with C++" workload
  (the linker and Windows libraries).
- The 32-bit Rust target, so the build can make the 32-bit title bar hook:

  ```sh
  rustup target add i686-pc-windows-msvc
  ```

## Build

From the project folder:

```sh
cargo build --release --lib --bin desktailor
```

The build compiles the interface, the program, the 64-bit hook DLL and the
32-bit hook files. The bar loads them from its own folder, so you need these
four files:

- `target/release/desktailor.exe`
- `target/release/desktailor_hook_<id>.dll`
- `target/release/desktailor_hook32_<id>.dll`
- `target/release/desktailor_titlebar32.exe`

The two hook DLL names carry a build tag. `target/release/hook-names.txt`
lists them.

Put them in the same folder and run `desktailor.exe`. The other files in
`target/release` (`.pdb`, `.d`, `.rlib`, and old test builds) are not needed.

For a faster build while developing, run `cargo build --bin desktailor`. The
program starts without a console window in a release build.

## Release zip

Push a version tag such as `v0.4.0` to run the release workflow. It builds the
program and makes a GitHub release with a zip that holds `desktailor.exe` and
the hook files. The update check reads the latest release, and the self-update
unpacks the zip and replaces the program and the hook files.

## Configuration and data

- Config: `%APPDATA%\desktailor\config.toml`
- Saved playlist: `%APPDATA%\desktailor\playlist.m3u` and `playlist.cache`
- Log: `%APPDATA%\desktailor\desktailor.log`
