use rb_core::{TagMap, Track};
use rb_titlefmt::{TitleFormat, strip_style_sentinels};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaseMode {
    TitleCase,
    SentenceCase,
    Upper,
    Lower,
}

impl CaseMode {
    pub const ALL: [Self; 4] = [Self::TitleCase, Self::SentenceCase, Self::Upper, Self::Lower];

    pub fn label(self) -> &'static str {
        match self {
            Self::TitleCase => "Title Case",
            Self::SentenceCase => "Sentence case",
            Self::Upper => "UPPERCASE",
            Self::Lower => "lowercase",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MasstagAction {
    GuessFromFilename {
        pattern: String,
    },
    FormatField {
        target: String,
        pattern: String,
    },
    CopyField {
        from: String,
        to: String,
    },
    ReplaceText {
        target: String,
        find: String,
        replace: String,
        case_sensitive: bool,
    },
    NormalizeCase {
        target: String,
        mode: CaseMode,
    },
    TrimWhitespace {
        target: Option<String>,
    },
    RemoveField {
        target: String,
    },
}

impl MasstagAction {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::GuessFromFilename { .. } => "Guess from Filename",
            Self::FormatField { .. } => "Format Field",
            Self::CopyField { .. } => "Copy Field",
            Self::ReplaceText { .. } => "Replace Text",
            Self::NormalizeCase { .. } => "Change Case",
            Self::TrimWhitespace { .. } => "Trim Whitespace",
            Self::RemoveField { .. } => "Remove Field",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MasstagScript {
    pub name: String,
    pub actions: Vec<MasstagAction>,
}

pub fn default_masstag_scripts() -> Vec<MasstagScript> {
    vec![
        MasstagScript {
            name: "Track # - Artist - Title (from filename)".into(),
            actions: vec![
                MasstagAction::GuessFromFilename {
                    pattern: "%tracknumber% - %artist% - %title%".into(),
                },
                MasstagAction::TrimWhitespace { target: None },
            ],
        },
        MasstagScript {
            name: "Underscores to Spaces + Trim".into(),
            actions: vec![
                MasstagAction::ReplaceText {
                    target: "TITLE".into(),
                    find: "_".into(),
                    replace: " ".into(),
                    case_sensitive: true,
                },
                MasstagAction::ReplaceText {
                    target: "ARTIST".into(),
                    find: "_".into(),
                    replace: " ".into(),
                    case_sensitive: true,
                },
                MasstagAction::TrimWhitespace { target: None },
            ],
        },
        MasstagScript {
            name: "Title Case (Artist & Title)".into(),
            actions: vec![
                MasstagAction::NormalizeCase {
                    target: "ARTIST".into(),
                    mode: CaseMode::TitleCase,
                },
                MasstagAction::NormalizeCase {
                    target: "TITLE".into(),
                    mode: CaseMode::TitleCase,
                },
                MasstagAction::TrimWhitespace { target: None },
            ],
        },
    ]
}

pub struct MasstagPreviewDiff {
    pub track_title: String,
    pub field: String,
    pub before: String,
    pub after: String,
}

enum PatPart<'a> {
    Field(&'a str),
    Lit(&'a str),
}

fn parse_guess_pattern(pattern: &str) -> Vec<PatPart<'_>> {
    let mut parts = Vec::new();
    let mut rest = pattern;
    while !rest.is_empty() {
        if let Some(start) = rest.find('%') {
            if start > 0 {
                parts.push(PatPart::Lit(&rest[..start]));
            }
            let after_open = &rest[start + 1..];
            if let Some(end) = after_open.find('%') {
                let field = after_open[..end].trim();
                if !field.is_empty() {
                    parts.push(PatPart::Field(field));
                }
                rest = &after_open[end + 1..];
            } else {
                parts.push(PatPart::Lit(&rest[start..]));
                break;
            }
        } else {
            parts.push(PatPart::Lit(rest));
            break;
        }
    }
    parts
}

fn normalize_guess_subject(path: &Path, pattern: &str) -> Option<String> {
    let slash_count = pattern.chars().filter(|&c| c == '/' || c == '\\').count();
    let stem = path.file_stem()?.to_str()?;
    if slash_count == 0 {
        return Some(stem.to_string());
    }
    let mut dirs: Vec<&str> = path
        .parent()
        .map(|p| {
            p.components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect()
        })
        .unwrap_or_default();
    if dirs.len() < slash_count {
        return None;
    }
    let start = dirs.len() - slash_count;
    dirs.drain(..start);
    let mut out = dirs.join("/");
    out.push('/');
    out.push_str(stem);
    Some(out)
}

fn guess_fields_from_path(path: &Path, pattern: &str) -> Vec<(String, String)> {
    let norm_pat = pattern.replace('\\', "/");
    let Some(subject) = normalize_guess_subject(path, &norm_pat) else {
        return Vec::new();
    };
    let parts = parse_guess_pattern(&norm_pat);
    if !parts.iter().any(|p| matches!(p, PatPart::Field(_))) {
        return Vec::new();
    }

    let mut cur = subject.as_str();
    let mut pending_field: Option<&str> = None;
    let mut captures = Vec::new();

    for part in parts {
        match part {
            PatPart::Field(f) => pending_field = Some(f),
            PatPart::Lit(lit) => {
                if let Some(f) = pending_field.take() {
                    let Some(pos) = cur.find(lit) else {
                        return Vec::new();
                    };
                    captures.push((TagMap::normalize_key(f), cur[..pos].trim().to_string()));
                    cur = &cur[pos + lit.len()..];
                } else {
                    let Some(stripped) = cur.strip_prefix(lit) else {
                        return Vec::new();
                    };
                    cur = stripped;
                }
            }
        }
    }
    if let Some(f) = pending_field {
        captures.push((TagMap::normalize_key(f), cur.trim().to_string()));
    }
    captures
}

fn transform_case(input: &str, mode: CaseMode) -> String {
    match mode {
        CaseMode::Upper => input.to_uppercase(),
        CaseMode::Lower => input.to_lowercase(),
        CaseMode::SentenceCase => {
            let mut out = String::with_capacity(input.len());
            let mut first = true;
            for ch in input.chars() {
                if first && ch.is_alphabetic() {
                    for u in ch.to_uppercase() {
                        out.push(u);
                    }
                    first = false;
                } else {
                    for l in ch.to_lowercase() {
                        out.push(l);
                    }
                }
            }
            out
        }
        CaseMode::TitleCase => {
            let mut out = String::with_capacity(input.len());
            let mut cap_next = true;
            for ch in input.chars() {
                if ch.is_whitespace() || matches!(ch, '-' | '/' | '(' | '[') {
                    out.push(ch);
                    cap_next = true;
                } else if cap_next {
                    for u in ch.to_uppercase() {
                        out.push(u);
                    }
                    cap_next = false;
                } else {
                    for l in ch.to_lowercase() {
                        out.push(l);
                    }
                }
            }
            out
        }
    }
}

fn replace_case_insensitive(haystack: &str, find: &str, replace: &str) -> String {
    if find.is_empty() {
        return haystack.to_string();
    }
    let h_lower = haystack.to_lowercase();
    let f_lower = find.to_lowercase();
    if h_lower.len() != haystack.len() || f_lower.len() != find.len() {
        return haystack.replace(find, replace);
    }
    let mut out = String::with_capacity(haystack.len());
    let mut last = 0_usize;
    while let Some(rel) = h_lower[last..].find(&f_lower) {
        let abs = last + rel;
        out.push_str(&haystack[last..abs]);
        out.push_str(replace);
        last = abs + find.len();
    }
    out.push_str(&haystack[last..]);
    out
}

fn set_tag_values(tags: &mut TagMap, key: &str, vals: Vec<String>) {
    tags.set_single(key, "");
    for v in vals {
        tags.add(key, v);
    }
}

/// Runs `script` against a clone of `track` and returns the modified `TagMap`.
pub fn apply_masstag_script(track: &Track, script: &MasstagScript) -> TagMap {
    let mut working = track.clone();

    for action in &script.actions {
        match action {
            MasstagAction::GuessFromFilename { pattern } => {
                for (k, v) in guess_fields_from_path(&working.path, pattern) {
                    if !v.is_empty() {
                        working.tags.set_single(k, v);
                    }
                }
            }
            MasstagAction::FormatField { target, pattern } => {
                let key = TagMap::normalize_key(target);
                if !key.is_empty()
                    && let Ok(tf) = TitleFormat::compile(pattern)
                {
                    let val = strip_style_sentinels(&tf.evaluate(&working));
                    if val.trim().is_empty() {
                        working.tags.set_single(&key, "");
                    } else {
                        working.tags.set_single(key, val);
                    }
                }
            }
            MasstagAction::CopyField { from, to } => {
                let src = TagMap::normalize_key(from);
                let dst = TagMap::normalize_key(to);
                if !src.is_empty() && !dst.is_empty() {
                    let vals = working.tags.get_all(&src).to_vec();
                    set_tag_values(&mut working.tags, &dst, vals);
                }
            }
            MasstagAction::ReplaceText {
                target,
                find,
                replace,
                case_sensitive,
            } => {
                let key = TagMap::normalize_key(target);
                if !find.is_empty() && !key.is_empty() {
                    let updated: Vec<String> = working
                        .tags
                        .get_all(&key)
                        .iter()
                        .map(|v| {
                            if *case_sensitive {
                                v.replace(find, replace)
                            } else {
                                replace_case_insensitive(v, find, replace)
                            }
                        })
                        .filter(|v| !v.is_empty())
                        .collect();
                    set_tag_values(&mut working.tags, &key, updated);
                }
            }
            MasstagAction::NormalizeCase { target, mode } => {
                let key = TagMap::normalize_key(target);
                if !key.is_empty() {
                    let updated: Vec<String> = working
                        .tags
                        .get_all(&key)
                        .iter()
                        .map(|v| transform_case(v, *mode))
                        .collect();
                    if !updated.is_empty() {
                        set_tag_values(&mut working.tags, &key, updated);
                    }
                }
            }
            MasstagAction::TrimWhitespace { target } => {
                let keys: Vec<String> = match target {
                    Some(t) => {
                        let k = TagMap::normalize_key(t);
                        if k.is_empty() { Vec::new() } else { vec![k] }
                    }
                    None => working.tags.iter().map(|(k, _)| k.to_string()).collect(),
                };
                for k in keys {
                    let trimmed: Vec<String> = working
                        .tags
                        .get_all(&k)
                        .iter()
                        .map(|v| v.split_whitespace().collect::<Vec<_>>().join(" "))
                        .filter(|v| !v.is_empty())
                        .collect();
                    set_tag_values(&mut working.tags, &k, trimmed);
                }
            }
            MasstagAction::RemoveField { target } => {
                let key = TagMap::normalize_key(target);
                if !key.is_empty() {
                    working.tags.set_single(&key, "");
                }
            }
        }
    }

    working.tags
}

/// Computes `(field, before, after)` diffs across `tracks` for live preview before saving.
pub fn preview_masstag_diff(tracks: &[Track], script: &MasstagScript) -> Vec<MasstagPreviewDiff> {
    let mut diffs = Vec::new();
    for t in tracks {
        let new_tags = apply_masstag_script(t, script);
        let mut all_keys = BTreeSet::new();
        for (k, _) in t.tags.iter() {
            all_keys.insert(k.to_string());
        }
        for (k, _) in new_tags.iter() {
            all_keys.insert(k.to_string());
        }
        let title = t
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Track")
            .to_string();

        for key in all_keys {
            let before = t.tags.joined(&key, "; ").unwrap_or_default();
            let after = new_tags.joined(&key, "; ").unwrap_or_default();
            if before != after {
                diffs.push(MasstagPreviewDiff {
                    track_title: title.clone(),
                    field: key,
                    before,
                    after,
                });
            }
        }
    }
    diffs
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TrackId};
    use std::path::PathBuf;

    fn mk_track(path: &str) -> Track {
        Track {
            id: TrackId(1),
            path: PathBuf::from(path),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags: TagMap::new(),
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn guess_values_pipeline_and_cleanup_produce_expected_tags_and_diff() {
        let mut t = mk_track("E:/Music/Noisia/Split The Atom/03 - Noisia - Shellshock_WEB.flac");
        t.tags.set_single("COMMENT", "  old   note  ");

        let script = MasstagScript {
            name: "Test".into(),
            actions: vec![
                MasstagAction::GuessFromFilename {
                    pattern: "%album artist%/%album%/%tracknumber% - %artist% - %title%".into(),
                },
                MasstagAction::ReplaceText {
                    target: "TITLE".into(),
                    find: "_web".into(),
                    replace: "".into(),
                    case_sensitive: false,
                },
                MasstagAction::NormalizeCase {
                    target: "TITLE".into(),
                    mode: CaseMode::TitleCase,
                },
                MasstagAction::TrimWhitespace { target: None },
            ],
        };

        let out = apply_masstag_script(&t, &script);
        assert_eq!(out.get_first("ALBUM ARTIST"), Some("Noisia"));
        assert_eq!(out.get_first("ALBUM"), Some("Split The Atom"));
        assert_eq!(out.get_first("TRACKNUMBER"), Some("03"));
        assert_eq!(out.get_first("ARTIST"), Some("Noisia"));
        assert_eq!(out.get_first("TITLE"), Some("Shellshock"));
        assert_eq!(out.get_first("COMMENT"), Some("old note"));

        let diffs = preview_masstag_diff(&[t], &script);
        assert!(diffs.iter().any(|d| d.field == "TITLE" && d.after == "Shellshock"));
        assert!(diffs.iter().any(|d| d.field == "COMMENT" && d.after == "old note"));
    }
}
