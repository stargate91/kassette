use crate::i18n::t;
use crate::jobs::{ArtworkJobMsg, AudioToolsJobMsg, BgJobMsg, send_bg};
use crossbeam_channel::Sender;
use rb_core::Track;
use rb_library::cover_art::{PictureSlot, export_picture_slot};
use rb_library::file_ops::sanitize_filename;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::error;

pub(crate) fn open_dir_in_os(dir: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(dir);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(dir);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(dir);
        c
    };
    cmd.spawn().map(|_| ())
}

pub(crate) fn reveal_in_folder(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    if path.is_file() {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        let mut cmd = std::process::Command::new("explorer");
        cmd.arg(arg);
        return cmd.spawn().map(|_| ());
    }
    #[cfg(target_os = "macos")]
    if path.is_file() {
        let mut cmd = std::process::Command::new("open");
        cmd.arg("-R").arg(path);
        return cmd.spawn().map(|_| ());
    }
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    open_dir_in_os(dir)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileDialogTarget {
    ImportAudioFiles,
    ImportFolder,
    AddLibraryRoot,
    PickBackgroundImage,
    PickArtistArtFolder,
    PickArtistPortrait,
    PickYtdlpBinary,
    PickYoutubeDownloadDir,
    SaveYoutubeClips,
}

static FILE_DIALOG_ACTIVE: AtomicBool = AtomicBool::new(false);

struct FileDialogActiveGuard;

impl Drop for FileDialogActiveGuard {
    fn drop(&mut self) {
        FILE_DIALOG_ACTIVE.store(false, Ordering::Release);
    }
}

fn run_file_dialog_thread(tx: Sender<BgJobMsg>, f: impl FnOnce(&Sender<BgJobMsg>) + Send + 'static) {
    if FILE_DIALOG_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let tx_spawn = tx.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("rb-file-dialog".into())
        .spawn(move || {
            let _guard = FileDialogActiveGuard;
            let tx_inner = tx.clone();
            if let Err(payload) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || f(&tx_inner)))
            {
                let detail = if let Some(s) = payload.downcast_ref::<&str>() {
                    *s
                } else if let Some(s) = payload.downcast_ref::<String>() {
                    s.as_str()
                } else {
                    "unknown panic"
                };
                error!("File dialog thread panicked: {detail}");
                send_bg(&tx, BgJobMsg::Error(format!("File dialog failed: {detail}")));
            }
        })
    {
        FILE_DIALOG_ACTIVE.store(false, Ordering::Release);
        error!("Failed to spawn file dialog thread: {e}");
        send_bg(
            &tx_spawn,
            BgJobMsg::Error(format!("Failed to open file dialog: {e}")),
        );
    }
}

pub(crate) fn default_playlist_filename(raw_name: &str) -> String {
    let safe_stem = sanitize_filename(raw_name);
    if safe_stem.is_empty() {
        "playlist.m3u8".to_string()
    } else {
        format!("{safe_stem}.m3u8")
    }
}

pub(crate) fn spawn_pick_files(
    target: FileDialogTarget,
    filter: Option<(&'static str, &'static [&'static str])>,
    tx: Sender<BgJobMsg>,
) {
    run_file_dialog_thread(tx, move |tx| {
        let mut dlg = rfd::FileDialog::new();
        if let Some((name, exts)) = filter {
            dlg = dlg.add_filter(name, exts);
        }
        if let Some(paths) = dlg.pick_files()
            && !paths.is_empty()
        {
            send_bg(tx, BgJobMsg::FileDialogPaths { target, paths });
        }
    });
}

pub(crate) fn spawn_pick_folder(target: FileDialogTarget, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(tx, move |tx| {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            send_bg(
                tx,
                BgJobMsg::FileDialogPaths {
                    target,
                    paths: vec![dir],
                },
            );
        }
    });
}

pub(crate) fn spawn_export_playlist(
    raw_name: String,
    visible_tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    let default_name = default_playlist_filename(&raw_name);
    let m3u8_filter = t("menu.playlist_export_filter");
    let pls_filter = t("menu.pls_export_filter");
    run_file_dialog_thread(tx, move |tx| {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter(m3u8_filter, &["m3u8"])
            .add_filter(pls_filter, &["pls"])
            .save_file()
        {
            let is_pls = dest
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("pls"));
            let res = if is_pls {
                rb_library::m3u::export_pls(&dest, &visible_tracks)
            } else {
                rb_library::m3u::export_m3u8(&dest, &visible_tracks)
            };
            match res {
                Ok(()) => send_bg(
                    tx,
                    BgJobMsg::Info(format!("Saved playlist to {}", dest.display())),
                ),
                Err(e) => send_bg(tx, BgJobMsg::Error(format!("Playlist export error: {e}"))),
            }
        }
    });
}

