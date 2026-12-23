mod cache;
mod entity_links;
mod migrations;
mod play_history;
mod playlists;
mod scrobbles;
mod tracks;

#[cfg(test)]
mod tests;

pub use cache::CachedArtworkThumb;
pub use entity_links::{
    ENTITY_MATCH_FINGERPRINT, ENTITY_MATCH_ISRC, ENTITY_MATCH_MANUAL, ENTITY_MATCH_TAG_MBID,
    TrackEntityLink,
};
pub use migrations::CURRENT_SCHEMA_VERSION;
#[cfg(test)]
pub(crate) use migrations::add_column_if_missing;
pub use crate::new_event_uid;
pub use play_history::{
    PLAY_OUTCOME_COMPLETED, PLAY_OUTCOME_PARTIAL, PLAY_OUTCOME_SKIPPED, PLAY_SYNC_PENDING,
    PLAY_SYNC_SYNCED, PlayHistoryEntry, PlayHistoryRecord,
};
pub use scrobbles::PendingScrobble;
pub(crate) use tracks::upsert_track_tx;

use crate::LibraryError;
use rusqlite::Connection;
use std::path::Path;

/// SQLite-backed music library store (tracks, tags, playlists, play history, and caches).
pub struct LibraryDb {
    pub(crate) conn: Connection,
}

impl LibraryDb {
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let mut db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, LibraryError> {
        let conn = Connection::open_in_memory()?;
        let mut db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    /// Returns the database's current `PRAGMA user_version`.
    pub fn schema_version(&self) -> Result<u32, LibraryError> {
        self.conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(LibraryError::from)
    }
}

pub(super) fn clean_opt(opt: &Option<String>) -> Option<&str> {
    opt.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

