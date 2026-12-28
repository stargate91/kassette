pub mod artist_art;
pub mod cover_art;
pub mod cue;
pub mod db;
pub mod file_ops;
pub mod image_header;
pub mod m3u;
pub mod metadata;
pub mod scanner;
mod scanner_probe;
pub mod video_poster;
pub mod watcher;

pub use db::{
    CURRENT_SCHEMA_VERSION, ENTITY_MATCH_FINGERPRINT, ENTITY_MATCH_ISRC, ENTITY_MATCH_MANUAL,
    ENTITY_MATCH_TAG_MBID, LibraryDb, PLAY_OUTCOME_COMPLETED, PLAY_OUTCOME_PARTIAL,
    PLAY_OUTCOME_SKIPPED, PLAY_SYNC_PENDING, PLAY_SYNC_SYNCED, PendingScrobble, PlayHistoryEntry,
    PlayHistoryRecord, TrackEntityLink,
};
pub use metadata::{is_audio_file, read_track_metadata};
pub use scanner::PreparedScan;
pub use watcher::{LibraryWatcher, is_fs_remove_or_rename};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum LibraryError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("notify error: {0}")]
    Notify(#[from] notify::Error),
    #[error("unsupported database schema version {found} (max supported {supported}); please upgrade Kassette")]
    UnsupportedSchemaVersion { found: u32, supported: u32 },
    #[error("{0}")]
    Validation(String),
}

#[derive(Debug, Clone, Default)]
pub struct ScanStats {
    pub files_seen: usize,
    pub tracks_updated: usize,
    pub tracks_skipped: usize,
    pub cue_tracks_added: usize,
    pub errors: usize,
}

/// Generates a lowercase RFC 4122 v4 UUID string for idempotent event synchronization.
pub fn new_event_uid() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);

    let mut h1 = RandomState::new().build_hasher();
    h1.write_u64(seq);
    let mut hi = h1.finish();

    let mut h2 = RandomState::new().build_hasher();
    h2.write_u64(seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut lo = h2.finish();

    hi = (hi & !0xF000_u64) | 0x4000_u64;
    lo = (lo & !(0xC000_u64 << 48)) | (0x8000_u64 << 48);

    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (hi >> 32) as u32,
        ((hi >> 16) & 0xFFFF) as u16,
        (hi & 0xFFFF) as u16,
        ((lo >> 48) & 0xFFFF) as u16,
        lo & 0x0000_FFFF_FFFF_FFFF,
    )
}

pub(crate) fn now_unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
