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
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-mb-apply", tx, BgJobMsg::TrackedJobError, move |tx| {
        let mut updated_tracks = Vec::new();
        let mut errors = Vec::new();
        let mut db_opt = match LibraryDb::open(&db_path) {
            Ok(db) => Some(db),
            Err(e) => {
                error!("MusicBrainz apply failed to open library DB: {e}");
                errors.push(format!("DB open error: {e}"));
                None
            }
        };
        for (idx, t) in tracks.iter_mut().enumerate() {
            if t.subsong_index.is_some() || t.is_stream() {
                continue;
            }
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
            if let Some(ref mut db) = db_opt
                && let Err(e) = db.upsert_single_track(t)
            {
                errors.push(format!("DB {}: {e}", t.path.display()));
            }
            updated_tracks.push(t.clone());
        }
        send_bg(
            tx,
            BgJobMsg::MbApplyDone {
                updated_tracks,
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

