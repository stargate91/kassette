use crate::KassetteApp;
use crate::abx::AbxAction;
use crate::jobs::spawn_spectrogram;
use crate::modals::SleepTimerDialogAction;
use crate::scheduler::{SleepTrigger, track_album_key};
use rb_audio::AudioCommand;
use rb_core::{Playlist, PlaylistId};

pub(crate) fn apply_autoplaylist_submit(
    app: &mut KassetteApp,
    edit_idx: Option<usize>,
    name: String,
    query: String,
) {
    if let Some(idx) = edit_idx
        && let Some(pl) = app.playlist.playlists.get_mut(idx)
    {
        pl.name = name;
        pl.auto_query = Some(query);
        app.save_playlist_persist(idx);
        app.playlist.active_idx = idx;
    } else {
        let mut pl = Playlist {
            id: PlaylistId(0),
            name,
            tracks: Vec::new(),
            active_index: None,
            auto_query: Some(query),
        };
        let pl_clone = pl.clone();
        match app.write_db_sync(move |db| db.save_playlist(&pl_clone)) {
            Ok(pid) => pl.id = pid,
            Err(e) => {
                tracing::error!("Failed to persist autoplaylist '{}': {e}", pl.name);
                app.log(format!("DB error saving autoplaylist '{}': {e}", pl.name));
            }
        }
        app.playlist.playlists.push(pl);
        app.playlist.active_idx = app.playlist.playlists.len() - 1;
    }
    app.clear_library_browse_filters();
    app.refresh_autoplaylists();
    app.rebuild_visible_rows();
}

pub(crate) fn apply_abx_action(app: &mut KassetteApp, abx_act: AbxAction) {
    match abx_act {
        AbxAction::PlaySlot { track, seek_ms } => {
            app.mpv.stop();
            app.playback.abx_playback_active = true;
            let rg = app.playback.linear_gain_for(&track);
            app.audio.send(AudioCommand::QueueNext(None));
            app.audio.send(AudioCommand::PlayTrack {
                track: *track,
                replay_gain_linear: rg,
            });
            if seek_ms > 0 {
                app.audio.send(AudioCommand::SeekMs(seek_ms));
            }
        }
        AbxAction::Stop => {
            app.playback.abx_playback_active = false;
            app.audio.send(AudioCommand::Stop);
        }
    }
}

pub(crate) fn apply_sleep_timer_action(app: &mut KassetteApp, st_act: SleepTimerDialogAction) {
    match st_act {
        SleepTimerDialogAction::Start {
            trigger,
            minutes,
            fade_secs,
            action,
        } => {
            let now = std::time::Instant::now();
            let cur_tid = app.playback.playing_track_id;
            let cur_album = cur_tid
                .and_then(|id| app.get_track(id))
                .map(track_album_key);
            match trigger {
                SleepTrigger::AfterMinutes => {
                    app.sleep_timer.start_minutes(minutes, fade_secs, action, now);
                    app.log(format!(
                        "Sleep timer started: {minutes} min (fade {fade_secs}s)."
                    ));
                }
                SleepTrigger::EndOfTrack => {
                    app.sleep_timer
                        .start_end_of_track(cur_tid, fade_secs, action);
                    app.log("Sleep timer armed: end of current track.");
                }
                SleepTrigger::EndOfAlbum => {
                    app.sleep_timer
                        .start_end_of_album(cur_album, fade_secs, action);
                    app.log("Sleep timer armed: end of current album.");
                }
            }
        }
        SleepTimerDialogAction::Cancel => {
            app.sleep_timer.cancel();
            app.playback.sleep_attenuation = 1.0;
            let eff = app.playback.effective_volume();
            app.audio.send(AudioCommand::SetVolume(eff));
            app.mpv.set_volume(app.playback.volume, app.playback.muted);
            app.log("Sleep timer cancelled.");
        }
    }
}

pub(crate) fn spawn_verify_spectrogram(app: &mut KassetteApp, tid: rb_core::TrackId) {
    if let Some(track) = app.get_track(tid).cloned() {
        app.active_bg_jobs += 1;
        app.log(format!("Computing spectrogram for {}...", track.path.display()));
        spawn_spectrogram(track, app.bg_tx.clone());
    }
}

