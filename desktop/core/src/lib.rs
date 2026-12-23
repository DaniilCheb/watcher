//! Watcher's core: reads agent sessions from local files and databases, read-only.
//! A port of the macOS app's WatcherCore.

pub mod account;
pub mod antigravity;
pub mod detect;
pub mod installed;
pub mod list;
pub mod logs;
pub mod model;
pub mod paths;
pub mod sample;
pub mod sessions;
pub mod tracking;
pub mod usage;
pub mod util;

pub use list::SessionList;
pub use model::*;
pub use paths::Paths;
pub use sessions::RecentSessions;
pub use usage::*;
pub use tracking::{App, Source, Tracking};
