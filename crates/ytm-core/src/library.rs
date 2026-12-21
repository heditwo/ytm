use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, Row, params};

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
    CREATE TABLE IF NOT EXISTS liked (
        position INTEGER PRIMARY KEY,
        track_id TEXT NOT NULL REFERENCES tracks(id)
    );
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
        save_track(&db, track)?;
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
            "SELECT t.id, t.title, t.artists, t.album, t.duration, t.cover
             FROM liked l
             JOIN tracks t ON t.id = l.track_id
             ORDER BY l.position",
        )?;
        let rows = stmt.query_map([], track_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn save_track(db: &Connection, track: &Track) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO tracks (id, title, artists, album, duration, cover)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET
             title = excluded.title, artists = excluded.artists, album = excluded.album,
             duration = excluded.duration, cover = excluded.cover",
        params![track.id, track.title, track.artists, track.album, track.duration, track.cover],
    )?;
    Ok(())
}

fn track_from_row(row: &Row<'_>) -> rusqlite::Result<Track> {
    Ok(Track {
        id: row.get(0)?,
        title: row.get(1)?,
        artists: row.get(2)?,
        album: row.get(3)?,
        duration: row.get(4)?,
        cover: row.get(5)?,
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
            album: None,
            duration: Some(180),
            cover: None,
        }
    }

    fn ids(tracks: Vec<Track>) -> Vec<String> {
        tracks.into_iter().map(|t| t.id).collect()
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
        library.save_liked(&[track("a"), second, track("c")]).unwrap();
        let liked = library.liked().unwrap();
        assert_eq!(ids(liked.clone()), ["a", "b", "c"]);
        assert_eq!(liked[1].title, "Renamed");
        assert_eq!(liked[1].cover.as_deref(), Some("https://example.test/b.jpg"));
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
}
