use super::LibraryDb;
use super::clean_opt;
use crate::{LibraryError, now_unix_secs};
use rb_core::TrackId;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};

/// Entity-linking match provenance values stored in `track_entity_links.matched_by`.
pub const ENTITY_MATCH_TAG_MBID: &str = "tag_mbid";
pub const ENTITY_MATCH_ISRC: &str = "isrc";
pub const ENTITY_MATCH_FINGERPRINT: &str = "fingerprint";
pub const ENTITY_MATCH_MANUAL: &str = "manual";

/// Canonical community entity link attached to a local `tracks` row without altering audio tags on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackEntityLink {
    pub track_id: TrackId,
    pub canonical_recording_id: Option<String>,
    pub canonical_artist_ids: Option<String>,
    pub canonical_release_id: Option<String>,
    pub matched_by: String,
    pub verified_at_unix: i64,
}

impl LibraryDb {
    /// Saves or updates a non-destructive canonical community entity link for a local track.
    pub fn upsert_track_entity_link(&self, link: &TrackEntityLink) -> Result<(), LibraryError> {
        upsert_track_entity_link_with(&self.conn, link)
    }

    /// Batch-upserts canonical community entity links inside a single transaction.
    pub fn upsert_track_entity_links_batch(
        &mut self,
        links: &[TrackEntityLink],
    ) -> Result<(), LibraryError> {
        if links.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        for link in links {
            upsert_track_entity_link_with(&tx, link)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Loads the canonical community entity link for `track_id`, if present.
    pub fn load_track_entity_link(
        &self,
        track_id: TrackId,
    ) -> Result<Option<TrackEntityLink>, LibraryError> {
        self.conn
            .query_row(
                "SELECT track_id, canonical_recording_id, canonical_artist_ids,
                        canonical_release_id, matched_by, verified_at_unix
                 FROM track_entity_links
                 WHERE track_id = ?1",
                params![track_id.0],
                track_entity_link_from_row,
            )
            .optional()
            .map_err(Into::into)
    }

    /// Loads all canonical community entity links keyed by local `TrackId`.
    pub fn load_all_track_entity_links(&self) -> Result<HashMap<TrackId, TrackEntityLink>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT track_id, canonical_recording_id, canonical_artist_ids,
                    canonical_release_id, matched_by, verified_at_unix
             FROM track_entity_links",
        )?;
        let rows = stmt.query_map([], track_entity_link_from_row)?;
        let mut out = HashMap::new();
        for row in rows {
            let link = row?;
            out.insert(link.track_id, link);
        }
        Ok(out)
    }

    /// Returns the set of all local `TrackId`s that have a `track_entity_links` row.
    pub fn load_linked_track_ids(&self) -> Result<HashSet<TrackId>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT track_id FROM track_entity_links")?;
        let rows = stmt.query_map([], |r| Ok(TrackId(r.get(0)?)))?;
        let mut out = HashSet::new();
        for row in rows {
            out.insert(row?);
        }
        Ok(out)
    }

    /// Removes the canonical community entity link for `track_id`.
    pub fn delete_track_entity_link(&self, track_id: TrackId) -> Result<bool, LibraryError> {
        let changed = self.conn.execute(
            "DELETE FROM track_entity_links WHERE track_id = ?1",
            params![track_id.0],
        )?;
        Ok(changed > 0)
    }
}

pub(super) fn resolve_play_entity_ids<'a>(
    tag_rec: Option<&'a str>,
    tag_rel: Option<&'a str>,
    tag_artists: Option<&'a str>,
    linked: Option<&'a TrackEntityLink>,
) -> (Option<&'a str>, Option<&'a str>, Option<&'a str>) {
    let Some(link) = linked else {
        return (tag_rec, tag_rel, tag_artists);
    };
    let l_rec = clean_opt(&link.canonical_recording_id);
    let l_rel = clean_opt(&link.canonical_release_id);
    let l_art = clean_opt(&link.canonical_artist_ids);
    if link.matched_by == ENTITY_MATCH_MANUAL {
        (l_rec.or(tag_rec), l_rel.or(tag_rel), l_art.or(tag_artists))
    } else {
        (tag_rec.or(l_rec), tag_rel.or(l_rel), tag_artists.or(l_art))
    }
}

fn normalize_entity_match_by(raw: &str) -> Result<&'static str, LibraryError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        ENTITY_MATCH_TAG_MBID => Ok(ENTITY_MATCH_TAG_MBID),
        ENTITY_MATCH_ISRC => Ok(ENTITY_MATCH_ISRC),
        ENTITY_MATCH_FINGERPRINT => Ok(ENTITY_MATCH_FINGERPRINT),
        ENTITY_MATCH_MANUAL => Ok(ENTITY_MATCH_MANUAL),
        other => Err(LibraryError::Validation(format!(
            "Unsupported track_entity_links.matched_by value '{other}'"
        ))),
    }
}

fn upsert_track_entity_link_with(
    conn: &Connection,
    link: &TrackEntityLink,
) -> Result<(), LibraryError> {
    let matched_by = normalize_entity_match_by(&link.matched_by)?;
    let verified = if link.verified_at_unix > 0 {
        link.verified_at_unix
    } else {
        now_unix_secs()
    };
    let mut stmt = conn.prepare_cached(
        "INSERT INTO track_entity_links (
            track_id, canonical_recording_id, canonical_artist_ids,
            canonical_release_id, matched_by, verified_at_unix
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(track_id) DO UPDATE SET
            canonical_recording_id = excluded.canonical_recording_id,
            canonical_artist_ids = excluded.canonical_artist_ids,
            canonical_release_id = excluded.canonical_release_id,
            matched_by = excluded.matched_by,
            verified_at_unix = excluded.verified_at_unix",
    )?;
    stmt.execute(params![
        link.track_id.0,
        clean_opt(&link.canonical_recording_id),
        clean_opt(&link.canonical_artist_ids),
        clean_opt(&link.canonical_release_id),
        matched_by,
        verified,
    ])?;
    Ok(())
}

pub(super) fn track_entity_link_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TrackEntityLink> {
    Ok(TrackEntityLink {
        track_id: TrackId(r.get(0)?),
        canonical_recording_id: r.get(1)?,
        canonical_artist_ids: r.get(2)?,
        canonical_release_id: r.get(3)?,
        matched_by: r.get(4)?,
        verified_at_unix: r.get(5)?,
    })
}

