use crate::KassetteApp;
use crate::artwork_cache::ArtworkKey;
use crate::jobs::messages::ArtworkJobMsg;
use crate::jobs::spawn_cover_embed;
use eframe::egui;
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
                app.adaptive_accent_rgb = dominant_rgb;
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
            accent_rgb,
            error,
        } => {
            app.backdrop.on_loaded(ctx, generation, image, accent_rgb);
            let eff = app.resolved_effective_accent();
            app.last_effective_accent = eff;
            app.active_tokens = crate::theme::apply_theme(ctx, &app.theme, Some(eff));
            if let Some(msg) = error {
                warn!("{msg}");
                app.log(msg);
            }
        }
        ArtworkJobMsg::ArtistImageLoaded { key, image } => {
            app.artist_art.on_image_loaded(ctx, key, image);
        }
        ArtworkJobMsg::CompanionArtLoaded { album_dir, bundle } => {
            app.artist_art.on_companion_loaded(album_dir, bundle);
        }
        ArtworkJobMsg::ArtistArtIndexReady { gen_id, index } => {
            let count = index.len();
            app.artist_art.on_index_ready(gen_id, index);
            app.backdrop.invalidate();
            if count > 0 {
                app.log(format!("Indexed artist artwork for {count} artist(s)."));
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
                app.backdrop.invalidate();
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
            saved_path,
            error,
            auto,
        } => {
            let got_one = saved_path.is_some();
            app.artist_art.finish_fetch(&artist, saved_path);
            if got_one {
                app.backdrop.invalidate();
                app.caches.hero_banner = None;
                app.log(format!("Fetched and saved artist image for '{artist}'."));
            } else if let Some(err) = error {
                warn!("Artist image fetch failed for '{artist}': {err}");
                if !auto {
                    app.log(format!("Artist photo lookup failed for '{artist}': {err}"));
                }
            } else if !auto {
                app.log(format!("No online artist photo found for '{artist}'."));
            }
        }
        ArtworkJobMsg::ArtistArtBatchProgress {
            gen_id,
            artist,
            saved_path,
            done,
            total,
        } => {
            if app
                .artist_art
                .on_batch_progress(gen_id, &artist, saved_path, done, total)
            {
                app.backdrop.invalidate();
                app.caches.hero_banner = None;
                app.log(format!(
                    "[{done}/{total}] Fetched artist photo for '{artist}'."
                ));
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
            if app.pending_icon_accent == Some(accent) {
                app.pending_icon_accent = None;
            }
            if accent == app.resolved_effective_accent() {
                app.window_icon_accent = Some(accent);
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
        ArtworkJobMsg::CoverBytesPicked { tracks, img_bytes } => {
            if !tracks.is_empty() {
                app.active_bg_jobs += 1;
                app.log(format!("Embedding cover art into {} file(s)...", tracks.len()));
                spawn_cover_embed(tracks, img_bytes, app.bg_tx.clone());
            }
        }
        ArtworkJobMsg::CoverEmbedded { track_ids, errors } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            let count = track_ids.len();
            for tid in track_ids {
                if let Some(t) = app.get_track(tid) {
                    app.artwork_cache.borrow_mut().invalidate_track(t);
                }
            }
            app.log(format!(
                "Embedded cover art into {count} file(s) ({} error(s)).",
                errors.len()
            ));
            for e in errors.into_iter().take(5) {
                app.log(format!("  [Cover] {e}"));
            }
        }
    }
}

