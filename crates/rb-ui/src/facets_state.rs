use crate::KassetteApp;
use crate::jobs::spawn_rebuild_facets;
use crate::library_catalog::{push_unique_ci, resolve_library_artists};
use rb_core::{TagMap, Track, TrackId};
use rb_titlefmt::TitleFormat;
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use tracing::warn;

pub(crate) fn default_facet_patterns() -> Vec<String> {
    vec![
        "%genre%".into(),
        "%album artist%".into(),
        "%album%".into(),
    ]
}

pub(crate) struct FacetState {
    pub(crate) patterns: Vec<String>,
    pub(crate) compiled: Vec<Option<TitleFormat>>,
    pub(crate) selected: Vec<Option<String>>,
    pub(crate) cached_cols: Vec<Vec<(String, usize)>>,
    pub(crate) matching_ids: Option<HashSet<TrackId>>,
    pub(crate) facets_gen: u64,
    pub(crate) building: bool,
}

impl FacetState {
    pub(crate) fn new(patterns: Vec<String>) -> Self {
        let len = patterns.len();
        let compiled = compile_facet_patterns(&patterns);
        Self {
            patterns,
            compiled,
            selected: vec![None; len],
            cached_cols: vec![Vec::new(); len],
            matching_ids: None,
            facets_gen: 1,
            building: false,
        }
    }

    pub(crate) fn has_active_filter(&self) -> bool {
        self.selected.iter().any(Option::is_some)
    }

    pub(crate) fn on_ready(
        &mut self,
        gen_id: u64,
        cols: Vec<Vec<(String, usize)>>,
        matching_ids: Option<HashSet<TrackId>>,
    ) -> bool {
        if gen_id != self.facets_gen {
            return false;
        }
        self.cached_cols = cols;
        self.matching_ids = matching_ids;
        self.building = false;
        true
    }

    pub(crate) fn recompile(&mut self) {
        self.compiled = compile_facet_patterns(&self.patterns);
        self.selected.resize(self.patterns.len(), None);
        self.cached_cols.resize(self.patterns.len(), Vec::new());
    }

    pub(crate) fn matches_track(&self, track: &Track, up_to_col: usize) -> bool {
        let mut vals = Vec::with_capacity(4);
        let mut scratch = String::with_capacity(64);
        for col in 0..up_to_col.min(self.selected.len()) {
            if let Some(ref target) = self.selected[col]
                && let Some(Some(tf)) = self.compiled.get(col)
            {
                let pat = self.patterns.get(col).map(String::as_str).unwrap_or("");
                eval_facet_values_into(pat, tf, track, &mut vals, &mut scratch);
                if !vals.iter().any(|val| val == target) {
                    return false;
                }
            }
        }
        true
    }
}

fn compile_facet_patterns(patterns: &[String]) -> Vec<Option<TitleFormat>> {
    patterns
        .iter()
        .map(|p| match TitleFormat::compile(p) {
            Ok(tf) => Some(tf),
            Err(e) => {
                warn!("Invalid facet TitleFormat pattern '{p}': {e}");
                None
            }
        })
        .collect()
}

