use rb_core::{TagMap, Track};
use rb_titlefmt::TitleFormat;
use std::collections::HashMap;

/// Parses tags from a filename stem using a simple pattern like `%tracknumber% - %title%`
/// or `%artist% - %album% - %tracknumber% - %title%`.
pub fn guess_tags_from_filename(stem: &str, pattern: &str) -> Option<HashMap<String, String>> {
    // Split pattern into alternating literals and `%field%` placeholders.
    #[derive(Debug)]
    enum Part {
        Lit(String),
        Field(String),
    }

    let mut parts = Vec::new();
    let mut rest = pattern;
    while !rest.is_empty() {
        if let Some(start) = rest.find('%') {
            if start > 0 {
                parts.push(Part::Lit(rest[..start].to_string()));
            }
            let after = &rest[start + 1..];
            let end = after.find('%')?;
            let field = after[..end].trim().to_ascii_uppercase();
            if field.is_empty() {
                return None;
            }
            parts.push(Part::Field(field));
            rest = &after[end + 1..];
        } else {
            parts.push(Part::Lit(rest.to_string()));
            break;
        }
    }

    if parts.is_empty() {
        return None;
    }

    let mut out = HashMap::new();
    let mut cursor = stem;
    for (idx, part) in parts.iter().enumerate() {
        match part {
            Part::Lit(lit) => {
                cursor = cursor.strip_prefix(lit.as_str())?;
            }
            Part::Field(field) => {
                // Find the next literal delimiter (if any) in `cursor`
                let next_lit = parts.get(idx + 1).and_then(|p| match p {
                    Part::Lit(l) => Some(l.as_str()),
                    Part::Field(_) => None,
                });
                let val = if let Some(delim) = next_lit {
                    let pos = cursor.find(delim)?;
                    let v = cursor[..pos].trim().to_string();
                    cursor = &cursor[pos..];
                    v
                } else {
                    let v = cursor.trim().to_string();
                    cursor = "";
                    v
                };
                if !val.is_empty() && field != "_" && field != "DUMMY" {
                    out.insert(field.clone(), val);
                }
            }
        }
    }
    Some(out)
}

pub fn apply_guessed_tags(tags: &mut TagMap, guessed: &HashMap<String, String>) {
    for (k, v) in guessed {
        tags.set_multi(k, v);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseTransform {
    TitleCase,
    UpperCase,
    LowerCase,
}

impl CaseTransform {
    pub const ALL: [Self; 3] = [Self::TitleCase, Self::UpperCase, Self::LowerCase];

    pub fn label(self) -> &'static str {
        match self {
            Self::TitleCase => "Title Case",
            Self::UpperCase => "UPPERCASE",
            Self::LowerCase => "lowercase",
        }
    }
}

pub enum MasstaggerRule<'a> {
    GuessFromFilename {
        pattern: &'a str,
    },
    FormatFromValue {
        target_field: &'a str,
        titlefmt_pattern: &'a str,
    },
    AutoTrackNumber {
        reset_per_disc: bool,
        zero_pad: bool,
    },
    CaseConvert {
        field: &'a str,
        mode: CaseTransform,
    },
    SearchReplace {
        field: &'a str,
        find: &'a str,
        replace: &'a str,
        case_sensitive: bool,
    },
    SetFixedFields(&'a HashMap<String, String>),
}

fn to_title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at_word_start = true;
    for ch in s.chars() {
        if !ch.is_alphanumeric() && ch != '\'' {
            at_word_start = true;
            out.push(ch);
        } else if at_word_start {
            for up in ch.to_uppercase() {
                out.push(up);
            }
            at_word_start = false;
        } else {
            for lo in ch.to_lowercase() {
                out.push(lo);
            }
        }
    }
    out
}

