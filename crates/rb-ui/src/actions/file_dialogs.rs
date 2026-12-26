use crate::KassetteApp;
use crate::file_dialogs::FileDialogTarget;
use crate::jobs;
use crate::theme::{WorkspaceBackdropMode, apply_theme};
use eframe::egui;
use std::path::PathBuf;

pub(crate) fn apply_file_dialog_paths(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    target: FileDialogTarget,
    paths: Vec<PathBuf>,
) {
    match target {
        FileDialogTarget::ImportAudioFiles | FileDialogTarget::ImportFolder => {
            app.import_files(paths)
        }
        FileDialogTarget::AddLibraryRoot => {
            if let Some(dir) = paths.into_iter().next() {
                app.trigger_rescan(vec![dir]);
            }
        }
        FileDialogTarget::FileOpsTargetDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.modals.file_ops.target_dir = dir.to_string_lossy().into_owned();
            }
        }
        FileDialogTarget::ConverterOutputDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.modals.converter.output_dir = dir.to_string_lossy().into_owned();
            }
        }
        FileDialogTarget::PickBackgroundImage => {
            if let Some(path) = paths.into_iter().next() {
                app.theme.background_image_path = Some(path);
                app.theme.background_mode = WorkspaceBackdropMode::CustomImage;
                app.backdrop.invalidate();
                let eff = app.resolved_effective_accent();
                app.last_effective_accent = eff;
                app.active_tokens = apply_theme(ctx, &app.theme, Some(eff));
            }
        }
        FileDialogTarget::PickArtistArtFolder => {
            if let Some(dir) = paths.into_iter().next() {
                app.theme.artist_art_folder = Some(dir);
                app.artist_art.invalidate_folder_index();
                app.backdrop.invalidate();
                let eff = app.resolved_effective_accent();
                app.last_effective_accent = eff;
                app.active_tokens = apply_theme(ctx, &app.theme, Some(eff));
            }
        }
        FileDialogTarget::PickArtistPortrait => {
            if let Some(artist) = app.modals.pending_artist_image_target.take()
                && !paths.is_empty()
            {
                app.save_artist_image_files(artist, paths);
            }
        }
        FileDialogTarget::PickFpcalcBinary => {
            if let Some(path) = paths.into_iter().next() {
                app.acoustid.fpcalc_path = path.to_string_lossy().into_owned();
            }
        }
        FileDialogTarget::PickYtdlpBinary => {
            if let Some(path) = paths.into_iter().next() {
                app.ytdlp.ytdlp_path = path.to_string_lossy().into_owned();
                app.modals.prefs.cached_tools_status = None;
            }
        }
        FileDialogTarget::PickYoutubeDownloadDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.ytdlp.download_dir = dir.to_string_lossy().into_owned();
                if let Some((url, action)) = app.modals.pending_url_download.take() {
                    app.add_youtube_url(&url, action, Some(dir));
                }
            } else {
                app.modals.pending_url_download = None;
            }
        }
        FileDialogTarget::PickYoutubeCacheDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.ytdlp.cache_dir = dir.to_string_lossy().into_owned();
                app.modals.prefs.cached_yt_cache_stats = None;
            }
        }
        FileDialogTarget::SaveYoutubeClips => {
            let tids = std::mem::take(&mut app.modals.pending_save_clips_ids);
            if let Some(dest_dir) = paths.into_iter().next() {
                let tracks: Vec<rb_core::Track> = tids
                    .iter()
                    .filter_map(|tid| app.get_track(*tid).cloned())
                    .filter(|t| rb_services::ytdlp::is_youtube_url(&t.path.to_string_lossy()))
                    .collect();
                if !tracks.is_empty()
                    && let Some(writer) = app.db_writer.clone()
                {
                    app.active_bg_jobs += 1;
                    app.log(format!(
                        "Saving {} YouTube clip(s) permanently to {}...",
                        tracks.len(),
                        dest_dir.display()
                    ));
                    jobs::spawn_save_youtube_clips(
                        app.ytdlp.clone(),
                        app.yt_cache_dir(),
                        writer,
                        tracks,
                        dest_dir,
                        true,
                        None,
                        std::sync::Arc::clone(&app.job_progress),
                        app.bg_tx.clone(),
                    );
                }
            }
        }
    }
}

