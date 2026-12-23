use super::{BgJobMsg, MediaJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rb_core::{Track, TrackId};
use rb_library::LibraryDb;
use rb_services::lyrics;
use rb_services::lyrics_fetch;
use std::path::PathBuf;
use tracing::warn;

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
        move |err| {
            MediaJobMsg::LyricsFetched {
                track_id: tid,
                result: Err(err),
            }
            .into()
        },
        move |tx| {
            let result = lyrics_fetch::fetch_lyrics_lrclib(&artist, &title, &album, dur_secs);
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
                MediaJobMsg::LyricsFetched {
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
        let (mut lines, mut is_synced) = lyrics::load_lyrics_for_track(&track);
        if lines.is_empty() {
            match LibraryDb::open(&db_path) {
                Ok(db) => match db.load_lyrics_cache(tid) {
                    Ok(Some(cached)) => {
                        (lines, is_synced) = lyrics::parse_lyrics(&cached);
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
            MediaJobMsg::LocalLyricsLoaded {
                track_id: tid,
                lines,
                is_synced,
            },
        );
    });
}

