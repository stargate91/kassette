use rb_core::{Track, TrackId};
use serde::{Deserialize, Serialize};
use std::borrow::Borrow;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoDjConfig {
    pub enabled: bool,
    pub match_genre: bool,
    pub match_bpm: bool,
    pub bpm_tolerance_pct: f32,
    pub avoid_recent_count: usize,
    pub target_buffer_tracks: usize,
}

impl Default for AutoDjConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            match_genre: true,
            match_bpm: true,
            bpm_tolerance_pct: 8.0,
            avoid_recent_count: 25,
            target_buffer_tracks: 2,
        }
    }
}

fn genre_tokens(track: &Track) -> HashSet<String> {
    let mut tokens = HashSet::new();
    for key in ["GENRE", "STYLE"] {
        for raw in track.tags.get_all(key) {
            for part in raw.split([',', ';', '/']) {
                let clean = part.trim().to_ascii_lowercase();
                if !clean.is_empty() {
                    tokens.insert(clean);
                }
            }
        }
    }
    tokens
}

fn parse_bpm(track: &Track) -> Option<f32> {
    let raw = track.tags.get_first("BPM")?;
    let val: f32 = raw.trim().parse().ok()?;
    (val >= 35.0 && val <= 300.0).then_some(val)
}

/// Selects up to `limit` compatible library tracks matching the current seed track's genre and BPM.
pub fn pick_auto_dj_candidates<T: Borrow<Track>>(
    seed: Option<&Track>,
    catalog: &[T],
    recent_history: &[TrackId],
    excluded_ids: &HashSet<TrackId>,
    cfg: &AutoDjConfig,
    seed_salt: u64,
    should_skip: impl Fn(&Track) -> bool,
    limit: usize,
) -> Vec<TrackId> {
    if limit == 0 || catalog.is_empty() {
        return Vec::new();
    }

    let recent_start = recent_history.len().saturating_sub(cfg.avoid_recent_count);
    let recent_set: HashSet<TrackId> = recent_history[recent_start..].iter().copied().collect();

    let seed_id = seed.map(|t| t.id);
    let seed_artist = seed
        .and_then(|t| t.tags.get_first("ALBUM ARTIST").or_else(|| t.tags.get_first("ARTIST")))
        .map(|s| s.trim().to_ascii_lowercase());
    let seed_genres = seed.map(genre_tokens).unwrap_or_default();
    let seed_bpm = seed.and_then(parse_bpm);
    let tol_frac = (cfg.bpm_tolerance_pct.clamp(2.0, 30.0)) / 100.0;

    let mut scored: Vec<(f32, u64, TrackId)> = Vec::new();
    for entry in catalog {
        let t = entry.borrow();
        if t.is_stream()
            || Some(t.id) == seed_id
            || excluded_ids.contains(&t.id)
            || recent_set.contains(&t.id)
            || should_skip(t)
        {
            continue;
        }

        let mut score = 0.0_f32;
        if cfg.match_genre && !seed_genres.is_empty() {
            let cand_genres = genre_tokens(t);
            let overlap = cand_genres.intersection(&seed_genres).count();
            if overlap > 0 {
                score += 24.0 * overlap as f32;
            }
        }

        if cfg.match_bpm
            && let (Some(sb), Some(cb)) = (seed_bpm, parse_bpm(t))
        {
            let diff_direct = ((cb - sb).abs() / sb).min(1.0);
            let diff_double = ((cb - sb * 2.0).abs() / (sb * 2.0)).min(1.0);
            let diff_half = ((cb - sb * 0.5).abs() / (sb * 0.5)).min(1.0);
            let best_ratio = diff_direct.min(diff_double).min(diff_half);
            if best_ratio <= tol_frac {
                let weight = if diff_direct == best_ratio { 28.0 } else { 18.0 };
                score += weight * (1.0 - best_ratio / tol_frac.max(1e-3));
            }
        }

        let cand_artist = t
            .tags
            .get_first("ALBUM ARTIST")
            .or_else(|| t.tags.get_first("ARTIST"))
            .map(|s| s.trim().to_ascii_lowercase());
        if seed_artist.is_some() && seed_artist == cand_artist {
            score -= 8.0;
        }
        if let Some(r) = t.rating {
            score += r as f32 * 2.0;
        }

        let mix = (t.id.0 as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ seed_salt;
        // Micro tie-breaker in [0, 1.5) keeps equal-scoring candidates varied across runs.
        score += ((mix & 0xff) as f32 / 255.0) * 1.5;

        scored.push((score, mix, t.id));
    }

    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(limit).map(|(_, _, id)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap};
    use std::path::PathBuf;

    fn mk_track(id: i64, artist: &str, genre: &str, bpm: &str, rating: Option<u8>) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", artist);
        tags.set_single("TITLE", &format!("Track {id}"));
        tags.set_single("GENRE", genre);
        tags.set_single("BPM", bpm);
        Track {
            id: TrackId(id),
            path: PathBuf::from(format!("E:/Music/{id}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn prefers_genre_and_bpm_matched_non_recent_tracks() {
        let seed = mk_track(1, "Noisia", "Drum & Bass", "174", Some(5));
        let good_match = mk_track(2, "Mefjus", "Drum & Bass, Neurofunk", "172", Some(4));
        let double_bpm_match = mk_track(3, "Halftime Artist", "Drum & Bass", "87", None);
        let bad_genre = mk_track(4, "Pavarotti", "Opera", "70", Some(5));
        let recent_dnb = mk_track(5, "Camo & Krooked", "Drum & Bass", "174", Some(5));

        let catalog = vec![
            seed.clone(),
            bad_genre,
            good_match.clone(),
            double_bpm_match.clone(),
            recent_dnb.clone(),
        ];
        let cfg = AutoDjConfig::default();
        let picks = pick_auto_dj_candidates(
            Some(&seed),
            &catalog,
            &[recent_dnb.id],
            &HashSet::new(),
            &cfg,
            42,
            |_| false,
            2,
        );

        assert_eq!(picks.len(), 2);
        assert_eq!(picks[0], good_match.id);
        assert_eq!(picks[1], double_bpm_match.id);
    }
}

