use crate::KassetteApp;
use crate::facets_state::FacetState;
use crate::library_catalog::LibraryCatalog;
use rb_core::{TrackId, format_duration_ms};
use std::collections::HashSet;

#[derive(Clone)]
pub(crate) struct HeroBannerCache {
    pub(crate) artist: String,
    pub(crate) album: Option<String>,
    pub(crate) metadata_rev: u64,
    pub(crate) visible_len: usize,
    pub(crate) album_count: usize,
    pub(crate) track_count: usize,
    pub(crate) total_ms: u64,
    pub(crate) total_plays: u64,
    pub(crate) sample_track_id: TrackId,
    pub(crate) meta_summary: String,
}

pub(super) fn resolve_facet_hero_target(facets: &FacetState) -> Option<(String, Option<String>)> {
    let mut artist_val: Option<String> = None;
    let mut album_val: Option<String> = None;
    for (idx, val_opt) in facets.selected.iter().enumerate() {
        let Some(val) = val_opt.as_deref() else {
            continue;
        };
        if val.starts_with('[') {
            return None;
        }
        let pat = facets.patterns.get(idx)?.trim().to_ascii_lowercase();
        if pat == "%artist%" || pat == "%album artist%" {
            if artist_val.is_some() {
                return None;
            }
            artist_val = Some(val.to_string());
        } else if pat == "%album%" {
            if album_val.is_some() {
                return None;
            }
            album_val = Some(val.to_string());
        } else {
            return None;
        }
    }
    match (artist_val, album_val) {
        (Some(art), Some(alb)) => Some((art, Some(alb))),
        (None, Some(alb)) => Some((String::new(), Some(alb))),
        (Some(art), None) => Some((art, None)),
        (None, None) => None,
    }
}

pub(super) fn build_hero_banner_cache(
    catalog: &LibraryCatalog,
    visible_track_ids: &[TrackId],
    filter_artist: &str,
    filter_album: Option<&str>,
) -> Option<HeroBannerCache> {
    let mut track_count = 0_usize;
    let mut total_ms = 0_u64;
    let mut total_plays = 0_u64;
    let mut albums: HashSet<String> = HashSet::new();
    let mut first_opt = None;
    for &id in visible_track_ids {
        if let Some(t) = catalog.get(id) {
            if first_opt.is_none() {
                first_opt = Some(t);
            }
            track_count += 1;
            total_ms = total_ms.saturating_add(t.effective_duration_ms());
            total_plays = total_plays.saturating_add(t.play_count as u64);
            let alb = t.tags.get_first("ALBUM").unwrap_or("").trim();
            if !alb.is_empty() {
                albums.insert(alb.to_ascii_lowercase());
            }
        }
    }
    let first = first_opt?;
    let album_count = albums.len().max(usize::from(track_count > 0));
    let year = first.tags.get_first("DATE").unwrap_or("").trim();
    let genre = first.tags.get_first("GENRE").unwrap_or("").trim();
    let sample_rate = first.audio.sample_rate;
    let codec = if first.audio.codec.trim().is_empty() {
        "PCM".to_string()
    } else {
        first.audio.codec.to_ascii_uppercase()
    };
    let mut meta_parts = Vec::new();
    if filter_album.is_some() && !filter_artist.trim().is_empty() {
        meta_parts.push(filter_artist.to_string());
    }
    if !year.is_empty() {
        meta_parts.push(year.to_string());
    }
    if !genre.is_empty() {
        meta_parts.push(genre.to_string());
    }
    meta_parts.push(format!("{codec} {sample_rate} Hz"));
    let count_s = track_count.to_string();
    let dur_s = format_duration_ms(total_ms);
    meta_parts.push(format!(
        "{} · {}",
        crate::i18n::tf("palette.tracks_count", &[("count", &count_s)]),
        dur_s,
    ));
    Some(HeroBannerCache {
        artist: filter_artist.to_string(),
        album: filter_album.map(str::to_string),
        metadata_rev: catalog.metadata_rev(),
        visible_len: visible_track_ids.len(),
        album_count,
        track_count,
        total_ms,
        total_plays,
        sample_track_id: first.id,
        meta_summary: meta_parts.join(" · "),
    })
}

pub(super) fn ensure_hero_banner_cache<'a>(
    app: &'a mut KassetteApp,
    filter_artist: &str,
    filter_album: Option<&str>,
) -> Option<&'a HeroBannerCache> {
    let rev = app.catalog.metadata_rev();
    let vis_len = app.playlist.visible_track_ids.len();
    let hit = app.caches.hero_banner.as_ref().is_some_and(|c| {
        c.metadata_rev == rev
            && c.visible_len == vis_len
            && c.artist == filter_artist
            && c.album.as_deref() == filter_album
    });
    if !hit {
        let built = build_hero_banner_cache(
            &app.catalog,
            &app.playlist.visible_track_ids,
            filter_artist,
            filter_album,
        )?;
        app.caches.hero_banner = Some(built);
    }
    app.caches.hero_banner.as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facets_state::default_facet_patterns;
    use crate::library_tree::tests::make_test_track;
    use std::path::PathBuf;

    #[test]
    fn build_hero_banner_cache_aggregates_counts_duration_and_meta_summary() {
        let mut t1 = make_test_track(1, "Burial", "Untrue");
        t1.audio.duration_ms = 120_000;
        t1.audio.sample_rate = 44_100;
        t1.audio.codec = "flac".into();
        t1.play_count = 3;
        t1.tags.set_single("DATE", "2007");
        t1.tags.set_single("GENRE", "Dubstep");

        let mut t2 = make_test_track(2, "Burial", "Kindred");
        t2.audio.duration_ms = 180_000;
        t2.play_count = 4;

        let catalog = LibraryCatalog::new(vec![t1, t2], vec![PathBuf::from("/music")]);
        let cache = build_hero_banner_cache(
            &catalog,
            &[TrackId(1), TrackId(2)],
            "Burial",
            Some("Untrue"),
        )
        .unwrap();

        assert_eq!(cache.track_count, 2);
        assert_eq!(cache.album_count, 2);
        assert_eq!(cache.total_ms, 300_000);
        assert_eq!(cache.total_plays, 7);
        assert_eq!(cache.sample_track_id, TrackId(1));
        assert!(cache.meta_summary.contains("Burial"));
        assert!(cache.meta_summary.contains("2007"));
        assert!(cache.meta_summary.contains("Dubstep"));
        assert!(cache.meta_summary.contains("FLAC 44100 Hz"));
    }

    #[test]
    fn resolve_facet_hero_target_detects_artist_and_album_selections() {
        let mut facets = FacetState::new(default_facet_patterns());
        facets.selected[1] = Some("Autechre".into());
        assert_eq!(
            resolve_facet_hero_target(&facets),
            Some(("Autechre".into(), None))
        );

        facets.selected[2] = Some("Confield".into());
        assert_eq!(
            resolve_facet_hero_target(&facets),
            Some(("Autechre".into(), Some("Confield".into())))
        );

        facets.selected[0] = Some("Electronic".into());
        assert_eq!(resolve_facet_hero_target(&facets), None);
    }
}

