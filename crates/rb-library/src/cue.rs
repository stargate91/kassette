use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
use std::path::{Path, PathBuf};
use tracing::warn;

const COMPANION_EXTENSIONS: &[&str] = &[
    "flac", "wv", "ape", "opus", "ogg", "mp3", "m4a", "wav", "aiff", "aif",
];

/// Resolves a CUE `FILE` path; if the exact path doesn't exist (common with `.wav` in `.cue` paired
/// with `.flac`/`.wv`/`.ape`), searches the same directory for a companion audio file with the same stem.
pub fn resolve_cue_audio_path(base_dir: &Path, file_ref: &str) -> PathBuf {
    let direct = base_dir.join(file_ref);
    if direct.is_file() {
        return direct;
    }
    if let Some(stem) = Path::new(file_ref).file_stem().and_then(|s| s.to_str()) {
        for ext in COMPANION_EXTENSIONS {
            let candidate = base_dir.join(format!("{stem}.{ext}"));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    // Also check matching `<cue_stem>.<ext>` if the internal FILE tag had a completely unrelated name
    direct
}

/// Decodes legacy single-byte Windows-1252 text when a `.cue` sheet is not valid UTF-8.
fn decode_windows_1252(bytes: &[u8]) -> String {
    const CP1252_80_9F: [char; 32] = [
        '\u{20AC}', '\u{FFFD}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
        '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{FFFD}', '\u{017D}', '\u{FFFD}',
        '\u{FFFD}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
        '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{FFFD}', '\u{017E}', '\u{0178}',
    ];
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => CP1252_80_9F[(b - 0x80) as usize],
            _ => b as char,
        })
        .collect()
}

/// Parses a `.cue` sheet into virtual sub-tracks pointing at the resolved audio file(s).
pub fn parse_cue_file(cue_path: &Path) -> std::io::Result<Vec<Track>> {
    let raw = std::fs::read(cue_path)?;
    let trimmed = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw);
    let owned;
    let text = match std::str::from_utf8(trimmed) {
        Ok(s) => s,
        Err(e) => {
            warn!(
                "CUE '{}' is not valid UTF-8 ({e}); decoding as Windows-1252",
                cue_path.display()
            );
            owned = decode_windows_1252(trimmed);
            &owned
        }
    };
    let mut tracks = parse_cue_str(text, cue_path)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let base_dir = cue_path.parent().unwrap_or_else(|| Path::new(""));
    let cue_stem = cue_path.file_stem().and_then(|s| s.to_str());
    for t in &mut tracks {
        if !t.path.is_file() {
            // Try companion matching the referenced filename stem, then matching the .cue stem itself.
            if let Some(fname) = t.path.file_name().and_then(|s| s.to_str()) {
                let resolved = resolve_cue_audio_path(base_dir, fname);
                if resolved.is_file() {
                    t.path = resolved;
                    continue;
                }
            }
            if let Some(stem) = cue_stem {
                for ext in COMPANION_EXTENSIONS {
                    let cand = base_dir.join(format!("{stem}.{ext}"));
                    if cand.is_file() {
                        t.path = cand;
                        break;
                    }
                }
            }
            if !t.path.is_file() {
                warn!(
                    "CUE '{}' references missing audio file '{}'",
                    cue_path.display(),
                    t.path.display()
                );
            }
        }
    }
    Ok(tracks)
}

