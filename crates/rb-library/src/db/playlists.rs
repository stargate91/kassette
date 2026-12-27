use super::LibraryDb;
use crate::LibraryError;
use rb_core::{Playlist, PlaylistId, TrackId};
use rusqlite::params;
use std::collections::HashMap;

impl LibraryDb {
    pub fn load_playlists(&self) -> Result<Vec<Playlist>, LibraryError> {
        let mut playlists = Vec::new();
        let mut id_to_idx: HashMap<i64, usize> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, name, auto_query FROM playlists ORDER BY tab_order ASC, id ASC")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            for r in rows {
                let (id, name, auto_query) = r?;
                id_to_idx.insert(id, playlists.len());
                playlists.push(Playlist {
                    id: PlaylistId(id),
                    name,
                    tracks: Vec::new(),
                    active_index: None,
                    auto_query,
                });
            }
        }
        if playlists.is_empty() {
            return Ok(playlists);
        }
        let mut item_stmt = self.conn.prepare(
            "SELECT playlist_id, track_id FROM playlist_items ORDER BY playlist_id, position",
        )?;
        let item_rows = item_stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, TrackId(r.get(1)?))))?;
        for r in item_rows {
            let (pid, tid) = r?;
            if let Some(&idx) = id_to_idx.get(&pid) {
                playlists[idx].tracks.push(tid);
            }
        }
        Ok(playlists)
    }

    pub fn save_playlist(&mut self, playlist: &Playlist) -> Result<PlaylistId, LibraryError> {
        let tx = self.conn.transaction()?;
        let id = if playlist.id.0 > 0 {
            tx.execute(
                "INSERT INTO playlists (id, name, auto_query) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, auto_query = excluded.auto_query",
                params![playlist.id.0, playlist.name, playlist.auto_query],
            )?;
            playlist.id.0
        } else {
            tx.execute(
                "INSERT INTO playlists (name, auto_query, tab_order)
                 VALUES (?1, ?2, COALESCE((SELECT MAX(tab_order) + 1 FROM playlists), 0))",
                params![playlist.name, playlist.auto_query],
            )?;
            tx.last_insert_rowid()
        };

        let common_prefix = if playlist.id.0 > 0 {
            let mut existing = Vec::new();
            {
                let mut q = tx.prepare_cached(
                    "SELECT track_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position",
                )?;
                let rows = q.query_map(params![id], |r| Ok(TrackId(r.get(0)?)))?;
                for r in rows {
                    existing.push(r?);
                }
            }
            existing
                .iter()
                .zip(playlist.tracks.iter())
                .take_while(|(a, b)| a == b)
                .count()
        } else {
            0
        };

        let same_items = playlist.id.0 > 0 && {
            let existing_count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM playlist_items WHERE playlist_id = ?1",
                params![id],
                |r| r.get(0),
            )?;
            common_prefix == playlist.tracks.len() && existing_count as usize == common_prefix
        };

        if !same_items {
            tx.execute(
                "DELETE FROM playlist_items WHERE playlist_id = ?1 AND position >= ?2",
                params![id, common_prefix as i64],
            )?;
            if common_prefix < playlist.tracks.len() {
                let mut stmt = tx.prepare_cached(
                    "INSERT INTO playlist_items (playlist_id, position, track_id) VALUES (?1, ?2, ?3)",
                )?;
                for (offset, tid) in playlist.tracks[common_prefix..].iter().enumerate() {
                    let pos = common_prefix + offset;
                    stmt.execute(params![id, pos as i64, tid.0])?;
                }
            }
        }
        tx.commit()?;
        Ok(PlaylistId(id))
    }

    pub fn delete_playlist(&self, id: PlaylistId) -> Result<(), LibraryError> {
        let changed = self
            .conn
            .execute("DELETE FROM playlists WHERE id = ?1", params![id.0])?;
        if changed == 0 {
            tracing::warn!("delete_playlist matched 0 rows for playlist_id={}", id.0);
        }
        Ok(())
    }

    pub fn reorder_playlists(&mut self, ordered_ids: &[PlaylistId]) -> Result<(), LibraryError> {
        if ordered_ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt =
                tx.prepare_cached("UPDATE playlists SET tab_order = ?2 WHERE id = ?1")?;
            for (pos, pid) in ordered_ids.iter().enumerate() {
                if pid.0 <= 0 {
                    tracing::warn!("reorder_playlists skipping invalid playlist_id={}", pid.0);
                    continue;
                }
                if stmt.execute(params![pid.0, pos as i64])? == 0 {
                    tracing::warn!("reorder_playlists matched 0 rows for playlist_id={}", pid.0);
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
}

