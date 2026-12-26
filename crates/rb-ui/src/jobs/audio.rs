use super::{AudioToolsJobMsg, BgJobMsg, DbWriteMsg, DbWriter, TaggingJobMsg};
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rayon::prelude::*;
use rb_audio::{
    BpmRange, ConverterFormat, convert_track_range, scan_album_replay_gain, scan_bpm_tracks,
    scan_replay_gain,
};
use rb_core::Track;
use rb_library::LibraryDb;
use rb_library::file_ops::sanitize_filename;
use rb_library::metadata::{apply_bpm_to_track, apply_replay_gain_to_track, write_track_tags};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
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

pub(crate) fn spawn_bpm_scan(
    db_writer: DbWriter,
    tracks: Vec<Track>,
    range: BpmRange,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker("rb-bpm-scan", tx, BgJobMsg::TrackedJobError, move |tx| {
        let (updates, mut errors) = scan_bpm_tracks(&tracks, range);
        let mut updated_tracks = Vec::with_capacity(updates.len());
        for u in &updates {
            if let Some(orig) = tracks.iter().find(|t| t.id == u.track_id) {
                let mut updated = orig.clone();
                apply_bpm_to_track(&mut updated, u.bpm);
                if orig.subsong_index.is_none()
                    && let Err(e) = write_track_tags(&updated.path, &updated.tags)
                {
                    warn!("Failed to write BPM tag to {}: {e}", updated.path.display());
                    errors.push(format!("{}: {e}", updated.path.display()));
                }
                updated_tracks.push(updated);
            }
        }
        if !updated_tracks.is_empty() {
            let batch = updated_tracks.clone();
            if let Err(e) = db_writer.exec_sync(move |db| db.upsert_tracks_batch(&batch)) {
                warn!("Failed to persist BPM batch in DB: {e}");
                send_bg(tx, BgJobMsg::Warning(format!("DB error saving BPM: {e}")));
            }
        }
        send_bg(
            tx,
            TaggingJobMsg::BpmScanDone {
                tracks: updated_tracks,
                errors,
            },
        );
    });
}

pub(crate) fn plan_converter_jobs(
    out_dir: &Path,
    fmt: ConverterFormat,
    tracks: Vec<Track>,
) -> Vec<(Track, PathBuf)> {
    let mut used_names: HashMap<String, usize> = HashMap::new();
    tracks
        .into_iter()
        .map(|t| {
            let base_stem = if let Some(sub) = t.subsong_index {
                let raw_title = t
                    .tags
                    .get_first("TITLE")
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("track");
                let safe_title = sanitize_filename(raw_title);
                let title_part = if safe_title.is_empty() {
                    "track"
                } else {
                    safe_title.as_str()
                };
                format!("{sub:02} - {title_part}")
            } else {
                t.path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("track")
                    .to_string()
            };
            let key = base_stem.to_lowercase();
            let count = used_names.entry(key).or_insert(0);
            *count += 1;
            let unique_stem = if *count == 1 {
                base_stem
            } else {
                format!("{base_stem} ({})", *count)
            };
            let dest = out_dir.join(format!("{unique_stem}.{}", fmt.extension()));
            (t, dest)
        })
        .collect()
}

pub(crate) fn spawn_converter(
    out_dir: PathBuf,
    fmt: ConverterFormat,
    tracks: Vec<Track>,
    tx: Sender<BgJobMsg>,
) {
    let total = tracks.len();
    let jobs = plan_converter_jobs(&out_dir, fmt, tracks);
    spawn_worker("rb-converter", tx, BgJobMsg::TrackedJobError, move |tx| {
        let done_counter = AtomicUsize::new(0);
        let results: Vec<(String, Result<(), String>)> = jobs
            .par_iter()
            .map(|(t, dest)| {
                let res = convert_track_range(&t.path, t.start_ms, t.end_ms, dest, fmt)
                    .map_err(|e| e.to_string());
                let done = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                send_bg(tx, AudioToolsJobMsg::ConverterProgress { done, total });
                let display_name = t
                    .tags
                    .get_first("TITLE")
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| t.path.display().to_string());
                (display_name, res)
            })
            .collect();
        let mut converted = 0;
        let mut errors = 0;
        let mut error_samples = Vec::new();
        for (src_name, res) in results {
            match res {
                Ok(()) => converted += 1,
                Err(e) => {
                    errors += 1;
                    warn!("Convert failed for {src_name}: {e}");
                    if error_samples.len() < 5 {
                        error_samples.push(format!("{src_name}: {e}"));
                    }
                }
            }
        }
        send_bg(
            tx,
            AudioToolsJobMsg::ConverterDone {
                converted,
                errors,
                error_samples,
            },
        );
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

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};

    fn make_track(id: i64, path: &str, subsong: Option<u32>, title: &str) -> Track {
        let mut tags = TagMap::new();
        if !title.is_empty() {
            tags.set_single("TITLE", title);
        }
        Track {
            id: TrackId(id),
            path: PathBuf::from(path),
            subsong_index: subsong,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn plan_converter_jobs_deduplicates_stems_and_sanitizes_subsongs() {
        let tracks = vec![
            make_track(1, "/a/song.flac", None, "A"),
            make_track(2, "/b/song.wav", None, "B"),
            make_track(3, "/cue/album.flac", Some(2), "Track: Two?"),
        ];
        let planned = plan_converter_jobs(Path::new("/out"), ConverterFormat::Mp3Lame, tracks);
        assert_eq!(planned[0].1, PathBuf::from("/out/song.mp3"));
        assert_eq!(planned[1].1, PathBuf::from("/out/song (2).mp3"));
        assert_eq!(planned[2].1, PathBuf::from("/out/02 - Track_ Two_.mp3"));
    }
}

