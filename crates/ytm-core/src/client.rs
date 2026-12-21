use std::path::PathBuf;
use std::sync::Arc;

use rustypipe::client::RustyPipe;
use tokio::runtime::Runtime;

use crate::Result;
use crate::artwork::Artwork;
use crate::auth::Auth;
use crate::catalog::Catalog;
use crate::library::Library;
use crate::paths::Paths;
use crate::stream::Streams;

/// The services behind ytm, sharing one async runtime and one YouTube client.
///
/// Every method blocks. Sign-in and sign-out go through `Client` rather than an `Auth`
/// service because they also invalidate stream URLs resolved for the previous session.
pub struct Client {
    catalog: Catalog,
    streams: Streams,
    library: Library,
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
            let mut builder =
                RustyPipe::builder().storage_dir(paths.data()).botguard_snapshot_file(paths.botguard_snapshot());
            if let Some(bin) = botguard_bin() {
                builder = builder.botguard_bin(bin);
            }
            builder.build()?
        };
        let rt = runtime.handle().clone();
        let http = reqwest::Client::new();
        Ok(Self {
            catalog: Catalog::new(rt.clone(), rustypipe.clone()),
            streams: Streams::new(rt.clone(), rustypipe.clone(), http.clone(), paths.cookies_txt()),
            library: Library::open(&paths.library_db())?,
            artwork: Artwork::new(rt.clone(), http, paths.thumbnails()),
            auth: Auth::new(rt, rustypipe, paths),
            _runtime: runtime,
        })
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn streams(&self) -> &Streams {
        &self.streams
    }

    pub fn library(&self) -> &Library {
        &self.library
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

/// rustypipe-botguard makes the PO tokens that unlock full streams. rustypipe finds it on PATH by
/// itself; also look where `cargo install` puts it.
fn botguard_bin() -> Option<PathBuf> {
    let name = format!("rustypipe-botguard{}", std::env::consts::EXE_SUFFIX);
    let on_path = std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(&name).is_file()));
    if on_path {
        return None;
    }
    let cargo_bin = dirs::home_dir()?.join(".cargo").join("bin").join(name);
    cargo_bin.is_file().then_some(cargo_bin)
}
