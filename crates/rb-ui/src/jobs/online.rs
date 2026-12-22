use super::BgJobMsg;
use super::runtime::{send_bg, spawn_worker};
use crate::musicbrainz::{MbReleaseCandidate, apply_release_to_track};
use crossbeam_channel::Sender;
use rb_core::{Track, TrackId};
use rb_library::LibraryDb;
use rb_library::artist_art::{save_artist_image_bytes, save_artist_image_file};
use rb_library::cover_art::embed_album_art;
use rb_library::metadata::write_track_tags;
use std::path::PathBuf;
use tracing::{error, warn};

pub(crate) fn spawn_lyrics_fetch(
    db_path: PathBuf,
    tid: TrackId,
    track: Track,
    tx: Sender<BgJobMsg>,
) {
    let artist = rb_titlefmt::resolve_field("artist", &track).text;
    let title = rb_titlefmt::resolve_field("title", &track).text;
    let album = rb_titlefmt::resolve_field("album", &track).text;
    let dur_secs = track.effective_duration_ms() / 1000;
    spawn_worker(
        "rb-lyrics-fetch",
        tx,
        move |err| BgJobMsg::LyricsFetched {
            track_id: tid,
            result: Err(err),
        },
        move |tx| {
            let result = crate::lyrics_fetch::fetch_lyrics_lrclib(&artist, &title, &album, dur_secs);
            if let Ok(Some(ref raw)) = result {
                match LibraryDb::open(&db_path) {
                    Ok(db) => {
                        if let Err(e) = db.save_lyrics_cache(tid, raw) {
                            warn!("Failed to cache lyrics in DB: {e}");
                        }
                    }
                    Err(e) => warn!("Failed to open library DB to cache lyrics: {e}"),
                }
                if !track.is_stream() {
                    let lrc_path = track.path.with_extension("lrc");
                    if !lrc_path.exists()
                        && let Err(e) = std::fs::write(&lrc_path, raw)
                    {
                        warn!("Failed to write {}: {e}", lrc_path.display());
                    }
                }
            }
            send_bg(
                tx,
                BgJobMsg::LyricsFetched {
                    track_id: tid,
                    result,
                },
            );
        },
    );
}

pub(crate) fn spawn_load_local_lyrics(db_path: PathBuf, track: Track, tx: Sender<BgJobMsg>) {
    let tid = track.id;
    spawn_worker("rb-local-lyrics", tx, BgJobMsg::Error, move |tx| {
        let (mut lines, mut is_synced) = crate::lyrics::load_lyrics_for_track(&track);
        if lines.is_empty() {
            match LibraryDb::open(&db_path) {
                Ok(db) => match db.load_lyrics_cache(tid) {
                    Ok(Some(cached)) => {
                        (lines, is_synced) = crate::lyrics::parse_lyrics(&cached);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        warn!("Failed to read cached lyrics for track {}: {e}", tid.0);
                    }
                },
                Err(e) => {
                    warn!("Failed to open library DB for lyrics lookup: {e}");
                }
            }
        }
        send_bg(
            tx,
            BgJobMsg::LocalLyricsLoaded {
                track_id: tid,
                lines,
                is_synced,
            },
        );
    });
}

pub(crate) fn spawn_radio_search(
    query: String,
    tag: String,
    countrycode: String,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker(
        "rb-radio-search",
        tx,
        |err| BgJobMsg::RadioSearchDone(Err(err)),
        move |tx| {
            let res = crate::radio::search_radio_stations(&query, &tag, &countrycode);
            send_bg(tx, BgJobMsg::RadioSearchDone(res));
        },
    );
}

pub(crate) fn spawn_mb_search(artist: String, album: String, tx: Sender<BgJobMsg>) {
    spawn_worker(
        "rb-mb-search",
        tx,
        |err| BgJobMsg::MbSearchDone(Err(err)),
        move |tx| {
            let res = crate::musicbrainz::search_releases(&artist, &album);
            send_bg(tx, BgJobMsg::MbSearchDone(res));
        },
    );
}

pub(crate) fn spawn_mb_detail(mbid: String, fetch_cover: bool, tx: Sender<BgJobMsg>) {
    spawn_worker(
        "rb-mb-detail",
        tx,
        |err| BgJobMsg::MbDetailDone(Err(err)),
        move |tx| {
            let res = crate::musicbrainz::fetch_release_details_and_cover(&mbid, fetch_cover);
            send_bg(tx, BgJobMsg::MbDetailDone(res));
        },
    );
}

