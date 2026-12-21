//! Everything ytm does that is not UI: the YouTube Music catalog, audio stream resolution,
//! sign-in, playback through libmpv and the local play history.
//!
//! [`Client`] is the entry point. Its calls block on network or disk, so run them on worker
//! threads, never on a UI thread. [`Player`] is separate because playback runs on mpv's own
//! threads and never blocks.

mod artwork;
mod auth;
mod catalog;
mod client;
mod error;
mod library;
mod model;
mod paths;
mod player;
mod stream;

pub use artwork::Artwork;
pub use catalog::Catalog;
pub use client::Client;
pub use error::{Error, Result};
pub use library::Library;
pub use model::{Track, format_duration};
pub use player::{Player, PlayerEvent};
pub use stream::{Stream, Streams};
