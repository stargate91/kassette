use crate::jobs::BgJobMsg;
use crossbeam_channel::Sender;
use rb_core::Track;
use rb_library::cover_art::export_album_art;
use rb_library::file_ops::sanitize_filename;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileDialogTarget {
    ImportAudioFiles,
    AddLibraryRoot,
    FileOpsTargetDir,
    ConverterOutputDir,
    PickBackgroundImage,
}

static FILE_DIALOG_ACTIVE: AtomicBool = AtomicBool::new(false);

fn run_file_dialog_thread(f: impl FnOnce() + Send + 'static) {
    if FILE_DIALOG_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    std::thread::spawn(move || {
        f();
        FILE_DIALOG_ACTIVE.store(false, Ordering::Release);
    });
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
    run_file_dialog_thread(move || {
        let mut dlg = rfd::FileDialog::new();
        if let Some((name, exts)) = filter {
            dlg = dlg.add_filter(name, exts);
        }
        if let Some(paths) = dlg.pick_files()
            && !paths.is_empty()
        {
            let _ = tx.send(BgJobMsg::FileDialogPaths { target, paths });
        }
    });
}

pub(crate) fn spawn_pick_folder(target: FileDialogTarget, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            let _ = tx.send(BgJobMsg::FileDialogPaths {
                target,
                paths: vec![dir],
            });
        }
    });
}

pub(crate) fn spawn_export_playlist(
    raw_name: String,
    visible_tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    let default_name = default_playlist_filename(&raw_name);
    run_file_dialog_thread(move || {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("M3U8 Playlist", &["m3u8"])
            .add_filter("PLS Playlist", &["pls"])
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
                Ok(()) => {
                    let _ = tx.send(BgJobMsg::Info(format!(
                        "Saved playlist to {}",
                        dest.display()
                    )));
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!("Playlist export error: {e}")));
                }
            }
        }
    });
}

pub(crate) fn spawn_import_autoeq(tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("AutoEQ / Peace Preset", &["txt"])
            .pick_file()
        {
            let res = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|raw| rb_audio::parse_autoeq_txt(&raw));
            let _ = tx.send(BgJobMsg::AutoEqImported(res));
        }
    });
}

pub(crate) fn spawn_pick_cover_embed(tracks: Vec<Track>, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(img_path) = rfd::FileDialog::new()
            .add_filter("Images", &["jpg", "jpeg", "png", "webp", "gif"])
            .pick_file()
        {
            match std::fs::read(&img_path) {
                Ok(img_bytes) => {
                    let _ = tx.send(BgJobMsg::CoverBytesPicked { tracks, img_bytes });
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!(
                        "Failed to read cover image {}: {e}",
                        img_path.display()
                    )));
                }
            }
        }
    });
}

pub(crate) fn spawn_export_cover(src_path: PathBuf, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name("cover.jpg")
            .save_file()
        {
            match export_album_art(&src_path, &dest) {
                Ok(()) => {
                    let _ = tx.send(BgJobMsg::Info(format!(
                        "Exported cover art to {}",
                        dest.display()
                    )));
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!("Export cover failed: {e}")));
                }
            }
        }
    });
}

pub(crate) fn spawn_save_dr_report(report_text: String, tx: Sender<BgJobMsg>) {
    run_file_dialog_thread(move || {
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name("dr_report.txt")
            .save_file()
        {
            match std::fs::write(&dest, report_text) {
                Ok(()) => {
                    let _ = tx.send(BgJobMsg::Info(format!(
                        "Saved DR report to {}",
                        dest.display()
                    )));
                }
                Err(e) => {
                    let _ = tx.send(BgJobMsg::Error(format!("Save DR report failed: {e}")));
                }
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

