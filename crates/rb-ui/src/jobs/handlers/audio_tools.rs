use crate::KassetteApp;
use crate::jobs::messages::AudioToolsJobMsg;

pub(super) fn handle(app: &mut KassetteApp, msg: AudioToolsJobMsg) {
    match msg {
        AudioToolsJobMsg::WaveformDone { track_id, peaks } => {
            app.caches
                .on_waveform_done(track_id, peaks, app.playback.playing_track_id);
        }
        AudioToolsJobMsg::WaveformFailed { track_id } => {
            app.caches.on_waveform_failed(track_id);
        }
        AudioToolsJobMsg::ConverterProgress { done, total } => {
            app.converter_progress = Some((done, total));
        }
        AudioToolsJobMsg::ConverterDone {
            converted,
            errors,
            error_samples,
        } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.converter_progress = None;
            app.log(format!(
                "Converter finished: {converted} converted, {errors} error(s)."
            ));
            for msg in error_samples {
                app.log(format!("  [Converter] {msg}"));
            }
        }
        AudioToolsJobMsg::DrAnalysisDone { title, summary } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.log(format!(
                "Dynamic Range analysis finished ({title}): DR{} ({:.2} dB across {} track(s)).",
                summary.album_dr,
                summary.album_dr_exact,
                summary.tracks.len()
            ));
            app.modals.dr_report.title = title;
            app.modals.dr_report.summary = Some(summary);
            app.modals.dr_report.open = true;
        }
        AudioToolsJobMsg::VerifyDone { title, summary } => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.log(format!(
                "Verification finished ({title}): {} OK, {} warning(s), {} error(s){}.",
                summary.ok_count,
                summary.warn_count,
                summary.error_count,
                if summary.transcode_checked {
                    format!(", {} suspected transcode(s)", summary.suspected_transcodes)
                } else {
                    String::new()
                }
            ));
            app.modals.verify_report.title = title;
            app.modals.verify_report.issues_only =
                summary.error_count > 0 || summary.suspected_transcodes > 0;
            app.modals.verify_report.summary = Some(summary);
            app.modals.verify_report.open = true;
        }
        AudioToolsJobMsg::BitCompareDone(result) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.log(format!(
                "Bit-compare finished ({} vs {}): {:?}.",
                result.label_a, result.label_b, result.status
            ));
            app.modals.bit_compare.result = Some(result);
            app.modals.bit_compare.open = true;
        }
        AudioToolsJobMsg::SpectrogramDone(data) => {
            app.active_bg_jobs = app.active_bg_jobs.saturating_sub(1);
            app.log(format!(
                "Spectrogram computed for '{}' ({}x{}).",
                data.title, data.width, data.height
            ));
            app.modals.spectrogram.set_data(data);
        }
        AudioToolsJobMsg::AutoEqImported(res) => match res {
            Ok(parsed) => {
                app.audio_cfg.set_parametric_eq(parsed, &app.audio);
                app.modals.prefs.peq_import_error = None;
            }
            Err(e) => {
                app.modals.prefs.peq_import_error = Some(e);
            }
        },
        AudioToolsJobMsg::OutputDevicesLoaded(devices) => {
            app.modals.prefs.available_devices = devices;
            app.modals.prefs.devices_loaded = true;
            app.modals.prefs.devices_loading = false;
        }
    }
}

