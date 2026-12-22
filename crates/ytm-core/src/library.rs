use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, Row, params};

use crate::{ArtistLink, Result, Track, paths};

const SCHEMA: &str = "
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = NORMAL;
    CREATE TABLE IF NOT EXISTS tracks (
        id TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        artists TEXT NOT NULL,
        artist_links TEXT,
        album TEXT,
        album_id TEXT,
        duration INTEGER,
        cover TEXT
    );
    CREATE TABLE IF NOT EXISTS plays (
        track_id TEXT NOT NULL REFERENCES tracks(id),
        played_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS plays_by_track ON plays(track_id, played_at);
    CREATE TABLE IF NOT EXISTS liked (
        position INTEGER PRIMARY KEY,
        track_id TEXT NOT NULL REFERENCES tracks(id)
    );
    CREATE TABLE IF NOT EXISTS reported_plays (
        track_id TEXT NOT NULL,
        reported_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS reported_plays_by_track ON reported_plays(track_id, reported_at);
";

/// The local play history, in SQLite. It works signed out and needs no network, so the app can
/// show something the moment it opens.
pub struct Library {
    db: Mutex<Connection>,
}

impl Library {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        #[cfg(unix)]
        if path != Path::new(":memory:") && !path.exists() {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path)?;
        }
        let db = Connection::open(path)?;
        restrict_db_files(path)?;
        db.execute_batch(SCHEMA)?;
        add_missing_columns(&db)?;
        restrict_db_files(path)?;
        Ok(Self { db: Mutex::new(db) })
    }

    pub fn record_play(&self, track: &Track) -> Result<()> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let db = self.db.lock().unwrap();
        save_track(&db, track)?;
        db.execute("INSERT INTO plays (track_id, played_at) VALUES (?1, ?2)", params![track.id, now])?;
        Ok(())
    }

    /// Records that ytm sent a play report to YouTube for `track_id` from this machine.
    pub fn record_reported(&self, track_id: &str) -> Result<()> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        self.record_reported_at(track_id, now)
    }

    pub(crate) fn record_reported_at(&self, track_id: &str, reported_at: i64) -> Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO reported_plays (track_id, reported_at) VALUES (?1, ?2)",
            params![track_id, reported_at],
        )?;
        Ok(())
    }

    /// Track ids ytm reported from this machine at or after `since` (Unix seconds), with each
    /// track's latest report time.
    pub fn reported_since(&self, since: i64) -> Result<HashMap<String, i64>> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare_cached(
            "SELECT track_id, MAX(reported_at) FROM reported_plays
             WHERE reported_at >= ?1
             GROUP BY track_id",
        )?;
        let rows = stmt.query_map([since], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<rusqlite::Result<HashMap<_, _>>>().map_err(Into::into)
    }

    /// Each played track once, most recently played first.
    pub fn recent(&self, limit: usize) -> Result<Vec<Track>> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare_cached(
            "SELECT t.id, t.title, t.artists, t.artist_links, t.album, t.album_id, t.duration, t.cover
             FROM tracks t
             JOIN (SELECT track_id, MAX(played_at) AS last FROM plays GROUP BY track_id) p
               ON p.track_id = t.id
             ORDER BY p.last DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], track_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Replaces the saved liked list with `tracks`, preserving order.
    pub fn save_liked(&self, tracks: &[Track]) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM liked", [])?;
        {
            let mut insert = tx.prepare_cached("INSERT INTO liked (position, track_id) VALUES (?1, ?2)")?;
            for (position, track) in tracks.iter().enumerate() {
                save_track(&tx, track)?;
                insert.execute(params![position as i64, track.id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The saved liked songs, in their original order.
    pub fn liked(&self) -> Result<Vec<Track>> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare_cached(
            "SELECT t.id, t.title, t.artists, t.artist_links, t.album, t.album_id, t.duration, t.cover
             FROM liked l
             JOIN tracks t ON t.id = l.track_id
             ORDER BY l.position",
        )?;
        let rows = stmt.query_map([], track_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn restrict_db_files(path: &Path) -> Result<()> {
    paths::restrict_to_owner(path)?;
    for suffix in ["-wal", "-shm"] {
        paths::restrict_to_owner(&paths::with_suffix(path, suffix))?;
    }
    Ok(())
}

fn add_missing_columns(db: &Connection) -> rusqlite::Result<()> {
    let mut stmt = db.prepare("PRAGMA table_info(tracks)")?;
    let columns = stmt.query_map([], |row| row.get::<_, String>(1))?.collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|column| column == "artist_links") {
        db.execute("ALTER TABLE tracks ADD COLUMN artist_links TEXT", [])?;
    }
    if !columns.iter().any(|column| column == "album_id") {
        db.execute("ALTER TABLE tracks ADD COLUMN album_id TEXT", [])?;
    }
    Ok(())
}

fn save_track(db: &Connection, track: &Track) -> rusqlite::Result<()> {
    let artist_links = serde_json::to_string(
        &track.artist_links.iter().map(|link| (link.id.as_deref(), link.name.as_str())).collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".to_owned());
    db.execute(
        "INSERT INTO tracks (id, title, artists, artist_links, album, album_id, duration, cover)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
             title = excluded.title, artists = excluded.artists, artist_links = excluded.artist_links,
             album = excluded.album, album_id = excluded.album_id,
             duration = excluded.duration, cover = excluded.cover",
        params![
            track.id,
            track.title,
            track.artists,
            artist_links,
            track.album,
            track.album_id,
            track.duration,
            track.cover
        ],
    )?;
    Ok(())
}

fn parse_artist_links(raw: Option<String>) -> Vec<ArtistLink> {
    let Some(raw) = raw else { return Vec::new() };
    let Ok(entries) = serde_json::from_str::<Vec<(Option<String>, String)>>(&raw) else {
        return Vec::new();
    };
    entries.into_iter().map(|(id, name)| ArtistLink { id, name }).collect()
}

fn track_from_row(row: &Row<'_>) -> rusqlite::Result<Track> {
    Ok(Track {
        id: row.get(0)?,
        title: row.get(1)?,
        artists: row.get(2)?,
        artist_links: parse_artist_links(row.get(3)?),
        album: row.get(4)?,
        album_id: row.get(5)?,
        duration: row.get(6)?,
        cover: row.get(7)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Title {id}"),
            artists: "Artist".into(),
            artist_links: Vec::new(),
            album: None,
            album_id: None,
            duration: Some(180),
            cover: None,
        }
    }

    fn ids(tracks: Vec<Track>) -> Vec<String> {
        tracks.into_iter().map(|t| t.id).collect()
    }

    #[test]
    fn reported_plays_keep_latest_time_per_track_and_filter_by_since() {
        let library = Library::open(Path::new(":memory:")).unwrap();
        library.record_reported_at("a", 1_000).unwrap();
        library.record_reported_at("a", 2_000).unwrap();
        library.record_reported_at("b", 500).unwrap();
        let reports = library.reported_since(900).unwrap();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports.get("a"), Some(&2_000));
        let reports = library.reported_since(500).unwrap();
        assert_eq!(reports.get("a"), Some(&2_000));
        assert_eq!(reports.get("b"), Some(&500));
        assert!(library.reported_since(2_001).unwrap().is_empty());
    }

    #[test]
    fn recent_lists_each_track_once_newest_first() {
        let library = Library::open(Path::new(":memory:")).unwrap();
        library.record_play(&track("a")).unwrap();
        library.record_play(&track("b")).unwrap();
        library
            .db
            .lock()
            .unwrap()
            .execute("UPDATE plays SET played_at = played_at - 10 WHERE track_id = 'a'", [])
            .unwrap();
        library.record_play(&track("a")).unwrap();
        assert_eq!(ids(library.recent(10).unwrap()), ["a", "b"]);
    }

    #[test]
    fn liked_round_trips_in_order_with_metadata() {
        let library = Library::open(Path::new(":memory:")).unwrap();
        let mut second = track("b");
        second.title = "Renamed".into();
        second.cover = Some("https://example.test/b.jpg".into());
        second.artist_links = vec![crate::ArtistLink { id: Some("UC1".into()), name: "Artist".into() }];
        second.album = Some("Discovery".into());
        second.album_id = Some("MPREb_discovery".into());
        library.save_liked(&[track("a"), second, track("c")]).unwrap();
        let liked = library.liked().unwrap();
        assert_eq!(ids(liked.clone()), ["a", "b", "c"]);
        assert_eq!(liked[1].title, "Renamed");
        assert_eq!(liked[1].cover.as_deref(), Some("https://example.test/b.jpg"));
        assert_eq!(liked[1].artist_links[0].id.as_deref(), Some("UC1"));
        assert_eq!(liked[1].album.as_deref(), Some("Discovery"));
        assert_eq!(liked[1].album_id.as_deref(), Some("MPREb_discovery"));
    }

    #[test]
    fn save_liked_replaces_the_previous_list() {
        let library = Library::open(Path::new(":memory:")).unwrap();
        library.save_liked(&[track("a"), track("b")]).unwrap();
        library.save_liked(&[track("c")]).unwrap();
        assert_eq!(ids(library.liked().unwrap()), ["c"]);
        library.save_liked(&[]).unwrap();
        assert!(library.liked().unwrap().is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn creates_the_database_and_wal_files_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("ytm-library-perms-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.db");
        let library = Library::open(&path).unwrap();
        library.record_play(&track("a")).unwrap();
        drop(library);
        let wal = paths::with_suffix(&path, "-wal");
        let shm = paths::with_suffix(&path, "-shm");
        for file in [path, wal, shm] {
            if file.exists() {
                assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
