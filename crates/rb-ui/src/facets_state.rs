use crate::RustbarApp;
use crate::library_tree::{push_unique_ci, resolve_library_artists};
use rb_core::{TagMap, Track, TrackId};
use rb_titlefmt::TitleFormat;
use std::collections::{BTreeMap, HashSet};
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
        }
    }

    pub(crate) fn has_active_filter(&self) -> bool {
        self.selected.iter().any(Option::is_some)
    }

    pub(crate) fn recompile(&mut self) {
        self.compiled = compile_facet_patterns(&self.patterns);
        self.selected.resize(self.patterns.len(), None);
        self.cached_cols.resize(self.patterns.len(), Vec::new());
    }

    pub(crate) fn matches_track(&self, track: &Track, up_to_col: usize) -> bool {
        for col in 0..up_to_col.min(self.selected.len()) {
            if let Some(ref target) = self.selected[col]
                && let Some(Some(tf)) = self.compiled.get(col)
            {
                let pat = self.patterns.get(col).map(String::as_str).unwrap_or("");
                if !eval_facet_values(pat, tf, track)
                    .iter()
                    .any(|val| val == target)
                {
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

pub(crate) fn eval_facet_value(tf: &TitleFormat, track: &Track) -> String {
    let raw = tf.evaluate(track);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "[Unknown]".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn eval_facet_values(pattern: &str, tf: &TitleFormat, track: &Track) -> Vec<String> {
    let pat_norm = pattern.trim().to_ascii_lowercase();
    match pat_norm.as_str() {
        "%artist%" => {
            let mut out = Vec::new();
            for v in track.tags.get_all("ARTIST") {
                for part in TagMap::split_multi_value(v) {
                    push_unique_ci(&mut out, &part);
                }
            }
            if out.is_empty() {
                vec![eval_facet_value(tf, track)]
            } else {
                out
            }
        }
        "%album artist%" | "%albumartist%" => resolve_library_artists(track),
        "%genre%" => {
            let mut out = Vec::new();
            for v in track.tags.get_all("GENRE") {
                for part in TagMap::split_multi_value(v) {
                    push_unique_ci(&mut out, &part);
                }
            }
            if out.is_empty() {
                vec!["[Unknown]".to_string()]
            } else {
                out
            }
        }
        _ => vec![eval_facet_value(tf, track)],
    }
}

impl RustbarApp {
    pub(crate) fn invalidate_facets(&mut self) {
        self.facets_dirty = true;
    }

    pub(crate) fn ensure_facets(&mut self) {
        if self.facets_dirty {
            self.rebuild_facets();
        }
    }

    pub(crate) fn rebuild_facets(&mut self) {
        self.facets_dirty = false;
        let col_count = self.facets.patterns.len();
        if self.facets.compiled.len() != col_count
            || self.facets.selected.len() != col_count
            || self.facets.cached_cols.len() != col_count
        {
            self.facets.recompile();
        }
        let mut pool: Vec<&Track> = self.tracks.iter().filter(|t| t.in_library).collect();
        for col in 0..col_count {
            let Some(Some(tf)) = self.facets.compiled.get(col) else {
                self.facets.cached_cols[col].clear();
                continue;
            };
            let pat = self.facets.patterns.get(col).map(String::as_str).unwrap_or("");
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            if let Some(target) = self.facets.selected.get(col).and_then(|s| s.as_ref()) {
                pool.retain(|&t| {
                    let mut matched = false;
                    for val in eval_facet_values(pat, tf, t) {
                        if &val == target {
                            matched = true;
                        }
                        *counts.entry(val).or_insert(0) += 1;
                    }
                    matched
                });
            } else {
                for &t in &pool {
                    for val in eval_facet_values(pat, tf, t) {
                        *counts.entry(val).or_insert(0) += 1;
                    }
                }
            }
            self.facets.cached_cols[col] = counts.into_iter().collect();
        }
        self.facets.matching_ids = if self.facets.has_active_filter() {
            Some(pool.into_iter().map(|t| t.id).collect())
        } else {
            None
        };
    }
}

