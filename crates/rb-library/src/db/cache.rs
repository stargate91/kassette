use super::LibraryDb;
use crate::LibraryError;
use rb_core::TrackId;
use rusqlite::{OptionalExtension, params};
use std::collections::HashSet;

/// Cached PNG thumbnail bytes and optional dominant `[r, g, b]` accent color.
pub type CachedArtworkThumb = (Vec<u8>, Option<[u8; 3]>);

impl LibraryDb {
    pub fn load_waveform(&self, track_id: TrackId) -> Result<Option<Vec<f32>>, LibraryError> {
        let blob: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT peaks FROM track_waveforms WHERE track_id = ?1",
                params![track_id.0],
                |r| r.get(0),
            )
            .optional()?;
        let Some(bytes) = blob else {
            return Ok(None);
        };
        if !bytes.len().is_multiple_of(4) {
            tracing::warn!(
                "Corrupt waveform blob for track {} ({} bytes, not divisible by 4); discarding",
                track_id.0,
                bytes.len()
            );
            return Ok(None);
        }
        Ok(Some(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect(),
        ))
    }

    pub fn save_waveform(&self, track_id: TrackId, peaks: &[f32]) -> Result<(), LibraryError> {
        let mut bytes = Vec::with_capacity(peaks.len() * 4);
        for &p in peaks {
            bytes.extend_from_slice(&p.to_le_bytes());
        }
        self.conn.execute(
            "INSERT INTO track_waveforms (track_id, peaks) VALUES (?1, ?2)
             ON CONFLICT(track_id) DO UPDATE SET peaks = excluded.peaks",
            params![track_id.0, bytes],
        )?;
        Ok(())
    }

    pub fn load_lyrics_cache(&self, track_id: TrackId) -> Result<Option<String>, LibraryError> {
        self.conn
            .query_row(
                "SELECT raw_lyrics FROM track_lyrics WHERE track_id = ?1",
                params![track_id.0],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn save_lyrics_cache(&self, track_id: TrackId, raw: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO track_lyrics (track_id, raw_lyrics) VALUES (?1, ?2)
             ON CONFLICT(track_id) DO UPDATE SET raw_lyrics = excluded.raw_lyrics",
            params![track_id.0, raw],
        )?;
        Ok(())
    }

    pub fn load_artwork_thumb(
        &self,
        art_key: &str,
        sig: i64,
    ) -> Result<Option<CachedArtworkThumb>, LibraryError> {
        let row: Option<(i64, Vec<u8>, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT sig, png_bytes, dom_rgb FROM artwork_thumbs WHERE art_key = ?1",
                params![art_key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(row.and_then(|(saved_sig, bytes, dom_opt)| {
            (saved_sig == sig).then(|| {
                let rgb = dom_opt.map(|packed| {
                    let u = packed as u32;
                    [((u >> 16) & 0xFF) as u8, ((u >> 8) & 0xFF) as u8, (u & 0xFF) as u8]
                });
                (bytes, rgb)
            })
        }))
    }

    pub fn save_artwork_thumb(
        &self,
        art_key: &str,
        sig: i64,
        png_bytes: &[u8],
        dom_rgb: Option<[u8; 3]>,
    ) -> Result<(), LibraryError> {
        let packed = dom_rgb.map(|[r, g, b]| ((r as i64) << 16) | ((g as i64) << 8) | (b as i64));
        self.conn.execute(
            "INSERT INTO artwork_thumbs (art_key, sig, png_bytes, dom_rgb) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(art_key) DO UPDATE SET sig = excluded.sig, png_bytes = excluded.png_bytes, dom_rgb = excluded.dom_rgb",
            params![art_key, sig, png_bytes, packed],
        )?;
        Ok(())
    }

    pub fn load_setting(&self, key: &str) -> Result<Option<String>, LibraryError> {
        self.conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn save_settings_batch(&mut self, entries: &[(&str, &str)]) -> Result<(), LibraryError> {
        if entries.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )?;
            for &(k, v) in entries {
                stmt.execute(params![k, v])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn is_negative_lookup_cached(
        &self,
        kind: &str,
        cache_key: &str,
        max_age_secs: i64,
        now_unix: i64,
    ) -> Result<bool, LibraryError> {
        let min_ts = now_unix.saturating_sub(max_age_secs);
        let ts: Option<i64> = self
            .conn
            .query_row(
                "SELECT checked_at_unix FROM lookup_negative_cache WHERE kind = ?1 AND cache_key = ?2",
                params![kind, cache_key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(ts.is_some_and(|t| t >= min_ts))
    }

    pub fn load_negative_lookup_keys(
        &self,
        kind: &str,
        max_age_secs: i64,
        now_unix: i64,
    ) -> Result<HashSet<String>, LibraryError> {
        let min_ts = now_unix.saturating_sub(max_age_secs);
        let mut stmt = self.conn.prepare(
            "SELECT cache_key FROM lookup_negative_cache WHERE kind = ?1 AND checked_at_unix >= ?2",
        )?;
        let rows = stmt.query_map(params![kind, min_ts], |r| r.get(0))?;
        let mut out = HashSet::new();
        for r in rows {
            out.insert(r?);
        }
        Ok(out)
    }

    pub fn record_negative_lookup(
        &self,
        kind: &str,
        cache_key: &str,
        now_unix: i64,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO lookup_negative_cache (kind, cache_key, checked_at_unix)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(kind, cache_key) DO UPDATE SET checked_at_unix = excluded.checked_at_unix",
            params![kind, cache_key, now_unix],
        )?;
        Ok(())
    }

    pub fn clear_negative_lookup(
        &self,
        kind: &str,
        cache_key: &str,
    ) -> Result<(), LibraryError> {
        self.conn.execute(
            "DELETE FROM lookup_negative_cache WHERE kind = ?1 AND cache_key = ?2",
            params![kind, cache_key],
        )?;
        Ok(())
    }
}

