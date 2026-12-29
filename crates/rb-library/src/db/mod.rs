mod cache;
mod entity_links;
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
pub use crate::new_event_uid;
pub use play_history::{
    PLAY_OUTCOME_COMPLETED, PLAY_OUTCOME_PARTIAL, PLAY_OUTCOME_SKIPPED, PLAY_SYNC_PENDING,
    PLAY_SYNC_SYNCED, PlayHistoryEntry, PlayHistoryRecord,
};
pub use scrobbles::PendingScrobble;
pub(crate) use tracks::upsert_track_tx;

use crate::LibraryError;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// Current SQLite schema version (`PRAGMA user_version`).
pub const CURRENT_SCHEMA_VERSION: u32 = 2;

const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../../migrations/0001_init.sql")),
    (2, include_str!("../../migrations/0002_youtube_url.sql")),
];

const PORTABLE_PATH_PREFIX: &str = "$PORTABLE/";

/// SQLite-backed music library store (tracks, tags, playlists, play history, and caches).
pub struct LibraryDb {
    pub(crate) conn: Connection,
    pub(crate) portable_root: Option<PathBuf>,
}

impl LibraryDb {
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let portable_root = path
            .parent()
            .and_then(|dir| {
                (dir.join("portable").exists() || dir.join("portable.txt").exists())
                    .then(|| dir.to_path_buf())
            })
            .or_else(rb_core::tools::portable_root);
        let conn = Connection::open(path)?;
        let mut db = Self {
            conn,
            portable_root,
        };
        db.init_schema()?;
        tracing::info!(
            "Opened library database at {} (portable_root={})",
            path.display(),
            db.portable_root
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "none".to_string())
        );
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, LibraryError> {
        let conn = Connection::open_in_memory()?;
        let mut db = Self {
            conn,
            portable_root: None,
        };
        db.init_schema()?;
        Ok(db)
    }

    /// Returns the database's current `PRAGMA user_version`.
    pub fn schema_version(&self) -> Result<u32, LibraryError> {
        self.conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(LibraryError::from)
    }

    fn init_schema(&mut self) -> Result<(), LibraryError> {
        self.conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 10000;
            PRAGMA temp_store = MEMORY;
            PRAGMA cache_size = -4096;
            PRAGMA foreign_keys = ON;
            ",
        )?;

        let mut version = self.schema_version()?;
        if version > CURRENT_SCHEMA_VERSION {
            tracing::error!(
                "Database schema version {version} is newer than supported {CURRENT_SCHEMA_VERSION}"
            );
            return Err(LibraryError::UnsupportedSchemaVersion {
                found: version,
                supported: CURRENT_SCHEMA_VERSION,
            });
        }

        for &(target_version, sql) in MIGRATIONS {
            if version >= target_version {
                continue;
            }
            tracing::info!("Migrating library schema from v{version} to v{target_version}");
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", target_version)?;
            tx.commit()?;
            version = target_version;
        }

        Ok(())
    }

    /// Executes `f` inside a single `BEGIN IMMEDIATE ... COMMIT` SQLite transaction so batches
    /// of standalone single-statement writes avoid per-item WAL fsync overhead.
    pub fn with_write_batch<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> Result<R, LibraryError> {
        self.conn.execute_batch("BEGIN IMMEDIATE;")?;
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        match res {
            Ok(val) => {
                if let Err(e) = self.conn.execute_batch("COMMIT;") {
                    let _ = self.conn.execute_batch("ROLLBACK;");
                    return Err(e.into());
                }
                Ok(val)
            }
            Err(payload) => {
                let _ = self.conn.execute_batch("ROLLBACK;");
                std::panic::resume_unwind(payload);
            }
        }
    }
}

pub(crate) fn encode_db_path(portable_root: Option<&Path>, path: &Path) -> String {
    if let Some(base) = portable_root
        && let Ok(rel) = path.strip_prefix(base)
    {
        let rel_norm = rel.to_string_lossy().replace('\\', "/");
        return format!("{PORTABLE_PATH_PREFIX}{}", rel_norm.trim_start_matches('/'));
    }
    path.to_string_lossy().into_owned()
}

pub(crate) fn decode_db_path(
    portable_root: Option<&Path>,
    stored: &str,
) -> Result<PathBuf, LibraryError> {
    if let Some(rel) = stored.strip_prefix(PORTABLE_PATH_PREFIX) {
        let Some(base) = portable_root else {
            return Err(LibraryError::Validation(format!(
                "Cannot resolve portable DB path '{stored}' without an active portable root"
            )));
        };
        let mut out = base.to_path_buf();
        for seg in rel.split('/').filter(|s| !s.is_empty()) {
            out.push(seg);
        }
        return Ok(out);
    }
    Ok(PathBuf::from(stored))
}

pub(super) fn clean_opt(opt: &Option<String>) -> Option<&str> {
    opt.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

