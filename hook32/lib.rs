//! 32-bit build of the title bar hook DLL. It compiles the same source files
//! as the main hook library (src/hooklib.rs).

#![allow(clippy::missing_safety_doc, clippy::field_reassign_with_default)]

#[path = "../src/hook/gfx.rs"]
pub mod gfx;
#[path = "../src/hook/hook.rs"]
pub mod hook;
#[path = "../src/hook/logfile.rs"]
pub mod logfile;
#[path = "../src/hook/metrics.rs"]
pub mod metrics;
#[path = "../src/hook/proto.rs"]
pub mod proto;
#[path = "../src/hook/shared.rs"]
pub mod shared;
#[path = "../src/hook/skin.rs"]
pub mod skin;
#[path = "../src/hook/skins/mod.rs"]
pub mod skins;
