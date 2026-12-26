use super::runtime::send_bg;
use super::{BgJobMsg, DbWriter, YtdlpJobMsg};
use crate::color_utils::extract_dominant_accent;
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use rb_core::{Track, TrackId};
use rb_services::ytdlp::{
    YtdlpConfig, cache_ytdlp_clip_with_progress, fetch_thumbnail_bytes, fetch_ytdlp_metadata,
    resolve_ytdlp_live_streams, resolve_ytdlp_streams, save_ytdlp_clip_to_folder_with_progress,
};
use std::path::PathBuf;
use std::sync::Arc;
use tracing::warn;

fn decode_ytdlp_thumbnail(bytes: &[u8], entry_url: &str) -> Option<(ColorImage, Option<[u8; 3]>)> {
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            let cimg = ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            let dom = extract_dominant_accent(&cimg);
            Some((cimg, dom))
        }
        Err(e) => {
            warn!("Failed decoding YouTube thumbnail for {entry_url}: {e}");
            None
        }
    }
}

pub(crate) fn spawn_ytdlp_metadata(
    cfg: YtdlpConfig,
    url: String,
    action: crate::modals::OpenLocationAction,
    download_dir: Option<PathBuf>,
    target_playlist_idx: Option<Option<usize>>,
    insert_at: Option<usize>,
    progress: Arc<super::TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker("rb-ytdlp-meta", tx, BgJobMsg::TrackedJobError, move |tx| {
        let _pg = progress.start(3, "YouTube", url.clone());
        let res = fetch_ytdlp_metadata(&cfg, &url);
        let thumbs: Vec<Option<(ColorImage, Option<[u8; 3]>)>> = match &res {
            Ok(entries) => entries
                .iter()
                .take(25)
                .map(|e| {
                    e.thumbnail_url
                        .as_deref()
                        .and_then(fetch_thumbnail_bytes)
                        .and_then(|bytes| decode_ytdlp_thumbnail(&bytes, &e.url))
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        send_bg(
            tx,
            YtdlpJobMsg::MetadataLoaded {
                url,
                result: res,
                thumbnails: thumbs,
                action,
                download_dir,
                target_playlist_idx,
                insert_at,
            },
        );
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_ytdlp_resolve_streams(
    cfg: YtdlpConfig,
    cache_dir: Option<PathBuf>,
    track_id: TrackId,
    gen_id: u64,
    url: String,
    duration_ms: u64,
    stream_only: bool,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker("rb-ytdlp-stream", tx, BgJobMsg::Error, move |tx| {
        let result = if stream_only {
            resolve_ytdlp_live_streams(&cfg, &url, cache_dir.as_deref())
        } else {
            resolve_ytdlp_streams(&cfg, &url, duration_ms, cache_dir.as_deref())
        };
        send_bg(
            tx,
            YtdlpJobMsg::StreamsResolved {
                track_id,
                gen_id,
                url,
                result,
            },
        );
    });
}

pub(crate) fn spawn_ytdlp_cache_clip(
    cfg: YtdlpConfig,
    cache_dir: PathBuf,
    url: String,
    video_id: String,
    display_title: String,
    progress: Arc<super::TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    let vid_err = video_id.clone();
    super::runtime::spawn_worker(
        "rb-ytdlp-cache",
        tx,
        move |err| YtdlpJobMsg::ClipCached {
            video_id: vid_err.clone(),
            result: Err(err),
        }
        .into(),
        move |tx| {
            let pg = progress.start(1, "Caching", display_title.clone());
            let result =
                cache_ytdlp_clip_with_progress(&cfg, &url, &cache_dir, &mut |frac, detail| {
                    let pct = frac.map(|f| format!("{:.0}%", f * 100.0)).or_else(|| {
                        (!detail.is_empty()).then(|| detail.to_string())
                    });
                    pg.update(display_title.clone(), frac, pct);
                });
            send_bg(
                tx,
                YtdlpJobMsg::ClipCached { video_id, result },
            );
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_save_youtube_clips(
    cfg: YtdlpConfig,
    cache_dir: PathBuf,
    db_writer: DbWriter,
    tracks: Vec<Track>,
    dest_dir: PathBuf,
    in_library: bool,
    play_track_id: Option<(TrackId, u64)>,
    progress: Arc<super::TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker(
        "rb-ytdlp-save",
        tx,
        BgJobMsg::TrackedJobError,
        move |tx| {
            let total = tracks.len().max(1);
            let pg = progress.start(4, "Downloading", "Preparing...");
            let mut saved_tracks = Vec::new();
            let mut errors = Vec::new();
            for (idx, mut track) in tracks.into_iter().enumerate() {
                let url = track.path.to_string_lossy().into_owned();
                let artist = rb_titlefmt::resolve_field("artist", &track).text;
                let title = rb_titlefmt::resolve_field("title", &track).text;
                let item_label = if total > 1 {
                    format!("({}/{}) {}", idx + 1, total, title)
                } else {
                    title.clone()
                };
                pg.update(
                    item_label.clone(),
                    Some(idx as f32 / total as f32),
                    None,
                );
                match save_ytdlp_clip_to_folder_with_progress(
                    &cfg,
                    Some(&cache_dir),
                    &url,
                    &dest_dir,
                    &artist,
                    &title,
                    &mut |sub_frac, detail| {
                        let overall = sub_frac.map(|f| (idx as f32 + f) / total as f32);
                        let badge = if !detail.is_empty() {
                            Some(detail.to_string())
                        } else {
                            sub_frac.map(|f| format!("{:.0}%", f * 100.0))
                        };
                        pg.update(item_label.clone(), overall, badge);
                    },
                ) {
                    Ok(saved_path) => {
                        if let Ok(meta) = std::fs::metadata(&saved_path) {
                            track.file_size = meta.len();
                            if let Ok(modified) = meta.modified()
                                && let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH)
                            {
                                track.modified_unix_secs = dur.as_secs() as i64;
                            }
                        }
                        if track.audio.codec.eq_ignore_ascii_case("YOUTUBE")
                            && let Some(ext) = saved_path.extension().and_then(|e| e.to_str())
                        {
                            track.audio.codec = ext.to_ascii_uppercase();
                        }
                        track.path = saved_path;
                        track.in_library = in_library;
                        let trk_clone = track.clone();
                        if let Err(e) =
                            db_writer.exec_sync(move |db| db.promote_saved_clip(&trk_clone))
                        {
                            errors.push(format!(
                                "DB update failed for {}: {e}",
                                track.path.display()
                            ));
                            continue;
                        }
                        saved_tracks.push(track);
                    }
                    Err(e) => errors.push(format!("{title}: {e}")),
                }
            }
            send_bg(
                tx,
                YtdlpJobMsg::ClipsSaved {
                    saved_tracks,
                    errors,
                    play_track_id,
                },
            );
        },
    );
}

