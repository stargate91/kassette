use super::{AudioToolsJobMsg, BgJobMsg, DbWriteMsg, DbWriter, TaggingJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rb_audio::{scan_album_replay_gain, scan_replay_gain};
use rb_core::Track;
use rb_library::LibraryDb;
use rb_library::metadata::{apply_replay_gain_to_track, write_track_tags};
use std::path::PathBuf;
use tracing::{debug, warn};

pub(crate) fn spawn_album_rg_scan(
    db_writer: DbWriter,
    album_tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-rg-album", tx, BgJobMsg::TrackedJobError, move |tx| {
        match scan_album_replay_gain(&album_tracks) {
            Ok(updates) => {
                let mut updated_tracks = Vec::with_capacity(updates.len());
                for u in &updates {
                    if let Some(orig) = album_tracks.iter().find(|t| t.id == u.track_id) {
                        let mut updated = orig.clone();
                        apply_replay_gain_to_track(
                            &mut updated,
                            u.track_gain_db,
                            u.track_peak,
                            u.album_gain_db,
                            u.album_peak,
                        );
                        if orig.subsong_index.is_none()
                            && let Err(e) = write_track_tags(&updated.path, &updated.tags)
                        {
                            warn!(
                                "Failed to write ReplayGain tags to {}: {e}",
                                updated.path.display()
                            );
                            send_bg(
                                tx,
                                BgJobMsg::Warning(format!(
                                    "ReplayGain tag write failed for {}: {e}",
                                    updated.path.display()
                                )),
                            );
                        }
                        updated_tracks.push(updated);
                    }
                }
                let batch = updated_tracks.clone();
                if let Err(e) = db_writer.exec_sync(move |db| db.upsert_tracks_batch(&batch)) {
                    warn!("Failed to persist Album ReplayGain batch in DB: {e}");
                    send_bg(
                        tx,
                        BgJobMsg::Warning(format!("DB error saving ReplayGain: {e}")),
                    );
                }
                send_bg(
                    tx,
                    TaggingJobMsg::AlbumReplayGain {
                        tracks: updated_tracks,
                    },
                );
            }
            Err(e) => {
                send_bg(tx, BgJobMsg::TrackedJobError(e.to_string()));
            }
        }
    });
}

pub(crate) fn spawn_track_rg_scan(db_writer: DbWriter, mut track: Track, tx: Sender<BgJobMsg>) {
    spawn_worker("rb-rg-track", tx, BgJobMsg::TrackedJobError, move |tx| {
        match scan_replay_gain(&track.path) {
            Ok((gain_db, peak)) => {
                apply_replay_gain_to_track(&mut track, gain_db, peak, None, None);
                if track.subsong_index.is_none()
                    && let Err(e) = write_track_tags(&track.path, &track.tags)
                {
                    warn!(
                        "Failed to write ReplayGain tag to {}: {e}",
                        track.path.display()
                    );
                    send_bg(
                        tx,
                        BgJobMsg::Warning(format!(
                            "ReplayGain tag write failed for {}: {e}",
                            track.path.display()
                        )),
                    );
                }
                let trk_clone = track.clone();
                match db_writer.exec_sync(move |db| db.upsert_single_track(&trk_clone)) {
                    Ok(tid) => track.id = tid,
                    Err(e) => {
                        warn!("Failed to persist ReplayGain in DB: {e}");
                        send_bg(
                            tx,
                            BgJobMsg::Warning(format!("DB error saving ReplayGain: {e}")),
                        );
                    }
                }
                send_bg(tx, TaggingJobMsg::ReplayGain { track });
            }
            Err(e) => {
                send_bg(tx, BgJobMsg::TrackedJobError(e.to_string()));
            }
        }
    });
}