pub fn parse_cue_str(text: &str, cue_path: &Path) -> Result<Vec<Track>, String> {
    let base_dir = cue_path.parent().unwrap_or_else(|| Path::new(""));
    let mut album_title: Option<String> = None;
    let mut album_artist: Option<String> = None;
    let mut album_date: Option<String> = None;
    let mut album_genre: Option<String> = None;
    let mut current_file: Option<PathBuf> = None;

    #[derive(Clone)]
    struct RawCueTrack {
        file: PathBuf,
        num: u32,
        title: Option<String>,
        performer: Option<String>,
        index01_ms: Option<u64>,
    }

    let mut entries: Vec<RawCueTrack> = Vec::new();
    let mut current: Option<RawCueTrack> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let (cmd, rest) = split_first_token(line);
        let cmd_upper = cmd.to_ascii_uppercase();

        match cmd_upper.as_str() {
            "REM" => {
                let (sub, val) = split_first_token(rest);
                match sub.to_ascii_uppercase().as_str() {
                    "DATE" => album_date = Some(unquote(val)),
                    "GENRE" => album_genre = Some(unquote(val)),
                    _ => {}
                }
            }
            "FILE" => {
                if let Some(t) = current.take() {
                    entries.push(t);
                }
                let fname = extract_quoted_or_first(rest);
                current_file = Some(resolve_cue_audio_path(base_dir, &fname));
            }
            "TRACK" => {
                if let Some(t) = current.take() {
                    entries.push(t);
                }
                let (num_str, kind) = split_first_token(rest);
                if kind.to_ascii_uppercase().contains("AUDIO") {
                    let num = num_str.parse::<u32>().map_err(|e| {
                        format!(
                            "Invalid TRACK number '{num_str}' in CUE '{}': {e}",
                            cue_path.display()
                        )
                    })?;
                    let f = current_file.as_ref().ok_or_else(|| {
                        format!(
                            "TRACK {num} appears before any FILE directive in CUE '{}'",
                            cue_path.display()
                        )
                    })?;
                    current = Some(RawCueTrack {
                        file: f.clone(),
                        num,
                        title: None,
                        performer: None,
                        index01_ms: None,
                    });
                }
            }
            "TITLE" => {
                let val = unquote(rest);
                if let Some(ref mut t) = current {
                    t.title = Some(val);
                } else {
                    album_title = Some(val);
                }
            }
            "PERFORMER" => {
                let val = unquote(rest);
                if let Some(ref mut t) = current {
                    t.performer = Some(val);
                } else {
                    album_artist = Some(val);
                }
            }
            "INDEX" => {
                let (idx_str, ts_str) = split_first_token(rest);
                if idx_str == "01"
                    && let Some(ref mut t) = current
                {
                    let ms = parse_cue_timestamp_ms(ts_str).ok_or_else(|| {
                        format!(
                            "Invalid INDEX 01 timestamp '{ts_str}' for track {} in CUE '{}'",
                            t.num,
                            cue_path.display()
                        )
                    })?;
                    t.index01_ms = Some(ms);
                }
            }
            _ => {}
        }
    }
    if let Some(t) = current.take() {
        entries.push(t);
    }

    if entries.is_empty() && !text.trim().is_empty() {
        warn!("CUE sheet '{}' yielded 0 audio tracks", cue_path.display());
    }

    let mut out = Vec::with_capacity(entries.len());
    for i in 0..entries.len() {
        let entry = &entries[i];
        let start_ms = entry.index01_ms.ok_or_else(|| {
            format!(
                "CUE '{}' track {} missing INDEX 01",
                cue_path.display(),
                entry.num
            )
        })?;
        let raw_next_ms = entries
            .get(i + 1)
            .filter(|next| next.file == entry.file)
            .and_then(|next| next.index01_ms);
        let end_ms = match raw_next_ms {
            Some(next_ms) if next_ms < start_ms => {
                warn!(
                    "CUE '{}' track {} has out-of-order/overlapping INDEX 01 ({start_ms} ms > next {next_ms} ms); clamping range",
                    cue_path.display(),
                    entry.num
                );
                Some(start_ms)
            }
            other => other,
        };

        let mut tags = TagMap::new();
        if let Some(ref t) = entry.title {
            tags.add("TITLE", t.as_str());
        }
        if let Some(p) = entry.performer.as_ref().or(album_artist.as_ref()) {
            tags.add("ARTIST", p.as_str());
        }
        if let Some(ref aa) = album_artist {
            tags.add("ALBUM ARTIST", aa.as_str());
        }
        if let Some(ref alb) = album_title {
            tags.add("ALBUM", alb.as_str());
        }
        if let Some(ref d) = album_date {
            tags.add("DATE", d.as_str());
        }
        if let Some(ref g) = album_genre {
            tags.add("GENRE", g.as_str());
        }
        tags.add("TRACKNUMBER", entry.num.to_string());

        out.push(Track {
            id: TrackId(0),
            path: entry.file.clone(),
            subsong_index: Some(entry.num),
            start_ms: Some(start_ms),
            end_ms,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: false,
        });
    }
    Ok(out)
}

/// Parses `MM:SS:FF` where `FF` is CD frames (75 frames = 1 second).
fn parse_cue_timestamp_ms(ts: &str) -> Option<u64> {
    let mut parts = ts.trim().split(':');
    let mins: u64 = parts.next()?.parse().ok()?;
    let secs: u64 = parts.next()?.parse().ok()?;
    let frames: u64 = parts.next()?.parse().ok()?;
    Some(mins * 60_000 + secs * 1_000 + (frames * 1_000) / 75)
}

fn split_first_token(s: &str) -> (&str, &str) {
    let s = s.trim();
    match s.find(char::is_whitespace) {
        Some(idx) => (&s[..idx], s[idx..].trim_start()),
        None => (s, ""),
    }
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn extract_quoted_or_first(s: &str) -> String {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('"')
        && let Some(end) = rest.find('"')
    {
        return rest[..end].to_string();
    }
    split_first_token(s).0.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cue_subtracks_with_timestamps() {
        let cue = r#"
REM GENRE Electronic
REM DATE 1998
PERFORMER "Boards of Canada"
TITLE "Music Has the Right to Children"
FILE "album.flac" WAVE
  TRACK 01 AUDIO
    TITLE "Wildlife Analysis"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "An Eagle in Your Mind"
    INDEX 01 01:15:00
"#;
        let tracks = parse_cue_str(cue, Path::new("/music/boc/album.cue")).unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].subsong_index, Some(1));
        assert_eq!(tracks[0].start_ms, Some(0));
        assert_eq!(tracks[0].end_ms, Some(75_000));
        assert_eq!(tracks[1].start_ms, Some(75_000));
        assert_eq!(tracks[1].end_ms, None);
        assert_eq!(tracks[1].tags.get_first("TITLE"), Some("An Eagle in Your Mind"));
    }

    #[test]
    fn resolves_wav_cue_reference_to_companion_flac() {
        let dir = std::env::temp_dir().join("kassette_cue_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let flac = dir.join("album.flac");
        std::fs::write(&flac, b"fLaC").unwrap();

        let resolved = resolve_cue_audio_path(&dir, "album.wav");
        assert_eq!(resolved, flac);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
