use std::sync::Arc;

use rustypipe::client::RustyPipe;
use tokio::runtime::Runtime;

use crate::Result;
use crate::artwork::Artwork;
use crate::auth::Auth;
use crate::catalog::Catalog;
use crate::discover::Discover;
use crate::explore::Explore;
use crate::library::Library;
use crate::library_edit::LibraryEdit;
use crate::lyrics::LyricsService;
use crate::paths::Paths;
use crate::stream::Streams;

/// The services behind ytm, sharing one async runtime and one YouTube client.
///
/// Every method blocks. Sign-in and sign-out go through `Client` rather than an `Auth`
/// service because they also invalidate stream URLs resolved for the previous session.
pub struct Client {
    catalog: Catalog,
    discover: Discover,
    explore: Explore,
    lyrics: LyricsService,
    streams: Streams,
    library: Arc<Library>,
    library_edit: LibraryEdit,
    artwork: Artwork,
    auth: Auth,
    // Declared last so it drops after the services that hold its handle.
    _runtime: Arc<Runtime>,
}

impl Client {
    pub fn open() -> Result<Self> {
        let paths = Paths::resolve()?;
        let runtime = Arc::new(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?);
        let rustypipe = {
            let _guard = runtime.enter();
            // ytm makes its own player requests and needs no PO tokens.
            RustyPipe::builder().storage_dir(paths.data()).no_botguard().build()?
        };
        let rt = runtime.handle().clone();
        let http = reqwest::Client::new();
        let library = Arc::new(Library::open(&paths.library_db())?);
        Ok(Self {
            catalog: Catalog::new(rt.clone(), rustypipe.clone()),
            discover: Discover::new(rt.clone(), rustypipe.clone(), paths.discover_cache()),
            explore: Explore::new(rt.clone(), rustypipe.clone(), paths.explore_cache()),
            lyrics: LyricsService::new(rt.clone(), rustypipe.clone(), http.clone(), paths.lyrics_cache()),
            streams: Streams::new(
                rt.clone(),
                rustypipe.clone(),
                http.clone(),
                Arc::clone(&library),
                paths.cookies_txt(),
                paths.challenges(),
                paths.stream_cache(),
                paths.audio_cache(),
            ),
            library_edit: LibraryEdit::new(rt.clone(), rustypipe.clone()),
            library,
            artwork: Artwork::new(rt.clone(), http, paths.thumbnails()),
            auth: Auth::new(rt, rustypipe, paths),
            _runtime: runtime,
        })
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn discover(&self) -> &Discover {
        &self.discover
    }

    pub fn explore(&self) -> &Explore {
        &self.explore
    }

    pub fn lyrics(&self) -> &LyricsService {
        &self.lyrics
    }

    pub fn streams(&self) -> &Streams {
        &self.streams
    }

    pub fn library(&self) -> &Library {
        &self.library
    }

    pub fn library_edit(&self) -> &LibraryEdit {
        &self.library_edit
    }

    pub fn artwork(&self) -> &Artwork {
        &self.artwork
    }

    pub fn is_signed_in(&self) -> bool {
        self.auth.is_signed_in()
    }

    /// Opens Google's sign-in page in a browser window that ytm owns and waits until the user
    /// finishes. This is how ytm signs in on every platform; see [`crate::auth`] for why.
    pub fn sign_in_with_window(&self) -> Result<()> {
        self.auth.sign_in_with_window()?;
        self.streams.invalidate();
        Ok(())
    }

    /// For machines without a browser: a Netscape cookies.txt file exported elsewhere.
    pub fn sign_in_with_cookies_txt(&self, cookies_txt: &str) -> Result<()> {
        self.auth.sign_in_with_cookies_txt(cookies_txt)?;
        self.streams.invalidate();
        Ok(())
    }

    pub fn sign_out(&self) -> Result<()> {
        self.auth.sign_out()?;
        self.streams.invalidate();
        Ok(())
    }
}