pub(crate) fn spawn_mb_apply(
    db_path: PathBuf,
    mut tracks: Vec<Track>,
    release: MbReleaseCandidate,
    cover_bytes: Option<Vec<u8>>,
    link_only: bool,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-mb-apply", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut updated_tracks = Vec::new();
        let mut links_to_save: Vec<rb_library::TrackEntityLink> = Vec::new();
        let mut errors = Vec::new();
        let mut db_opt = match LibraryDb::open(&db_path) {
            Ok(db) => Some(db),
            Err(e) => {
                error!("MusicBrainz apply failed to open library DB: {e}");
                errors.push(format!("DB open error: {e}"));
                None
            }
        };
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let release_id = (!release.mbid.trim().is_empty()).then(|| release.mbid.trim().to_string());
        let release_artist_ids = (!release.artist_mbids.is_empty())
            .then(|| release.artist_mbids.join(";"));

        for (idx, t) in tracks.iter_mut().enumerate() {
            if t.subsong_index.is_some() || t.is_stream() {
                continue;
            }
            let mb_trk = release.tracks.get(idx);
            let rec_id = mb_trk.and_then(|mt| mt.recording_mbid.clone());
            let art_ids = mb_trk
                .filter(|mt| !mt.artist_mbids.is_empty())
                .map(|mt| mt.artist_mbids.join(";"))
                .or_else(|| release_artist_ids.clone());

            if !link_only {
                apply_release_to_track(t, &release, idx);
                if let Err(e) = write_track_tags(&t.path, &t.tags) {
                    errors.push(format!("{}: {e}", t.path.display()));
                    continue;
                }
                if let Some(ref cov) = cover_bytes
                    && let Err(e) = embed_album_art(&t.path, cov)
                {
                    errors.push(format!("cover {}: {e}", t.path.display()));
                }
                if let Some(ref mut db) = db_opt {
                    match db.upsert_single_track(t) {
                        Ok(db_id) => t.id = db_id,
                        Err(e) => errors.push(format!("DB {}: {e}", t.path.display())),
                    }
                }
                updated_tracks.push(t.clone());
            }

            if t.id.0 > 0
                && (rec_id.is_some() || release_id.is_some() || art_ids.is_some())
            {
                links_to_save.push(rb_library::TrackEntityLink {
                    track_id: t.id,
                    canonical_recording_id: rec_id,
                    canonical_artist_ids: art_ids,
                    canonical_release_id: release_id.clone(),
                    matched_by: if link_only {
                        rb_library::ENTITY_MATCH_MANUAL.into()
                    } else {
                        rb_library::ENTITY_MATCH_TAG_MBID.into()
                    },
                    verified_at_unix: now_unix,
                });
            }
        }

        let linked_count = if let Some(ref mut db) = db_opt
            && !links_to_save.is_empty()
        {
            match db.upsert_track_entity_links_batch(&links_to_save) {
                Ok(()) => links_to_save.len(),
                Err(e) => {
                    errors.push(format!("Entity link DB error: {e}"));
                    0
                }
            }
        } else {
            0
        };

        send_bg(
            tx,
            BgJobMsg::MbApplyDone {
                updated_tracks,
                linked_count,
                link_only,
                errors,
            },
        );
    });
}

