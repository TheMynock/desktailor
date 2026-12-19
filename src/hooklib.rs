//! The window title bar hook DLL and the code the host shares with it.
//!
//! The DLL (`officiumsera_hook.dll`) is loaded into other programs by the bar
//! (see src/titlebar.rs). The host reads the same settings and messages from
//! the `rlib` half of this crate, so both sides always agree on them.

// The hook code calls Windows APIs that are all unsafe by nature, and the old
// window procedure helpers set fields right after Default::default().
#![allow(clippy::missing_safety_doc, clippy::field_reassign_with_default)]

#[path = "hook/gfx.rs"]
pub mod gfx;
#[path = "hook/hook.rs"]
pub mod hook;
#[path = "hook/logfile.rs"]
pub mod logfile;
#[path = "hook/metrics.rs"]
pub mod metrics;
#[path = "hook/proto.rs"]
pub mod proto;
#[path = "hook/shared.rs"]
pub mod shared;
#[path = "hook/skin.rs"]
pub mod skin;
#[path = "hook/skins/mod.rs"]
pub mod skins;
