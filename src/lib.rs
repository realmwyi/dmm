//! Platform-independent core: everything that reads or writes mods and game files.
pub mod archive;
pub mod core;
pub mod crash;
pub mod crosshair;
pub mod gamebanana;
pub mod gameinfo;
pub mod heroes;
pub mod import;
pub mod lookup;
pub mod model;
pub mod perf;
pub mod share;
pub mod steam;
pub mod util;
pub mod vpk;

/// An error message written for the person using the app.
pub type Result<T> = std::result::Result<T, String>;
