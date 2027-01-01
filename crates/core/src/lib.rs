//! Everything the desktop and Android players share: the catbox.moe API,
//! the local library, encrypted sync through an album, and the track cache.
//!
//! All calls block; run them off the UI thread.

pub mod account;
pub mod cache;
pub mod catbox;
mod crypto;
pub mod download;
mod error;
mod http;
pub mod imported;
pub mod leveling;
pub mod library;
pub mod lyrics;
pub mod media;
pub mod model;
mod names;
mod parts;
pub mod plays;
pub mod proxies;
pub mod releases;
mod store;
pub mod sync;

pub use account::{Account, Userhash};
pub use catbox::{Catbox, Endpoints};
pub use download::{Downloader, TrackReader};
pub use error::{Error, Result};
pub use library::{AddOutcome, Library};
pub use model::{FileName, Loudness, Playlist, Track};
pub use names::same as same_name;
pub use plays::{OwnList, Period, Plays};
pub use sync::SyncReport;
