use rb_core::Track;
use tracing::warn;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub timestamp_ms: Option<u64>,
    pub text: String,
}

pub fn parse_lyrics(raw: &str) -> (Vec<LyricLine>, bool) {
    let mut synced = Vec::new();
    let mut plain = Vec::new();

    for raw_line in raw.lines() {
        let mut rest = raw_line.trim();
        let mut stamps = Vec::new();
        while rest.starts_with('[')
            && let Some(end) = rest.find(']')
        {
            let tag = &rest[1..end];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                stamps.push(ms);
                rest = rest[end + 1..].trim_start();
            } else {
                // Metadata tag like [ar:...], [ti:...], skip bracket if timed line or stop
                rest = rest[end + 1..].trim_start();
                break;
            }
        }
        if stamps.is_empty() {
            plain.push(LyricLine {
                timestamp_ms: None,
                text: raw_line.trim_end().to_string(),
            });
        } else {
            for ts in stamps {
                synced.push(LyricLine {
                    timestamp_ms: Some(ts),
                    text: rest.to_string(),
                });
            }
        }
    }

    if !synced.is_empty() {
        synced.sort_by_key(|l| l.timestamp_ms.unwrap_or(0));
        (synced, true)
    } else {
        (plain, false)
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (min_s, sec_s) = tag.split_once(':')?;
    let mins: u64 = min_s.trim().parse().ok()?;
    let (sec_part, frac_ms) = if let Some((s, frac)) = sec_s.split_once('.') {
        let s_val: u64 = s.trim().parse().ok()?;
        let frac = frac.trim();
        let ms = match frac.len() {
            0 => 0,
            1 => frac.parse::<u64>().ok()? * 100,
            2 => frac.parse::<u64>().ok()? * 10,
            _ => {
                if !frac.is_ascii() {
                    return None;
                }
                frac[..3].parse::<u64>().ok()?
            }
        };
        (s_val, ms)
    } else {
        (sec_s.trim().parse::<u64>().ok()?, 0)
    };
    Some(mins * 60_000 + sec_part * 1000 + frac_ms)
}

pub fn load_lyrics_for_track(track: &Track) -> (Vec<LyricLine>, bool) {
    if !track.is_stream() {
        for ext in ["lrc", "LRC", "txt"] {
            let candidate = track.path.with_extension(ext);
            if candidate.is_file() {
                match std::fs::read(&candidate) {
                    Ok(bytes) => {
                        let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
                        match std::str::from_utf8(stripped) {
                            Ok(s) => return parse_lyrics(s),
                            Err(e) => {
                                warn!(
                                    "Lyrics file {} is not valid UTF-8 ({e}); skipping",
                                    candidate.display()
                                );
                            }
                        }
                    }
                    Err(e) => {
                        warn!("Failed to read lyrics file {}: {e}", candidate.display());
                    }
                }
            }
        }
    }
    if let Some(embedded) = track
        .tags
        .get_first("LYRICS")
        .or_else(|| track.tags.get_first("UNSYNCEDLYRICS"))
    {
        return parse_lyrics(embedded);
    }
    (Vec::new(), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synced_lrc_timestamps_and_multi_tags() {
        let raw = "[ti:Song]\n[00:12.50][01:02.00]Chorus line\n[00:05.125]Intro line\n";
        let (lines, synced) = parse_lyrics(raw);
        assert!(synced);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].timestamp_ms, Some(5125));
        assert_eq!(lines[0].text, "Intro line");
        assert_eq!(lines[1].timestamp_ms, Some(12_500));
        assert_eq!(lines[2].timestamp_ms, Some(62_000));
    }
}