fn eval_facet_value_into(tf: &TitleFormat, track: &Track, scratch: &mut String) -> String {
    tf.evaluate_into(track, scratch);
    let trimmed = scratch.trim();
    if trimmed.is_empty() {
        "[Unknown]".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn eval_facet_values_into(
    pattern: &str,
    tf: &TitleFormat,
    track: &Track,
    out: &mut Vec<String>,
    scratch: &mut String,
) {
    out.clear();
    let trimmed = pattern.trim();
    if trimmed.eq_ignore_ascii_case("%artist%") {
        for v in track.tags.get_all("ARTIST") {
            for part in TagMap::split_multi_value_iter(v) {
                push_unique_ci(out, part);
            }
        }
        if out.is_empty() {
            out.push(eval_facet_value_into(tf, track, scratch));
        }
    } else if trimmed.eq_ignore_ascii_case("%album artist%")
        || trimmed.eq_ignore_ascii_case("%albumartist%")
    {
        *out = resolve_library_artists(track);
    } else if trimmed.eq_ignore_ascii_case("%genre%") {
        for v in track.tags.get_all("GENRE") {
            for part in TagMap::split_multi_value_iter(v) {
                push_unique_ci(out, part);
            }
        }
        if out.is_empty() {
            out.push("[Unknown]".to_string());
        }
    } else {
        out.push(eval_facet_value_into(tf, track, scratch));
    }
}

pub(crate) type FacetColumnEntries = Vec<(String, usize)>;
pub(crate) type FacetBuildResult = (Vec<FacetColumnEntries>, Option<HashSet<TrackId>>);

pub(crate) fn compute_facets(
    tracks: &[impl Borrow<Track>],
    patterns: &[String],
    compiled: &[Option<TitleFormat>],
    selected: &[Option<String>],
) -> FacetBuildResult {
    let col_count = patterns.len();
    let mut cached_cols = vec![Vec::new(); col_count];
    let mut pool: Vec<&Track> = tracks
        .iter()
        .map(Borrow::borrow)
        .filter(|t| t.in_library)
        .collect();
    let mut vals = Vec::with_capacity(4);
    let mut scratch = String::with_capacity(64);
    for (col, out_col) in cached_cols.iter_mut().enumerate() {
        let Some(Some(tf)) = compiled.get(col) else {
            continue;
        };
        let pat = patterns.get(col).map(String::as_str).unwrap_or("");
        let mut counts: HashMap<String, usize> = HashMap::new();
        if let Some(target) = selected.get(col).and_then(|s| s.as_ref()) {
            pool.retain(|&t| {
                let mut matched = false;
                eval_facet_values_into(pat, tf, t, &mut vals, &mut scratch);
                for val in vals.drain(..) {
                    if &val == target {
                        matched = true;
                    }
                    if let Some(cnt) = counts.get_mut(&val) {
                        *cnt += 1;
                    } else {
                        counts.insert(val, 1);
                    }
                }
                matched
            });
        } else {
            for &t in &pool {
                eval_facet_values_into(pat, tf, t, &mut vals, &mut scratch);
                for val in vals.drain(..) {
                    if let Some(cnt) = counts.get_mut(&val) {
                        *cnt += 1;
                    } else {
                        counts.insert(val, 1);
                    }
                }
            }
        }
        let mut entries: Vec<(String, usize)> = counts.into_iter().collect();
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        *out_col = entries;
    }
    let matching_ids = if selected.iter().any(Option::is_some) {
        Some(pool.into_iter().map(|t| t.id).collect())
    } else {
        None
    };
    (cached_cols, matching_ids)
}

pub(crate) fn compute_facets_for_patterns(
    tracks: &[impl Borrow<Track>],
    patterns: &[String],
    selected: &[Option<String>],
) -> FacetBuildResult {
    let compiled = compile_facet_patterns(patterns);
    compute_facets(tracks, patterns, &compiled, selected)
}

impl KassetteApp {
    pub(crate) fn invalidate_facets(&mut self) {
        self.catalog.cached_lib_snapshot = None;
        self.views.facets_dirty = true;
        self.facets.facets_gen = self.facets.facets_gen.wrapping_add(1);
        self.facets.building = false;
    }

    pub(crate) fn ensure_facets(&mut self) {
        if !self.views.facets_dirty || self.facets.building {
            return;
        }
        if self.catalog.tracks.len() <= 1500 {
            self.rebuild_facets();
        } else {
            self.facets.building = true;
            let lib_tracks = self.catalog.library_snapshot();
            spawn_rebuild_facets(
                self.facets.facets_gen,
                lib_tracks,
                self.facets.patterns.clone(),
                self.facets.selected.clone(),
                self.bg_tx.clone(),
            );
        }
    }

    pub(crate) fn trigger_facets_rebuild(&mut self) -> bool {
        if self.catalog.tracks.len() <= 1500 {
            self.rebuild_facets();
            true
        } else {
            if !self.facets.has_active_filter() {
                self.facets.matching_ids = None;
            }
            self.invalidate_facets();
            self.ensure_facets();
            false
        }
    }

    pub(crate) fn rebuild_facets(&mut self) {
        self.views.facets_dirty = false;
        self.facets.facets_gen = self.facets.facets_gen.wrapping_add(1);
        self.facets.building = false;
        let col_count = self.facets.patterns.len();
        if self.facets.compiled.len() != col_count
            || self.facets.selected.len() != col_count
            || self.facets.cached_cols.len() != col_count
        {
            self.facets.recompile();
        }
        let (cols, matching) = compute_facets(
            &self.catalog.tracks,
            &self.facets.patterns,
            &self.facets.compiled,
            &self.facets.selected,
        );
        self.facets.cached_cols = cols;
        self.facets.matching_ids = matching;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_tree::tests::make_test_track;

    #[test]
    fn compute_facets_sorts_counts_and_filters_matching_ids() {
        let mut t1 = make_test_track(1, "Burial", "Untrue");
        t1.tags.set_multi("GENRE", "Dubstep; Electronic");
        let mut t2 = make_test_track(2, "Autechre", "Amber");
        t2.tags.set_single("GENRE", "Electronic");

        let tracks = vec![t1, t2];
        let pats = default_facet_patterns();
        let (cols, matching) =
            compute_facets_for_patterns(&tracks, &pats, &[Some("Electronic".into()), None, None]);
        assert_eq!(
            cols[0],
            vec![("Dubstep".to_string(), 1), ("Electronic".to_string(), 2)]
        );
        assert_eq!(
            cols[1],
            vec![("Autechre".to_string(), 1), ("Burial".to_string(), 1)]
        );
        assert_eq!(
            matching,
            Some(HashSet::from([TrackId(1), TrackId(2)]))
        );
    }
}

