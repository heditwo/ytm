use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};

use crate::{Result, Track};

const SCHEMA: &str = "
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = NORMAL;
    CREATE TABLE IF NOT EXISTS tracks (
        id TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        artists TEXT NOT NULL,
        album TEXT,
        duration INTEGER,
        cover TEXT
    );
    CREATE TABLE IF NOT EXISTS plays (
        track_id TEXT NOT NULL REFERENCES tracks(id),
        played_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS plays_by_track ON plays(track_id, played_at);
";

/// The local play history, in SQLite. It works signed out and needs no network, so the app can
/// show something the moment it opens.
pub struct Library {
    db: Mutex<Connection>,
}

impl Library {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(SCHEMA)?;
        Ok(Self { db: Mutex::new(db) })
    }

    pub fn record_play(&self, track: &Track) -> Result<()> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO tracks (id, title, artists, album, duration, cover)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                 title = excluded.title, artists = excluded.artists, album = excluded.album,
                 duration = excluded.duration, cover = excluded.cover",
            params![track.id, track.title, track.artists, track.album, track.duration, track.cover],
        )?;
        db.execute("INSERT INTO plays (track_id, played_at) VALUES (?1, ?2)", params![track.id, now])?;
        Ok(())
    }

    /// Each played track once, most recently played first.
    pub fn recent(&self, limit: usize) -> Result<Vec<Track>> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare_cached(
            "SELECT t.id, t.title, t.artists, t.album, t.duration, t.cover
             FROM tracks t
             JOIN (SELECT track_id, MAX(played_at) AS last FROM plays GROUP BY track_id) p
               ON p.track_id = t.id
             ORDER BY p.last DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |row| {
            Ok(Track {
                id: row.get(0)?,
                title: row.get(1)?,
                artists: row.get(2)?,
                album: row.get(3)?,
                duration: row.get(4)?,
                cover: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Title {id}"),
            artists: "Artist".into(),
            album: None,
            duration: Some(180),
            cover: None,
        }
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
        let ids: Vec<_> = library.recent(10).unwrap().into_iter().map(|t| t.id).collect();
        assert_eq!(ids, ["a", "b"]);
    }
}
