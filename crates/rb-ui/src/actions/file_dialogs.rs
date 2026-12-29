use crate::SondeApp;
use crate::file_dialogs::FileDialogTarget;
use crate::theme::WorkspaceBackdropMode;
use eframe::egui;
use std::path::PathBuf;

pub(crate) fn apply_file_dialog_paths(
    app: &mut SondeApp,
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
        FileDialogTarget::PickBackgroundImage => {
            if let Some(path) = paths.into_iter().next() {
                app.appearance.theme.background_image_path = Some(path);
                app.appearance.theme.background_mode = WorkspaceBackdropMode::CustomImage;
                app.appearance.backdrop.invalidate();
                app.appearance.refresh_theme_immediate(ctx);
            }
        }
        FileDialogTarget::PickArtistArtFolder => {
            if let Some(dir) = paths.into_iter().next() {
                app.appearance.theme.artist_art_folder = Some(dir);
                app.artist_art.invalidate_folder_index();
                app.appearance.backdrop.invalidate();
                app.appearance.refresh_theme_immediate(ctx);
            }
        }
        FileDialogTarget::PickArtistPortrait => {
            if let Some(artist) = app.modals.pending_artist_image_target.take()
                && !paths.is_empty()
            {
                app.save_artist_image_files(artist, paths);
            }
        }
        FileDialogTarget::PickToolsDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.tools.tools_dir = dir.to_string_lossy().into_owned();
                app.sync_external_tools_config();
            }
        }
        FileDialogTarget::PickFfmpegBinary => {
            if let Some(path) = paths.into_iter().next() {
                app.tools.ffmpeg_path = path.to_string_lossy().into_owned();
                app.sync_external_tools_config();
            }
        }
        FileDialogTarget::PickFfprobeBinary => {
            if let Some(path) = paths.into_iter().next() {
                app.tools.ffprobe_path = path.to_string_lossy().into_owned();
                app.sync_external_tools_config();
            }
        }
        FileDialogTarget::PickYtdlpBinary => {
            if let Some(path) = paths.into_iter().next() {
                app.tools.ytdlp_path = path.to_string_lossy().into_owned();
                app.sync_external_tools_config();
            }
        }
        FileDialogTarget::PickMpvLibrary => {
            if let Some(path) = paths.into_iter().next() {
                app.tools.mpv_path = path.to_string_lossy().into_owned();
                app.sync_external_tools_config();
            }
        }
        FileDialogTarget::PickYoutubeDownloadDir => {
            if let Some(dir) = paths.into_iter().next() {
                app.ytdlp.download_dir = dir.to_string_lossy().into_owned();
                app.save_persisted_state();
                if let Some((urls, action)) = app.modals.pending_url_download.take() {
                    app.add_youtube_urls_to_playlist_at(urls, action, Some(dir), None, None);
                }
            } else {
                app.modals.pending_url_download = None;
            }
        }
        FileDialogTarget::SaveYoutubeClips => {
            let tids = std::mem::take(&mut app.modals.pending_save_clips_ids);
            if let Some(dest_dir) = paths.into_iter().next() {
                app.start_youtube_clip_downloads(&tids, dest_dir, true, false);
            }
        }
    }
}