fn replace_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let h_lower = haystack.to_lowercase();
    let n_lower = needle.to_lowercase();
    let mut out = String::with_capacity(haystack.len());
    let mut idx = 0;
    while let Some(pos) = h_lower[idx..].find(&n_lower) {
        let abs = idx + pos;
        if haystack.is_char_boundary(abs) && haystack.is_char_boundary(abs + n_lower.len()) {
            out.push_str(&haystack[idx..abs]);
            out.push_str(replacement);
            idx = abs + n_lower.len();
        } else {
            break;
        }
    }
    out.push_str(&haystack[idx..]);
    out
}

pub type MasstaggerBatch = Vec<(Track, HashMap<String, String>)>;

pub fn compute_masstagger_updates(
    tracks: &[Track],
    rule: &MasstaggerRule<'_>,
) -> Result<MasstaggerBatch, String> {
    let mut updates = Vec::new();
    match rule {
        MasstaggerRule::GuessFromFilename { pattern } => {
            for t in tracks {
                let stem = t.path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if let Some(guessed) = guess_tags_from_filename(stem, pattern)
                    && !guessed.is_empty()
                {
                    updates.push((t.clone(), guessed));
                }
            }
        }
        MasstaggerRule::FormatFromValue {
            target_field,
            titlefmt_pattern,
        } => {
            let field = TagMap::normalize_key(target_field.trim());
            if field.is_empty() {
                return Err("Target field cannot be empty.".into());
            }
            let tf = TitleFormat::compile(titlefmt_pattern)
                .map_err(|e| format!("Invalid TitleFormat pattern: {e}"))?;
            for t in tracks {
                let val = tf.evaluate(t);
                let cur = t.tags.get_first(&field).unwrap_or("");
                if val != cur {
                    let mut map = HashMap::new();
                    map.insert(field.clone(), val);
                    updates.push((t.clone(), map));
                }
            }
        }
        MasstaggerRule::AutoTrackNumber {
            reset_per_disc,
            zero_pad,
        } => {
            let mut disc_counters: HashMap<String, usize> = HashMap::new();
            let mut global_counter = 0_usize;
            for t in tracks {
                let num = if *reset_per_disc {
                    let disc_key = t
                        .tags
                        .get_first("DISCNUMBER")
                        .map(|s| s.split('/').next().unwrap_or(s).trim().to_string())
                        .unwrap_or_else(|| "1".to_string());
                    let c = disc_counters.entry(disc_key).or_insert(0);
                    *c += 1;
                    *c
                } else {
                    global_counter += 1;
                    global_counter
                };
                let formatted = if *zero_pad {
                    format!("{num:02}")
                } else {
                    num.to_string()
                };
                let mut map = HashMap::new();
                map.insert("TRACKNUMBER".to_string(), formatted);
                updates.push((t.clone(), map));
            }
        }
        MasstaggerRule::CaseConvert { field, mode } => {
            let key = TagMap::normalize_key(field.trim());
            if key.is_empty() {
                return Err("Field name cannot be empty.".into());
            }
            for t in tracks {
                if let Some(cur) = t.tags.get_first(&key) {
                    let next = match mode {
                        CaseTransform::TitleCase => to_title_case(cur),
                        CaseTransform::UpperCase => cur.to_uppercase(),
                        CaseTransform::LowerCase => cur.to_lowercase(),
                    };
                    if next != cur {
                        let mut map = HashMap::new();
                        map.insert(key.clone(), next);
                        updates.push((t.clone(), map));
                    }
                }
            }
        }
        MasstaggerRule::SearchReplace {
            field,
            find,
            replace,
            case_sensitive,
        } => {
            let key = TagMap::normalize_key(field.trim());
            if key.is_empty() || find.is_empty() {
                return Ok(updates);
            }
            for t in tracks {
                if let Some(cur) = t.tags.get_first(&key) {
                    let next = if *case_sensitive {
                        cur.replace(find, replace)
                    } else {
                        replace_case_insensitive(cur, find, replace)
                    };
                    if next != cur {
                        let mut map = HashMap::new();
                        map.insert(key.clone(), next);
                        updates.push((t.clone(), map));
                    }
                }
            }
        }
        MasstaggerRule::SetFixedFields(fixed) => {
            if !fixed.is_empty() {
                for t in tracks {
                    updates.push((t.clone(), (*fixed).clone()));
                }
            }
        }
    }
    Ok(updates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses_track_and_title_from_stem() {
        let parsed = guess_tags_from_filename("03 - Everything In Its Right Place", "%tracknumber% - %title%").unwrap();
        assert_eq!(parsed.get("TRACKNUMBER").map(String::as_str), Some("03"));
        assert_eq!(
            parsed.get("TITLE").map(String::as_str),
            Some("Everything In Its Right Place")
        );
    }

    #[test]
    fn guesses_artist_album_track_title() {
        let parsed = guess_tags_from_filename(
            "Radiohead - Kid A - 01 - Everything",
            "%artist% - %album% - %tracknumber% - %title%",
        )
        .unwrap();
        assert_eq!(parsed.get("ARTIST").map(String::as_str), Some("Radiohead"));
        assert_eq!(parsed.get("ALBUM").map(String::as_str), Some("Kid A"));
        assert_eq!(parsed.get("TRACKNUMBER").map(String::as_str), Some("01"));
        assert_eq!(parsed.get("TITLE").map(String::as_str), Some("Everything"));
    }

    #[test]
    fn masstagger_format_auto_number_case_and_replace_work() {
        use rb_core::{AudioProperties, ReplayGainInfo, TrackId};
        let make = |id: i64, disc: &str, artist: &str, title: &str| {
            let mut tags = TagMap::new();
            tags.set_single("DISCNUMBER", disc);
            tags.set_single("ARTIST", artist);
            tags.set_single("TITLE", title);
            Track {
                id: TrackId(id),
                path: std::path::PathBuf::from(format!("{id}.flac")),
                subsong_index: None,
                start_ms: None,
                end_ms: None,
                tags,
                audio: AudioProperties::default(),
                replay_gain: ReplayGainInfo::default(),
                file_size: 0,
                modified_unix_secs: 0,
                added_unix_secs: 0,
                last_played_unix_secs: None,
                play_count: 0,
                rating: None,
                in_library: true,
            }
        };
        let tracks = vec![
            make(1, "1", "boards of canada", "roygbiv (live)"),
            make(2, "2", "boards of canada", "aquarius"),
        ];

        let numbered = compute_masstagger_updates(
            &tracks,
            &MasstaggerRule::AutoTrackNumber {
                reset_per_disc: true,
                zero_pad: true,
            },
        )
        .unwrap();
        assert_eq!(numbered[0].1.get("TRACKNUMBER").map(String::as_str), Some("01"));
        assert_eq!(numbered[1].1.get("TRACKNUMBER").map(String::as_str), Some("01"));

        let formatted = compute_masstagger_updates(
            &tracks,
            &MasstaggerRule::FormatFromValue {
                target_field: "ALBUM ARTIST",
                titlefmt_pattern: "%artist%",
            },
        )
        .unwrap();
        assert_eq!(
            formatted[0].1.get("ALBUM ARTIST").map(String::as_str),
            Some("boards of canada")
        );

        let cased = compute_masstagger_updates(
            &tracks,
            &MasstaggerRule::CaseConvert {
                field: "ARTIST",
                mode: CaseTransform::TitleCase,
            },
        )
        .unwrap();
        assert_eq!(
            cased[0].1.get("ARTIST").map(String::as_str),
            Some("Boards Of Canada")
        );

        let replaced = compute_masstagger_updates(
            &tracks,
            &MasstaggerRule::SearchReplace {
                field: "TITLE",
                find: "(LIVE)",
                replace: "(Studio)",
                case_sensitive: false,
            },
        )
        .unwrap();
        assert_eq!(replaced.len(), 1);
        assert_eq!(
            replaced[0].1.get("TITLE").map(String::as_str),
            Some("roygbiv (Studio)")
        );
    }
}