pub(crate) fn spawn_import_autoeq(tx: Sender<BgJobMsg>) {
    let filter_name = t("prefs.eq.autoeq_filter");
    run_file_dialog_thread(tx, move |tx| {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(filter_name, &["txt"])
            .pick_file()
        {
            let res = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|raw| rb_audio::parse_autoeq_txt(&raw));
            send_bg(tx, AudioToolsJobMsg::AutoEqImported(res));
        }
    });
}

pub(crate) fn spawn_pick_cover_embed(
    tracks: Vec<Track>,
    slot: PictureSlot,
    tx: Sender<BgJobMsg>,
) {
    let filter_name = t("menu.images_filter");
    run_file_dialog_thread(tx, move |tx| {
        if let Some(img_path) = rfd::FileDialog::new()
            .add_filter(filter_name, &["jpg", "jpeg", "png", "webp", "gif"])
            .pick_file()
        {
            match std::fs::read(&img_path) {
                Ok(img_bytes) => {
                    send_bg(
                        tx,
                        ArtworkJobMsg::CoverBytesPicked {
                            tracks,
                            slot,
                            img_bytes,
                        },
                    );
                }
                Err(e) => send_bg(
                    tx,
                    BgJobMsg::Error(format!(
                        "Failed to read artwork image {}: {e}",
                        img_path.display()
                    )),
                ),
            }
        }
    });
}

pub(crate) fn spawn_export_cover(src_path: PathBuf, slot: PictureSlot, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(tx, move |tx| {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name(slot.default_export_filename())
            .save_file()
        {
            match export_picture_slot(&src_path, slot, &dest) {
                Ok(()) => send_bg(
                    tx,
                    BgJobMsg::Info(format!("Exported artwork to {}", dest.display())),
                ),
                Err(e) => send_bg(tx, BgJobMsg::Error(format!("Export artwork failed: {e}"))),
            }
        }
    });
}

pub(crate) fn spawn_save_dr_report(report_text: String, tx: Sender<BgJobMsg>) {
    spawn_save_text_report("dr_report.txt", report_text, tx);
}

pub(crate) fn spawn_save_text_report(
    default_filename: &str,
    report_text: String,
    tx: Sender<BgJobMsg>,
) {
    let default_name = default_filename.to_string();
    run_file_dialog_thread(tx, move |tx| {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .save_file()
        {
            match std::fs::write(&dest, report_text) {
                Ok(()) => send_bg(
                    tx,
                    BgJobMsg::Info(format!("Saved report to {}", dest.display())),
                ),
                Err(e) => send_bg(tx, BgJobMsg::Error(format!("Save report failed: {e}"))),
            }
        }
    });
}

pub(crate) fn spawn_save_spectrogram_png(
    raw_title: String,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    tx: Sender<BgJobMsg>,
) {
    let stem = sanitize_filename(&raw_title);
    let stem = if stem.trim().is_empty() {
        "spectrogram".to_string()
    } else {
        format!("{stem}_spectrogram")
    };
    let default_name = format!("{stem}.png");
    let png_filter = t("menu.images_filter");
    run_file_dialog_thread(tx, move |tx| {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter(png_filter, &["png"])
            .save_file()
        {
            let res = image::RgbaImage::from_raw(width, height, rgba)
                .ok_or_else(|| "Invalid spectrogram RGBA buffer dimensions".to_string())
                .and_then(|img| img.save(&dest).map_err(|e| e.to_string()));
            match res {
                Ok(()) => send_bg(
                    tx,
                    BgJobMsg::Info(format!("Saved spectrogram PNG to {}", dest.display())),
                ),
                Err(e) => send_bg(tx, BgJobMsg::Error(format!("Save spectrogram PNG failed: {e}"))),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_playlist_filename_sanitizes_and_falls_back() {
        assert_eq!(default_playlist_filename("  "), "playlist.m3u8");
        assert_eq!(
            default_playlist_filename("Best: Techno / 2026?"),
            "Best_ Techno _ 2026_.m3u8"
        );
    }
}

