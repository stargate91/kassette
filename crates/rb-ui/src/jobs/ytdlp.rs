use super::runtime::send_bg;
use super::{BgJobMsg, DbWriter, YtdlpJobMsg};
use crate::color_utils::extract_dominant_accent;
use crossbeam_channel::Sender;
use eframe::egui::ColorImage;
use rb_core::{Track, TrackId};
use rb_services::ytdlp::{
    YtdlpConfig, fetch_thumbnail_bytes, fetch_ytdlp_metadata, resolve_ytdlp_streams,
    save_ytdlp_clip_to_folder_cancellable,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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

fn fetch_entries_with_thumbs(
    cfg: &YtdlpConfig,
    url: &str,
) -> (
    Result<Vec<rb_services::ytdlp::YtdlpTrackEntry>, String>,
    Vec<Option<(ColorImage, Option<[u8; 3]>)>>,
) {
    let res = fetch_ytdlp_metadata(cfg, url);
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
    (res, thumbs)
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
        let (res, thumbs) = fetch_entries_with_thumbs(&cfg, &url);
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
pub(crate) fn spawn_ytdlp_metadata_batch(
    cfg: YtdlpConfig,
    urls: Vec<String>,
    action: crate::modals::OpenLocationAction,
    download_dir: Option<PathBuf>,
    target_playlist_idx: Option<Option<usize>>,
    insert_at: Option<usize>,
    cancel: Arc<AtomicBool>,
    progress: Arc<super::TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker(
        "rb-ytdlp-meta-batch",
        tx,
        BgJobMsg::TrackedJobError,
        move |tx| {
            let total = urls.len().max(1);
            let pg = progress.start(3, "YouTube", "Preparing...");
            let mut all_entries = Vec::new();
            let mut all_thumbs = Vec::new();
            let mut failed = Vec::new();

            for (idx, url) in urls.into_iter().enumerate() {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                pg.update(
                    format!("({}/{}) {}", idx + 1, total, url),
                    Some(idx as f32 / total as f32),
                    Some(format!("{}/{}", idx + 1, total)),
                );
                let (res, mut thumbs) = fetch_entries_with_thumbs(&cfg, &url);
                match res {
                    Ok(entries) => {
                        thumbs.resize_with(entries.len(), || None);
                        all_entries.extend(entries);
                        all_thumbs.extend(thumbs);
                    }
                    Err(err) => {
                        failed.push((url, err));
                    }
                }
            }

            send_bg(
                tx,
                YtdlpJobMsg::BatchMetadataLoaded {
                    entries: all_entries,
                    thumbnails: all_thumbs,
                    failed,
                    action,
                    download_dir,
                    target_playlist_idx,
                    insert_at,
                },
            );
        },
    );
}

pub(crate) fn spawn_ytdlp_resolve_streams(
    cfg: YtdlpConfig,
    mpv_available: bool,
    track_id: TrackId,
    gen_id: u64,
    url: String,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker("rb-ytdlp-stream", tx, BgJobMsg::Error, move |tx| {
        let result = resolve_ytdlp_streams(&cfg, &url, mpv_available);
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_save_youtube_clips(
    cfg: YtdlpConfig,
    mpv_available: bool,
    db_writer: DbWriter,
    tracks: Vec<Track>,
    dest_dir: PathBuf,
    in_library: bool,
    cancel: Arc<AtomicBool>,
    progress: Arc<super::TaskProgressTracker>,
    tx: Sender<BgJobMsg>,
) {
    super::runtime::spawn_worker(
        "rb-ytdlp-save",
        tx,
        BgJobMsg::TrackedJobError,
        move |tx| {
            let total = tracks.len().max(1);
            let track_ids: Vec<TrackId> = tracks.iter().map(|t| t.id).collect();
            let pg = progress.start(4, "Downloading", "Preparing...");
            let mut saved_count = 0_usize;
            let mut errors = Vec::new();
            for (idx, mut track) in tracks.into_iter().enumerate() {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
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
                match save_ytdlp_clip_to_folder_cancellable(
                    &cfg,
                    mpv_available,
                    &url,
                    &dest_dir,
                    &artist,
                    &title,
                    Some(&cancel),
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
                        if rb_services::ytdlp::is_youtube_url(&url) {
                            track.tags.set_single("YOUTUBE_URL", &url);
                        }
                        if !rb_library::metadata::is_video_file(&saved_path)
                            && let Err(e) =
                                rb_library::metadata::write_track_tags(&saved_path, &track.tags)
                        {
                            tracing::warn!(
                                "Could not embed metadata tags into downloaded audio {}: {e}",
                                saved_path.display()
                            );
                        }
                        match std::fs::metadata(&saved_path) {
                            Ok(meta) => {
                                track.file_size = meta.len();
                                match meta.modified() {
                                    Ok(modified) => {
                                        if let Ok(dur) =
                                            modified.duration_since(std::time::UNIX_EPOCH)
                                        {
                                            track.modified_unix_secs = dur.as_secs() as i64;
                                        }
                                    }
                                    Err(e) => {
                                        tracing::warn!(
                                            "Failed reading modified timestamp for saved clip {}: {e}",
                                            saved_path.display()
                                        );
                                    }
                                }
                            }
                            Err(e) => {
                                tracing::warn!(
                                    "Failed reading file metadata for saved clip {}: {e}",
                                    saved_path.display()
                                );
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
                            let msg = format!(
                                "DB update failed for {}: {e}",
                                track.path.display()
                            );
                            tracing::error!("{msg}");
                            errors.push(msg);
                            continue;
                        }
                        saved_count += 1;
                        send_bg(tx, YtdlpJobMsg::ClipSaved { track });
                    }
                    Err(e) => {
                        let msg = format!("{title}: {e}");
                        tracing::warn!("Failed saving YouTube clip {msg}");
                        errors.push(msg);
                    }
                }
            }
            send_bg(
                tx,
                YtdlpJobMsg::ClipsDownloadDone {
                    track_ids,
                    saved_count,
                    errors,
                },
            );
        },
    );
}
