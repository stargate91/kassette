use crate::EvalValue;
use rb_core::{Track, format_duration_ms_into};
use std::fmt::Write;
use std::path::Path;

fn push_joined(vals: &[impl AsRef<str>], sep: &str, out: &mut String) {
    for (i, v) in vals.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        out.push_str(v.as_ref());
    }
}

/// Resolves a foobar2000 `%field%` reference into `out` and returns its truthiness.
pub fn resolve_field_into(name: &str, track: &Track, out: &mut String) -> bool {
    let trimmed = name.trim();
    let mut stack_buf = [0_u8; 64];
    if trimmed.is_ascii() && trimmed.len() <= stack_buf.len() {
        for (dst, &b) in stack_buf.iter_mut().zip(trimmed.as_bytes()) {
            *dst = b.to_ascii_lowercase();
        }
        let key = std::str::from_utf8(&stack_buf[..trimmed.len()]).expect("ascii");
        resolve_field_normalized_into(key, track, out)
    } else {
        let owned = trimmed.to_ascii_lowercase();
        resolve_field_normalized_into(&owned, track, out)
    }
}

/// Resolves a foobar2000 `%field%` reference against `Track`.
pub fn resolve_field(name: &str, track: &Track) -> EvalValue {
    let mut text = String::new();
    let present = resolve_field_into(name, track, &mut text);
    EvalValue { text, present }
}

fn resolve_field_normalized_into(key: &str, track: &Track, out: &mut String) -> bool {
    match key {
        "title" => {
            if let Some(v) = track.tags.get_first("TITLE") {
                out.push_str(v);
                true
            } else {
                if let Some(stem) = track.path.file_stem() {
                    out.push_str(&stem.to_string_lossy());
                } else {
                    out.push_str("Unknown");
                }
                false
            }
        }
        "artist" => {
            for tag_key in ["ARTIST", "ALBUM ARTIST", "ALBUMARTIST", "COMPOSER", "PERFORMER"] {
                let vals = track.tags.get_all(tag_key);
                if !vals.is_empty() {
                    push_joined(vals, ", ", out);
                    return true;
                }
            }
            out.push('?');
            false
        }
        "album artist" | "albumartist" => {
            for tag_key in ["ALBUM ARTIST", "ALBUMARTIST", "ARTIST"] {
                let vals = track.tags.get_all(tag_key);
                if !vals.is_empty() {
                    push_joined(vals, ", ", out);
                    return true;
                }
            }
            out.push('?');
            false
        }
        "track artist" => {
            let album_artist = track
                .tags
                .joined_cow("ALBUM ARTIST", ", ")
                .or_else(|| track.tags.joined_cow("ALBUMARTIST", ", "));
            let artist = track.tags.joined_cow("ARTIST", ", ");
            match (album_artist, artist) {
                (Some(aa), Some(a)) if !aa.eq_ignore_ascii_case(&a) => {
                    out.push_str(&a);
                    true
                }
                _ => false,
            }
        }
        "album" => match track.tags.get_first("ALBUM") {
            Some(v) => {
                out.push_str(v);
                true
            }
            None => false,
        },
        "date" | "year" => match track.tags.get_first("DATE").or_else(|| track.tags.get_first("YEAR")) {
            Some(v) => {
                out.push_str(v);
                true
            }
            None => false,
        },
        "tracknumber" | "track" => match track.tags.get_first("TRACKNUMBER") {
            Some(v) => {
                let base = v.split('/').next().unwrap_or(v).trim();
                if let Ok(n) = base.parse::<u32>() {
                    let _ = write!(out, "{n:02}");
                } else {
                    out.push_str(base);
                }
                true
            }
            None => false,
        },
        "discnumber" | "disc" => match track.tags.get_first("DISCNUMBER") {
            Some(v) => {
                out.push_str(v.split('/').next().unwrap_or(v).trim());
                true
            }
            None => false,
        },
        "length" => {
            let dur = track.effective_duration_ms();
            if dur > 0 {
                format_duration_ms_into(dur, out);
                true
            } else {
                false
            }
        }
        "length_seconds" => {
            let dur = track.effective_duration_ms();
            if dur > 0 {
                let _ = write!(out, "{}", dur / 1000);
                true
            } else {
                false
            }
        }
        "codec" => {
            if track.audio.codec.is_empty() {
                false
            } else {
                out.push_str(&track.audio.codec);
                true
            }
        }
        "bitrate" => match track.audio.bitrate_kbps {
            Some(b) => {
                let _ = write!(out, "{b}");
                true
            }
            None => false,
        },
        "samplerate" => {
            if track.audio.sample_rate > 0 {
                let _ = write!(out, "{}", track.audio.sample_rate);
                true
            } else {
                false
            }
        }
        "channels" => match track.audio.channels {
            1 => {
                out.push_str("mono");
                true
            }
            2 => {
                out.push_str("stereo");
                true
            }
            n if n > 0 => {
                let _ = write!(out, "{n}ch");
                true
            }
            _ => false,
        },
        "filename" => {
            let Some(stem) = track.path.file_stem() else {
                return false;
            };
            let s = stem.to_string_lossy();
            out.push_str(&s);
            !s.is_empty()
        }
        "filename_ext" => {
            let Some(name) = track.path.file_name() else {
                return false;
            };
            let s = name.to_string_lossy();
            out.push_str(&s);
            !s.is_empty()
        }
        "directoryname" => {
            let Some(dir) = track.path.parent().and_then(Path::file_name) else {
                return false;
            };
            let s = dir.to_string_lossy();
            out.push_str(&s);
            !s.is_empty()
        }
        "path" => {
            out.push_str(&track.path.to_string_lossy());
            true
        }
        "filesize" => {
            let _ = write!(out, "{}", track.file_size);
            true
        }
        "rating" => match track.effective_rating() {
            Some(r) => {
                let _ = write!(out, "{r}");
                true
            }
            None => false,
        },
        "play_count" => {
            let _ = write!(out, "{}", track.play_count);
            true
        }
        "added" => {
            if track.added_unix_secs > 0 {
                let _ = write!(out, "{}", track.added_unix_secs);
                true
            } else {
                false
            }
        }
        "last_played" => match track.last_played_unix_secs {
            Some(ts) if ts > 0 => {
                let _ = write!(out, "{ts}");
                true
            }
            _ => false,
        },
        "replaygain_track_gain" => match track.replay_gain.track_gain_db {
            Some(g) => {
                let _ = write!(out, "{g:+.2} dB");
                true
            }
            None => false,
        },
        "replaygain_album_gain" => match track.replay_gain.album_gain_db {
            Some(g) => {
                let _ = write!(out, "{g:+.2} dB");
                true
            }
            None => false,
        },
        _ => {
            let vals = track.tags.get_all(key);
            if vals.is_empty() {
                false
            } else {
                push_joined(vals, ", ", out);
                true
            }
        }
    }
}