pub(crate) fn spawn_acoustid_identify(
    db_path: PathBuf,
    cfg: crate::acoustid::AcoustIdConfig,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-acoustid", tx, BgJobMsg::TrackedJobError, move |tx| {
        let db = match LibraryDb::open(&db_path) {
            Ok(db) => db,
            Err(e) => {
                send_bg(
                    tx,
                    BgJobMsg::AcoustIdDone {
                        fingerprinted: 0,
                        linked: 0,
                        skipped: tracks.len(),
                        errors: vec![format!("DB open error: {e}")],
                    },
                );
                return;
            }
        };
        let existing_links = db.load_linked_track_ids().unwrap_or_default();
        let fpcalc_bin = cfg.resolve_fpcalc_binary();
        let api_key_opt = cfg.resolve_api_key();

        let mut fingerprinted = 0usize;
        let mut linked = 0usize;
        let mut skipped = 0usize;
        let mut errors = Vec::new();
        let mut missing_key_noted = false;

        let now_unix = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        };

        for t in tracks {
            if t.id.0 <= 0 || t.subsong_index.is_some() || t.is_stream() || existing_links.contains(&t.id) {
                skipped += 1;
                continue;
            }

            let (dur_secs, fp) = match db.load_track_fingerprint(t.id) {
                Ok(Some(cached_fp)) => ((t.effective_duration_ms() / 1000).max(1), cached_fp),
                Ok(None) | Err(_) => match crate::acoustid::run_fpcalc(&fpcalc_bin, &t.path) {
                    Ok((dur, fp)) => {
                        if let Err(e) = db.save_track_fingerprint(t.id, Some(&fp)) {
                            errors.push(format!("DB save fingerprint {}: {e}", t.path.display()));
                        } else {
                            fingerprinted += 1;
                        }
                        (dur, fp)
                    }
                    Err(crate::acoustid::FpcalcError::MissingBinary(msg)) => {
                        errors.push(msg);
                        break;
                    }
                    Err(crate::acoustid::FpcalcError::Failed(msg)) => {
                        errors.push(format!("{}: {msg}", t.path.display()));
                        continue;
                    }
                },
            };

            let Some(ref api_key) = api_key_opt else {
                if !missing_key_noted {
                    missing_key_noted = true;
                    errors.push(
                        "AcoustID client key not configured in Preferences -> Media Library; cached fingerprints locally only.".into(),
                    );
                }
                continue;
            };

            match crate::acoustid::lookup_acoustid(api_key, dur_secs, &fp) {
                Ok(Some(m)) => {
                    let link = rb_library::TrackEntityLink {
                        track_id: t.id,
                        canonical_recording_id: Some(m.recording_id),
                        canonical_artist_ids: (!m.artist_ids.is_empty())
                            .then(|| m.artist_ids.join(";")),
                        canonical_release_id: m.release_id,
                        matched_by: rb_library::ENTITY_MATCH_FINGERPRINT.into(),
                        verified_at_unix: now_unix(),
                    };
                    if let Err(e) = db.upsert_track_entity_link(&link) {
                        errors.push(format!("Entity link {}: {e}", t.path.display()));
                    } else {
                        linked += 1;
                    }
                }
                Ok(None) => skipped += 1,
                Err(e) => errors.push(format!("{} ({e})", t.path.display())),
            }
        }

        send_bg(
            tx,
            BgJobMsg::AcoustIdDone {
                fingerprinted,
                linked,
                skipped,
                errors,
            },
        );
    });
}

pub(crate) fn spawn_save_artist_images(
    root: PathBuf,
    artist: String,
    files: Vec<PathBuf>,
    tx: Sender<BgJobMsg>,
) {
    let err_artist = artist.clone();
    spawn_worker(
        "rb-artist-save",
        tx,
        move |err| BgJobMsg::ArtistArtSaved {
            artist: err_artist.clone(),
            saved_paths: Vec::new(),
            errors: vec![err],
        },
        move |tx| {
            let mut saved_paths = Vec::new();
            let mut errors = Vec::new();
            for src in files {
                match save_artist_image_file(&root, &artist, &src) {
                    Ok(dest) => saved_paths.push(dest),
                    Err(e) => errors.push(e),
                }
            }
            send_bg(
                tx,
                BgJobMsg::ArtistArtSaved {
                    artist,
                    saved_paths,
                    errors,
                },
            );
        },
    );
}

pub(crate) fn spawn_fetch_artist_art(
    root: PathBuf,
    artist: String,
    auto: bool,
    tx: Sender<BgJobMsg>,
) {
    let err_artist = artist.clone();
    spawn_worker(
        "rb-artist-fetch",
        tx,
        move |err| BgJobMsg::ArtistArtFetched {
            artist: err_artist.clone(),
            saved_path: None,
            error: Some(err),
            auto,
        },
        move |tx| {
            let (saved_path, error) = match crate::artist_fetch::fetch_artist_image(&artist) {
                Ok(Some(bytes)) => match save_artist_image_bytes(&root, &artist, &bytes) {
                    Ok(dest) => (Some(dest), None),
                    Err(e) => (None, Some(e)),
                },
                Ok(None) => (None, None),
                Err(e) => (None, Some(e)),
            };
            send_bg(
                tx,
                BgJobMsg::ArtistArtFetched {
                    artist,
                    saved_path,
                    error,
                    auto,
                },
            );
        },
    );
}

