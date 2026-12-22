//! Everything ytm does that is not UI: the YouTube Music catalog, audio stream resolution,
//! sign-in, playback through libmpv, system media controls and the local play history.
//!
//! [`Client`] is the entry point. Its calls block on network or disk, so run them on worker
//! threads, never on a UI thread. [`Player`] and [`MediaControls`] are separate because they
//! run on their own threads and never block.

mod artist;
mod artwork;
mod auth;
mod catalog;
mod client;
mod crossfade;
mod discord;
mod discover;
mod downloads;
mod error;
mod explore;
mod history;
mod library;
mod library_edit;
mod lyrics;
mod media_controls;
mod model;
mod paths;
mod player;
mod process;
mod settings;
mod stream;
mod user_library;

pub use artist::{AlbumPage, ArtistPage, ArtistSummary, format_subscribers};
pub use artwork::Artwork;
pub use catalog::{Catalog, SearchFilter, SearchResults, TopResult};
pub use client::Client;
pub use crossfade::{
    CROSSFADE_UPDATE_HZ, MANUAL_FADE_SECONDS, crossfade_start, equal_power_gains, manual_fade_gain, same_album,
    update_interval_ms,
};
pub use discord::{CLIENT_ID as DISCORD_CLIENT_ID, DiscordNowPlaying, DiscordPresence};
pub use discover::{Collection, CollectionKind, Discover, PlaylistMeta, Shelf, ShelfItem};
pub use downloads::{
    ActiveDownload, ActiveDownloadState, DownloadEvent, DownloadedCollection, DownloadedTrack, Downloads,
    DownloadsSnapshot, TrackDownloadStatus,
};
pub use error::{Error, Result};
pub use explore::{Explore, ExplorePage, Genre, GenrePage};

pub use library::Library;
pub use library_edit::{LibraryEdit, Rating};
pub use lyrics::{LyricLine, Lyrics, LyricsService, current_line};
pub use media_controls::{MediaCommand, MediaControls, NowPlaying, PlaybackState};
pub use model::{ArtistLink, Track, format_duration};
pub use player::{CrossfadeSnapshot, Player, PlayerEvent};
pub use settings::{
    AUDIO_CACHE_CAPS, AUDIO_QUALITY_ORDER, AudioQuality, DEFAULT_AUDIO_CACHE_LIMIT, GIB, MAX_CROSSFADE_SECONDS,
    RepeatMode, Settings, clamp_audio_cache_limit, clamp_crossfade, clamp_volume,
};
pub use stream::{Stream, StreamSource, Streams};
pub use user_library::{LibraryData, UserLibrary};
