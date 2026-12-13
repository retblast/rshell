//! Supplemental search providers for the launcher.

// region:    --- Modules

mod calculator;
mod provider;

pub use calculator::calculate;
pub use provider::{FileMatch, Plugin, open_file, search_files};

// endregion: --- Modules
