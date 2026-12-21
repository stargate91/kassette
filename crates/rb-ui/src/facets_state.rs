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
            for part in TagMap::split_multi_value(v) {
                push_unique_ci(out, &part);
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
            for part in TagMap::split_multi_value(v) {
                push_unique_ci(out, &part);
            }
        }
        if out.is_empty() {
            out.push("[Unknown]".to_string());
        }
    } else {
        out.push(eval_facet_value_into(tf, track, scratch));
    }
}

pub(crate) fn eval_facet_values(pattern: &str, tf: &TitleFormat, track: &Track) -> Vec<String> {
    let mut out = Vec::with_capacity(4);
    let mut scratch = String::with_capacity(64);
    eval_facet_values_into(pattern, tf, track, &mut out, &mut scratch);
    out
}

impl RustbarApp {
    pub(crate) fn invalidate_facets(&mut self) {
        self.catalog.invalidate_facets();
    }

    pub(crate) fn ensure_facets(&mut self) {
        if self.catalog.facets_dirty {
            self.rebuild_facets();
        }
    }

    pub(crate) fn rebuild_facets(&mut self) {
        self.catalog.facets_dirty = false;
        let col_count = self.facets.patterns.len();
        if self.facets.compiled.len() != col_count
            || self.facets.selected.len() != col_count
            || self.facets.cached_cols.len() != col_count
        {
            self.facets.recompile();
        }
        let mut pool: Vec<&Track> = self
            .catalog
            .tracks
            .iter()
            .map(AsRef::as_ref)
            .filter(|t| t.in_library)
            .collect();
        let mut vals = Vec::with_capacity(4);
        let mut scratch = String::with_capacity(64);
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
                    eval_facet_values_into(pat, tf, t, &mut vals, &mut scratch);
                    for val in vals.drain(..) {
                        if &val == target {
                            matched = true;
                        }
                        *counts.entry(val).or_insert(0) += 1;
                    }
                    matched
                });
            } else {
                for &t in &pool {
                    eval_facet_values_into(pat, tf, t, &mut vals, &mut scratch);
                    for val in vals.drain(..) {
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

