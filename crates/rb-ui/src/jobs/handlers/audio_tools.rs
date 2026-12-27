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

