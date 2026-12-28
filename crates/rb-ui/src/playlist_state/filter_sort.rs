use crate::library_catalog::{track_matches_album_filter_with_buf, track_matches_track_artist};
use crate::column_spec::ColumnSpec;
use crate::facets_state::FacetState;
use crate::library_catalog::LibraryCatalog;
use rayon::prelude::*;
use rb_core::{Playlist, PlaylistId, Track, TrackId};
use rb_titlefmt::{QueryExpr, TitleFormat};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct PlaylistQueryCache {
    pub(super) stale_autoplaylists: HashSet<PlaylistId>,
    cached_search_query: Option<(String, Option<QueryExpr>)>,
    last_search_error: Option<String>,
    cached_autoplaylist_queries: HashMap<PlaylistId, (String, Option<QueryExpr>)>,
}

impl PlaylistQueryCache {
    pub(super) fn mark_all_stale(&mut self, playlists: &[Playlist]) {
        for pl in playlists {
            if pl.auto_query.is_some() {
                self.stale_autoplaylists.insert(pl.id);
            }
        }
    }

    pub(super) fn is_stale(&self, id: PlaylistId) -> bool {
        self.stale_autoplaylists.contains(&id)
    }

    pub(super) fn refresh_all(
        &mut self,
        playlists: &mut [Playlist],
        active_idx: usize,
        catalog: &LibraryCatalog,
    ) {
        self.stale_autoplaylists.clear();
        let mut scratch = String::with_capacity(64);
        for (idx, pl) in playlists.iter_mut().enumerate() {
            let Some(ref q) = pl.auto_query else {
                continue;
            };
            if idx == active_idx {
                if let Some(expr) = cached_autoplaylist_expr(
                    &mut self.cached_autoplaylist_queries,
                    pl.id,
                    &pl.name,
                    q,
                ) {
                    pl.tracks = catalog
                        .tracks
                        .iter()
                        .filter(|t| t.in_library && expr.matches_with_scratch(t, &mut scratch))
                        .map(|t| t.id)
                        .collect();
                }
            } else {
                self.stale_autoplaylists.insert(pl.id);
            }
        }
    }

    pub(super) fn ensure_fresh(
        &mut self,
        playlists: &mut [Playlist],
        pl_idx: usize,
        catalog: &LibraryCatalog,
    ) {
        let Some(pl) = playlists.get_mut(pl_idx) else {
            return;
        };
        if !self.stale_autoplaylists.remove(&pl.id) {
            return;
        }
        if let Some(ref q) = pl.auto_query
            && let Some(expr) = cached_autoplaylist_expr(
                &mut self.cached_autoplaylist_queries,
                pl.id,
                &pl.name,
                q,
            )
        {
            let mut scratch = String::with_capacity(64);
            pl.tracks = catalog
                .tracks
                .iter()
                .filter(|t| t.in_library && expr.matches_with_scratch(t, &mut scratch))
                .map(|t| t.id)
                .collect();
        }
    }

    pub(super) fn parse_search_query(&mut self, raw: &str) -> Result<Option<&QueryExpr>, String> {
        let cache_hit = self
            .cached_search_query
            .as_ref()
            .is_some_and(|(cached_raw, _)| cached_raw == raw);
        if !cache_hit {
            match QueryExpr::parse(raw) {
                Ok(q) => {
                    self.cached_search_query = Some((raw.to_string(), q));
                    self.last_search_error = None;
                }
                Err(e) => {
                    tracing::debug!("Invalid playlist filter query '{raw}': {e}");
                    let err_msg = e.to_string();
                    self.cached_search_query = Some((raw.to_string(), None));
                    self.last_search_error = Some(err_msg);
                }
            }
        }
        if let Some(ref err) = self.last_search_error {
            return Err(err.clone());
        }
        Ok(self
            .cached_search_query
            .as_ref()
            .and_then(|(_, expr)| expr.as_ref()))
    }
}

fn cached_autoplaylist_expr<'a>(
    cache: &'a mut HashMap<PlaylistId, (String, Option<QueryExpr>)>,
    pl_id: PlaylistId,
    pl_name: &str,
    query: &str,
) -> Option<&'a QueryExpr> {
    let needs_parse = !matches!(cache.get(&pl_id), Some((raw, _)) if raw == query);
    if needs_parse {
        let parsed = match QueryExpr::parse(query) {
            Ok(opt) => opt,
            Err(e) => {
                tracing::warn!("Invalid autoplaylist query '{}' for '{}': {e}", query, pl_name);
                None
            }
        };
        cache.insert(pl_id, (query.to_string(), parsed));
    }
    cache.get(&pl_id).and_then(|(_, expr)| expr.as_ref())
}

pub(super) struct TrackFilterCriteria<'a> {
    pub(super) node_filter_set: Option<&'a HashSet<TrackId>>,
    pub(super) facet_allow: Option<&'a HashSet<TrackId>>,
    pub(super) album_filter: Option<&'a (String, Option<String>)>,
    pub(super) by_track_artist: bool,
    pub(super) query: Option<&'a QueryExpr>,
}