pub(crate) fn spawn_dr_analysis(title: String, tracks: Vec<Track>, tx: Sender<BgJobMsg>) {
    spawn_worker("rb-dr-scan", tx, BgJobMsg::TrackedJobError, move |tx| {
        match rb_audio::analyze_album_dr(&tracks) {
            Ok(summary) => {
                send_bg(tx, AudioToolsJobMsg::DrAnalysisDone { title, summary });
            }
            Err(e) => {
                send_bg(
                    tx,
                    BgJobMsg::TrackedJobError(format!("DR analysis failed: {e}")),
                );
            }
        }
    });
}

pub(crate) fn spawn_verify_tracks(
    title: String,
    tracks: Vec<Track>,
    check_transcodes: bool,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-verify", tx, BgJobMsg::TrackedJobError, move |tx| {
        let summary = rb_audio::verify_tracks_with_options(
            &tracks,
            rb_audio::VerifyOptions { check_transcodes },
        );
        send_bg(tx, AudioToolsJobMsg::VerifyDone { title, summary });
    });
}

pub(crate) fn spawn_bit_compare(track_a: Track, track_b: Track, tx: Sender<BgJobMsg>) {
    spawn_worker("rb-bitcmp", tx, BgJobMsg::TrackedJobError, move |tx| {
        let result = rb_audio::bit_compare_tracks(&track_a, &track_b);
        send_bg(tx, AudioToolsJobMsg::BitCompareDone(result));
    });
}

pub(crate) fn spawn_spectrogram(track: Track, tx: Sender<BgJobMsg>) {
    spawn_worker("rb-spectrogram", tx, BgJobMsg::TrackedJobError, move |tx| {
        match rb_audio::compute_spectrogram(&track, 1024, 512) {
            Ok(data) => send_bg(tx, AudioToolsJobMsg::SpectrogramDone(data)),
            Err(e) => send_bg(
                tx,
                BgJobMsg::TrackedJobError(format!("Spectrogram failed: {e}")),
            ),
        }
    });
}

pub(crate) fn spawn_load_waveform(
    db_path: PathBuf,
    db_writer: DbWriter,
    track: Track,
    tx: Sender<BgJobMsg>,
) {
    let tid = track.id;
    spawn_worker(
        "rb-waveform",
        tx,
        move |_| AudioToolsJobMsg::WaveformFailed { track_id: tid }.into(),
        move |tx| {
            match LibraryDb::open(&db_path) {
                Ok(db) => match db.load_waveform(tid) {
                    Ok(Some(cached)) => {
                        send_bg(
                            tx,
                            AudioToolsJobMsg::WaveformDone {
                                track_id: tid,
                                peaks: cached,
                            },
                        );
                        return;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        warn!("Failed to read cached waveform for track {}: {e}", tid.0);
                    }
                },
                Err(e) => {
                    warn!("Failed to open library DB for waveform lookup: {e}");
                }
            }
            // Yield briefly and run at lower thread priority so playback startup / seeking gets I/O precedence.
            rb_audio::lower_background_thread_priority();
            std::thread::sleep(std::time::Duration::from_millis(200));
            match rb_audio::compute_waveform_peaks_range(
                &track.path,
                track.start_ms,
                track.end_ms,
                400,
            ) {
                Ok(peaks) => {
                    db_writer.send(DbWriteMsg::SaveWaveform {
                        track_id: tid,
                        peaks: peaks.clone(),
                    });
                    send_bg(
                        tx,
                        AudioToolsJobMsg::WaveformDone {
                            track_id: tid,
                            peaks,
                        },
                    );
                }
                Err(e) => {
                    debug!(
                        "Waveform peak generation skipped for {}: {e}",
                        track.path.display()
                    );
                    send_bg(tx, AudioToolsJobMsg::WaveformFailed { track_id: tid });
                }
            }
        },
    );
}

pub(crate) fn spawn_list_output_devices(tx: Sender<BgJobMsg>) {
    spawn_worker("rb-list-devices", tx, BgJobMsg::Error, move |tx| {
        let devices = rb_audio::list_output_devices();
        send_bg(tx, AudioToolsJobMsg::OutputDevicesLoaded(devices));
    });
}

