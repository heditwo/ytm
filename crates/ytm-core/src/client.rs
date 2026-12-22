use std::sync::Arc;
use std::time::Duration;

use rustypipe::client::RustyPipe;
use tokio::runtime::Runtime;

use crate::Result;
use crate::artwork::Artwork;
use crate::auth::Auth;
use crate::catalog::Catalog;
use crate::discover::Discover;
use crate::downloads::Downloads;
use crate::explore::Explore;
use crate::library::Library;
use crate::library_edit::LibraryEdit;
use crate::lyrics::LyricsService;
use crate::paths::Paths;
use crate::settings::Settings;
use crate::stream::Streams;
use crate::user_library::UserLibrary;

/// Time to reach a server before a request fails.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest silence between bytes of a response. Streaming downloads stay alive as long as data
/// arrives, while a stalled server fails instead of keeping a task blocked.
const READ_TIMEOUT: Duration = Duration::from_secs(20);

/// The shared HTTP client: bounded connect and per-read idle time, with no total timeout so
/// audio streaming and downloads can finish.
pub(crate) fn http_client() -> reqwest::Client {
    http_client_with(CONNECT_TIMEOUT, READ_TIMEOUT)
}

pub(crate) fn http_client_with(connect: Duration, read: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(connect)
        .read_timeout(read)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// The services behind ytm, sharing one async runtime and one YouTube client.
///
/// Every method blocks. Sign-in and sign-out go through `Client` rather than an `Auth`
/// service because they also invalidate stream URLs resolved for the previous session.
pub struct Client {
    catalog: Catalog,
    discover: Discover,
    explore: Explore,
    user_library: UserLibrary,
    lyrics: LyricsService,
    streams: Arc<Streams>,
    downloads: Arc<Downloads>,
    library: Arc<Library>,
    library_edit: LibraryEdit,
    artwork: Artwork,
    auth: Auth,
    paths: Paths,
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
            RustyPipe::builder()
                .storage_dir(paths.data())
                .no_botguard()
                .timeout(READ_TIMEOUT)
                .build_with_client(reqwest::Client::builder().connect_timeout(CONNECT_TIMEOUT))?
        };
        let rt = runtime.handle().clone();
        let http = http_client();
        let library = Arc::new(Library::open(&paths.library_db())?);
        let streams = Arc::new(Streams::new(
            rt.clone(),
            rustypipe.clone(),
            http.clone(),
            Arc::clone(&library),
            paths.cookies_txt(),
            paths.challenges(),
            paths.stream_cache(),
            paths.audio_cache(),
            paths.downloads(),
        ));
        let settings = Settings::load();
        streams.set_audio_quality(settings.audio_quality);
        streams.set_audio_cache_limit(settings.audio_cache_limit_bytes);
        let downloads = Arc::new(Downloads::new(rt.clone(), http.clone(), Arc::clone(&streams), paths.downloads()));
        Ok(Self {
            catalog: Catalog::new(rt.clone(), rustypipe.clone()),
            discover: Discover::new(rt.clone(), rustypipe.clone(), paths.discover_cache()),
            explore: Explore::new(rt.clone(), rustypipe.clone(), paths.explore_cache()),
            user_library: UserLibrary::new(rt.clone(), rustypipe.clone(), paths.library_cache()),
            lyrics: LyricsService::new(rt.clone(), rustypipe.clone(), http.clone(), paths.lyrics_cache()),
            streams,
            downloads,
            library_edit: LibraryEdit::new(rt.clone(), rustypipe.clone()),
            library,
            artwork: Artwork::new(rt.clone(), http, paths.thumbnails(), paths.downloads_covers()),
            auth: Auth::new(rt, rustypipe, paths.clone()),
            paths,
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

    pub fn user_library(&self) -> &UserLibrary {
        &self.user_library
    }

    pub fn lyrics(&self) -> &LyricsService {
        &self.lyrics
    }

    pub fn streams(&self) -> &Streams {
        &self.streams
    }

    pub fn downloads(&self) -> &Downloads {
        &self.downloads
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

    /// The data folder: library, settings and the signed-in session.
    pub fn data_dir(&self) -> &std::path::Path {
        self.paths.data()
    }

    /// Clears cached audio, stream URLs and thumbnails. The session and library stay.
    pub fn clear_cache(&self) -> Result<()> {
        self.streams.clear_caches();
        self.paths.clear_cache()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    fn silent_server(prefix: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut socket = socket;
                    let mut buf = [0u8; 1024];
                    let _ = socket.read(&mut buf);
                    let _ = socket.write_all(prefix);
                    std::thread::sleep(Duration::from_secs(3));
                });
            }
        });
        format!("http://{addr}/")
    }

    fn test_client() -> reqwest::Client {
        http_client_with(Duration::from_millis(200), Duration::from_millis(200))
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    #[test]
    fn request_fails_when_the_server_never_answers() {
        let url = silent_server(b"");
        let started = Instant::now();
        let err = runtime().block_on(async { test_client().get(url).send().await }).unwrap_err();
        assert!(err.is_timeout(), "expected a timeout, got {err}");
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
    }

    #[test]
    fn body_read_fails_when_the_server_stalls() {
        let url = silent_server(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial");
        let rt = runtime();
        let started = Instant::now();
        let err = rt.block_on(async {
            let response = test_client().get(url).send().await.unwrap();
            response.text().await.unwrap_err()
        });
        assert!(err.is_timeout(), "expected a timeout, got {err}");
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
    }
}
