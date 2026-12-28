use crate::KassetteApp;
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
        && let Some(existing) = app.playlist.playlists.get(idx).cloned()
    {
        let mut updated = existing;
        updated.name = name;
        updated.auto_query = Some(query);
        let for_db = updated.clone();
        match app.write_db_sync(move |db| db.save_playlist(&for_db)) {
            Ok(pid) => {
                updated.id = pid;
                app.playlist.playlists[idx] = updated;
                app.playlist.active_idx = idx;
            }
            Err(e) => {
                tracing::error!("Failed to update autoplaylist '{}': {e}", updated.name);
                app.log(format!("DB error saving autoplaylist '{}': {e}", updated.name));
                return;
            }
        }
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
                return;
            }
        }
        app.playlist.playlists.push(pl);
        app.playlist.active_idx = app.playlist.playlists.len() - 1;
    }
    app.clear_library_browse_filters();
    app.refresh_autoplaylists();
    app.rebuild_visible_rows();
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