impl TrackFilterCriteria<'_> {
    fn matches(&self, t: &Track, buf: &mut String) -> bool {
        if let Some(allow) = self.node_filter_set
            && !allow.contains(&t.id)
        {
            return false;
        }
        if let Some(allow) = self.facet_allow
            && !allow.contains(&t.id)
        {
            return false;
        }
        if let Some((art, alb_opt)) = self.album_filter {
            let matched = if self.by_track_artist && alb_opt.is_none() {
                track_matches_track_artist(t, art)
            } else {
                track_matches_album_filter_with_buf(t, art, alb_opt.as_deref(), buf)
            };
            if !matched {
                return false;
            }
        }
        if let Some(q) = self.query {
            return q.matches_with_scratch(t, buf);
        }
        true
    }
}

pub(super) fn filter_library_tracks(
    catalog: &LibraryCatalog,
    criteria: &TrackFilterCriteria<'_>,
) -> Vec<TrackId> {
    if catalog.tracks.len() >= 4000
        && (criteria.query.is_some() || criteria.album_filter.is_some())
    {
        catalog
            .tracks
            .par_iter()
            .filter_map(|t| {
                let mut buf = String::with_capacity(64);
                (t.in_library && criteria.matches(t, &mut buf)).then_some(t.id)
            })
            .collect()
    } else {
        let mut buf = String::with_capacity(64);
        catalog
            .tracks
            .iter()
            .filter(|t| t.in_library && criteria.matches(t, &mut buf))
            .map(|t| t.id)
            .collect()
    }
}

pub(super) fn filter_playlist_tracks(
    playlist_tracks: &[TrackId],
    catalog: &LibraryCatalog,
    criteria: &TrackFilterCriteria<'_>,
) -> Vec<TrackId> {
    let mut buf = String::with_capacity(64);
    playlist_tracks
        .iter()
        .copied()
        .filter(|tid| catalog.get(*tid).is_some_and(|t| criteria.matches(t, &mut buf)))
        .collect()
}

pub(super) fn sort_visible_track_ids(
    visible_track_ids: &[TrackId],
    col_nr: usize,
    asc: bool,
    catalog: &LibraryCatalog,
    columns: &[ColumnSpec],
    compiled_cols: &[Option<TitleFormat>],
) -> Option<Vec<TrackId>> {
    if col_nr == 0 {
        return None;
    }
    let is_rating_stars = columns
        .get(col_nr)
        .is_some_and(|c| c.pattern.trim().eq_ignore_ascii_case("%rating_stars%"));
    if is_rating_stars {
        let mut keyed: Vec<(TrackId, u8)> = visible_track_ids
            .iter()
            .filter_map(|&tid| catalog.get(tid).map(|t| (tid, t.effective_rating().unwrap_or(0))))
            .collect();
        keyed.sort_by(|a, b| {
            let ord = a.1.cmp(&b.1);
            if asc { ord } else { ord.reverse() }
        });
        return Some(keyed.into_iter().map(|(id, _)| id).collect());
    }
    let Some(Some(tf)) = compiled_cols.get(col_nr) else {
        return None;
    };
    let keyed: Vec<(TrackId, String)> = if visible_track_ids.len() >= 1500 {
        let tracks = &catalog.tracks;
        let track_index = &catalog.track_index;
        let mut pairs: Vec<(TrackId, String)> = visible_track_ids
            .par_iter()
            .filter_map(|&tid| {
                let &ti = track_index.get(&tid)?;
                let t = tracks.get(ti)?;
                let mut buf = String::with_capacity(48);
                tf.evaluate_into(t, &mut buf);
                let key = if buf.is_ascii() {
                    buf.make_ascii_lowercase();
                    buf
                } else {
                    buf.to_lowercase()
                };
                Some((tid, key))
            })
            .collect();
        pairs.par_sort_unstable_by(|a, b| {
            let ord = a.1.cmp(&b.1);
            if asc { ord } else { ord.reverse() }
        });
        pairs
    } else {
        let mut pairs: Vec<(TrackId, String)> = {
            let mut cell_cache = catalog.cell_cache.borrow_mut();
            let mut buf = String::with_capacity(48);
            visible_track_ids
                .iter()
                .filter_map(|&tid| {
                    let t = catalog.get(tid)?;
                    if let Some(cached) = cell_cache.get(&tid)
                        && let Some(col_spans) = cached.get(col_nr)
                    {
                        buf.clear();
                        for s in col_spans {
                            buf.push_str(&s.text);
                        }
                    } else {
                        tf.evaluate_into(t, &mut buf);
                    }
                    let key = if buf.is_ascii() {
                        buf.to_ascii_lowercase()
                    } else {
                        buf.to_lowercase()
                    };
                    Some((tid, key))
                })
                .collect()
        };
        pairs.sort_unstable_by(|a, b| {
            let ord = a.1.cmp(&b.1);
            if asc { ord } else { ord.reverse() }
        });
        pairs
    };
    Some(keyed.into_iter().map(|(id, _)| id).collect())
}

pub(super) fn has_active_facet_filter(facets: &FacetState) -> bool {
    facets.has_active_filter()
}

