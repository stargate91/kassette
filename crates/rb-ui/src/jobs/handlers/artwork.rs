use crate::KassetteApp;
use crate::artwork_cache::ArtworkKey;
use crate::jobs::messages::{ArtworkJobMsg, LoadedSlotStatus};
use crate::jobs::spawn_cover_embed;
use crate::modals::properties::SlotUiStatus;
use eframe::egui;
use rb_library::cover_art::PictureSlot;
use std::sync::Arc;
use tracing::warn;

pub(super) fn handle(app: &mut KassetteApp, ctx: &egui::Context, msg: ArtworkJobMsg) {
    match msg {
        ArtworkJobMsg::ThumbDone {
            key,
            image,
            dominant_rgb,
        } => {
            app.artwork_cache.borrow_mut().on_thumb_loaded(
                ctx,
                Arc::clone(&key),
                image,
                dominant_rgb,
            );
            if let Some(tid) = app.playback.playing_track_id
                && let Some(t) = app.get_track(tid)
                && *key == ArtworkKey::for_track(t)
            {
                app.appearance.adaptive_accent_rgb = dominant_rgb;
            }
        }
        ArtworkJobMsg::FullDone { track_id, image } => {
            app.artwork_cache
                .borrow_mut()
                .on_full_loaded(ctx, track_id, image);
        }
        ArtworkJobMsg::BackdropLoaded {
            generation,
            image,
            ambient_image,
            accent_rgb,
            focus,
            error,
        } => {
            app.appearance
                .on_backdrop_loaded(ctx, generation, image, ambient_image, accent_rgb, focus);
            if let Some(msg) = error {
                warn!("{msg}");
                app.log(msg);
            }
        }
        ArtworkJobMsg::ArtistImageLoaded {
            key,
            image,
            ambient,
            focus,
        } => {
            app.artist_art.on_image_loaded(ctx, key, image, ambient, focus);
        }
        ArtworkJobMsg::CompanionArtLoaded { album_dir, bundle } => {
            app.artist_art.on_companion_loaded(album_dir, bundle);
        }
        ArtworkJobMsg::ArtistArtIndexReady { gen_id, index } => {
            let count = index.len();
            app.artist_art.on_index_ready(gen_id, index);
            app.appearance.backdrop.invalidate();
            if count > 0 {
                app.log(format!("Indexed artist artwork for {count} artist(s)."));
            }
            if !cfg!(test)
                && app.appearance.theme.auto_fetch_artist_art
                && app.artist_art.batch_status().is_none()
            {
                app.trigger_batch_fetch_missing_artist_art(true);
            }
        }
        ArtworkJobMsg::ArtistArtSaved {
            artist,
            saved_paths,
            errors,
        } => {
            let n = saved_paths.len();
            if n > 0 {
                app.artist_art.on_saved_images(&artist, saved_paths);
                let neg_key = rb_library::artist_art::normalize_artist_key(&artist);
                if !neg_key.is_empty() {
                    app.db.enqueue(crate::jobs::DbWriteMsg::ClearNegativeLookup {
                        kind: "artist_art".into(),
                        cache_key: neg_key,
                    });
                }
                app.appearance.backdrop.invalidate();
                app.caches.hero_banner = None;
                app.log(format!("Saved {n} artist image(s) for '{artist}'."));
            }
            for err in errors {
                warn!("Artist image save failed for '{artist}': {err}");
                app.log(format!("Artist image save failed: {err}"));
            }
        }
        ArtworkJobMsg::ArtistArtFetched {
            artist,
            saved_paths,
            error,
            auto,
        } => {
            let count = saved_paths.len();
            app.artist_art.finish_fetch(&artist, saved_paths);
            let neg_key = rb_library::artist_art::normalize_artist_key(&artist);
            if count > 0 {
                if !neg_key.is_empty() {
                    app.db.enqueue(crate::jobs::DbWriteMsg::ClearNegativeLookup {
                        kind: "artist_art".into(),
                        cache_key: neg_key,
                    });
                }
                app.appearance.backdrop.invalidate();
                app.caches.hero_banner = None;
                app.log(format!("Fetched and saved {count} artist image(s) for '{artist}'."));
            } else if let Some(err) = error {
                warn!("Artist image fetch failed for '{artist}': {err}");
                if !auto {
                    app.log(format!("Artist photo lookup failed for '{artist}': {err}"));
                }
            } else {
                if !neg_key.is_empty() {
                    let now_unix = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs() as i64);
                    app.db.enqueue(crate::jobs::DbWriteMsg::RecordNegativeLookup {
                        kind: "artist_art".into(),
                        cache_key: neg_key,
                        now_unix,
                    });
                }
                if !auto {
                    app.log(format!("No online artist photo found for '{artist}'."));
                }
            }
        }
        ArtworkJobMsg::ArtistArtBatchProgress {
            gen_id,
            artist,
            saved_paths,
            record_negative,
            done,
            total,
        } => {
            let n = saved_paths.len();
            let got_one = app
                .artist_art
                .on_batch_progress(gen_id, &artist, saved_paths, done, total);
            let neg_key = rb_library::artist_art::normalize_artist_key(&artist);
            if got_one {
                if !neg_key.is_empty() {
                    app.db.enqueue(crate::jobs::DbWriteMsg::ClearNegativeLookup {
                        kind: "artist_art".into(),
                        cache_key: neg_key.clone(),
                    });
                }
                let matches_playing = app
                    .playback
                    .playing_track_id
                    .and_then(|tid| app.get_track(tid))
                    .is_some_and(|t| {
                        rb_library::artist_art::artist_art_candidates(t)
                            .into_iter()
                            .any(|c| rb_library::artist_art::normalize_artist_key(&c) == neg_key)
                    });
                if matches_playing {
                    app.appearance.backdrop.invalidate();
                }
                app.caches.hero_banner = None;
                app.log(format!(
                    "[{done}/{total}] Fetched {n} artist photo(s) for '{artist}'."
                ));
            } else if record_negative && !neg_key.is_empty() {
                app.artist_art.catalog.mark_auto_attempted(&artist);
                let now_unix = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64);
                app.db.enqueue(crate::jobs::DbWriteMsg::RecordNegativeLookup {
                    kind: "artist_art".into(),
                    cache_key: neg_key,
                    now_unix,
                });
            }
        }
        ArtworkJobMsg::ArtistArtBatchDone {
            gen_id,
            done,
            saved,
            cancelled,
        } => {
            if app.artist_art.on_batch_done(gen_id) {
                if cancelled {
                    app.log(format!(
                        "Artist photo batch fetch stopped ({saved} saved out of {done} checked)."
                    ));
                } else {
                    app.log(format!(
                        "Artist photo batch fetch complete: {saved} saved ({done} checked)."
                    ));
                }
            }
        }
        ArtworkJobMsg::AccentIconsReady {
            accent,
            rgba_64,
            rgba_32,
        } => {
            if app.appearance.pending_icon_accent == Some(accent) {
                app.appearance.pending_icon_accent = None;
            }
            if accent == app.resolved_effective_accent() {
                app.appearance.window_icon_accent = Some(accent);
                app.tray.set_accent_rgba(accent, rgba_32);
                ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(Arc::new(
                    egui::IconData {
                        rgba: rgba_64,
                        width: 64,
                        height: 64,
                    },
                ))));
            }
        }
        ArtworkJobMsg::CoverBytesPicked {
            tracks,
            slot,
            img_bytes,
        } => {
            if !tracks.is_empty() {
                app.active_bg_jobs += 1;
                app.log(format!(
                    "Embedding {slot:?} artwork into {} file(s)...",
                    tracks.len()
                ));
                spawn_cover_embed(tracks, slot, img_bytes, app.bg_tx.clone());
            }
        }
        ArtworkJobMsg::CoverEmbedded {
            track_ids,
            slot,
            errors,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            let count = track_ids.len();
            if slot == PictureSlot::FrontCover {
                for tid in track_ids {
                    if let Some(t) = app.get_track(tid) {
                        app.artwork_cache.borrow_mut().invalidate_track(t);
                    }
                }
            }
            app.modals.properties_artwork.invalidate();
            let total_err = errors.len();
            app.log(format!(
                "Embedded {slot:?} artwork into {count} file(s) ({total_err} error(s)).",
            ));
            for e in errors.into_iter().take(5) {
                app.log(format!("  [Artwork] {e}"));
            }
            if total_err > 5 {
                app.log(format!("  [Artwork] ...and {} more error(s) (see log file)", total_err - 5));
            }
        }
        ArtworkJobMsg::PictureSlotRemoved {
            track_ids,
            slot,
            removed_count,
            errors,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            if slot == PictureSlot::FrontCover {
                for tid in track_ids {
                    if let Some(t) = app.get_track(tid) {
                        app.artwork_cache.borrow_mut().invalidate_track(t);
                    }
                }
            }
            app.modals.properties_artwork.invalidate();
            let total_err = errors.len();
            app.log(format!(
                "Removed {slot:?} artwork from {removed_count} file(s) ({total_err} error(s)).",
            ));
            for e in errors.into_iter().take(5) {
                app.log(format!("  [Artwork] {e}"));
            }
            if total_err > 5 {
                app.log(format!("  [Artwork] ...and {} more error(s) (see log file)", total_err - 5));
            }
        }
        ArtworkJobMsg::PropertiesArtworkLoaded { gen_id, slots } => {
            if app.modals.properties_artwork.gen_id != gen_id {
                return;
            }
            app.modals.properties_artwork.loading = false;
            for entry in slots {
                let ui_status = match entry.status {
                    LoadedSlotStatus::Absent => SlotUiStatus::Absent,
                    LoadedSlotStatus::Multiple { file_count } => {
                        SlotUiStatus::Multiple { file_count }
                    }
                    LoadedSlotStatus::Present {
                        thumbnail,
                        width,
                        height,
                        byte_len,
                        format_label,
                        is_embedded,
                    } => {
                        let texture =
                            (thumbnail.resolution()[0] > 0 && thumbnail.resolution()[1] > 0)
                                .then(|| {
                            ctx.load_texture(
                                format!("props_art_{gen_id}_{:?}", entry.slot),
                                thumbnail,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                        SlotUiStatus::Present {
                            texture,
                            width,
                            height,
                            byte_len,
                            format_label,
                            is_embedded,
                        }
                    }
                };
                *app.modals.properties_artwork.slot_mut(entry.slot) = ui_status;
            }
        }
    }
}

