//! RComp uses one versioned stream for snapshots and command replies.

// region:    --- Modules
mod snapshot;
mod transport;

pub(super) use transport::run;
// endregion: --- Modules
