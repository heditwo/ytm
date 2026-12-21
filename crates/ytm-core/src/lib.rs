//! Everything ytm does that is not UI: the YouTube Music catalog, audio stream resolution,
//! sign-in, playback through libmpv, system media controls and the local play history.
//!
//! [`Client`] is the entry point. Its calls block on network or disk, so run them on worker
//! threads, never on a UI thread. [`Player`] and [`MediaControls`] are separate because they
//! run on their own threads and never block.

mod artwork;
mod auth;
mod catalog;
mod client;
mod discover;
mod error;
mod library;
mod media_controls;
mod model;
mod paths;
mod player;
mod process;
mod settings;
mod stream;

pub use artwork::Artwork;
pub use catalog::Catalog;
pub use client::Client;
pub use discover::{Collection, CollectionKind, Discover, Shelf, ShelfItem};
pub use error::{Error, Result};
pub use library::Library;
pub use media_controls::{MediaCommand, MediaControls, NowPlaying, PlaybackState};
pub use model::{Track, format_duration};
pub use player::{Player, PlayerEvent};
pub use settings::{Settings, clamp_volume};
pub use stream::{Stream, StreamSource, Streams};
