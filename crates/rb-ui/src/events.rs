use crate::RustbarApp;
use crate::tray::TrayAction;
use eframe::egui;
use rb_audio::{AudioCommand, AudioEvent};
use rb_core::PlaybackState;
use souvlaki::{MediaControlEvent, SeekDirection};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tracing::{error, warn};

/// Polls single-instance IPC, system tray, OS media keys, audio engine events, and FS watcher.
pub(crate) fn poll_external_events(app: &mut RustbarApp, ctx: &egui::Context) {
    // Poll Single-Instance IPC channel
    let mut incoming_batches: Vec<Vec<PathBuf>> = Vec::new();
    if let Some(ref rx) = app.ipc_rx {
        while let Ok(paths) = rx.try_recv() {
            incoming_batches.push(paths);
        }
    }
    for paths in incoming_batches {
        if app.window_hidden {
            app.window_hidden = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        if !paths.is_empty() {
            let had_count = app.tracks.len();
            let prev_pl = app.active_playlist_idx;
            app.import_files(paths);
            if (app.tracks.len() > had_count || app.active_playlist_idx != prev_pl)
                && !app.visible_track_ids.is_empty()
            {
                app.play_visible_row(0);
            }
        }
    }

    // Poll System Tray actions
    for ta in app.tray.poll_actions() {
        match ta {
            TrayAction::PlayPause => match app.audio.metrics.state() {
                PlaybackState::Playing => app.audio.send(AudioCommand::Pause),
                PlaybackState::Paused => app.audio.send(AudioCommand::Resume),
                PlaybackState::Stopped => {
                    let row = app.primary_row.unwrap_or(0);
                    app.play_visible_row(row);
                }
            },
            TrayAction::Next => app.play_next(),
            TrayAction::Prev => app.play_prev(),
            TrayAction::ToggleVisible => {
                app.window_hidden = !app.window_hidden;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(!app.window_hidden));
                if !app.window_hidden {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
            TrayAction::Quit => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    // Poll OS media key events (souvlaki)
    let media_events: Vec<MediaControlEvent> = app.os_media.events.try_iter().collect();
    for ev in media_events {
        match ev {
            MediaControlEvent::Play => match app.audio.metrics.state() {
                PlaybackState::Paused => app.audio.send(AudioCommand::Resume),
                PlaybackState::Stopped => {
                    let row = app.primary_row.unwrap_or(0);
                    app.play_visible_row(row);
                }
                PlaybackState::Playing => {}
            },
            MediaControlEvent::Pause => app.audio.send(AudioCommand::Pause),
            MediaControlEvent::Toggle => match app.audio.metrics.state() {
                PlaybackState::Playing => app.audio.send(AudioCommand::Pause),
                PlaybackState::Paused => app.audio.send(AudioCommand::Resume),
                PlaybackState::Stopped => {
                    let row = app.primary_row.unwrap_or(0);
                    app.play_visible_row(row);
                }
            },
            MediaControlEvent::Stop => app.audio.send(AudioCommand::Stop),
            MediaControlEvent::Next => app.play_next(),
            MediaControlEvent::Previous => app.play_prev(),
            MediaControlEvent::SeekBy(dir, dur) => {
                let cur = app.audio.metrics.position_ms();
                let delta = dur.as_millis() as u64;
                let target = match dir {
                    SeekDirection::Forward => cur.saturating_add(delta),
                    SeekDirection::Backward => cur.saturating_sub(delta),
                };
                app.audio.send(AudioCommand::SeekMs(target));
            }
            _ => {}
        }
    }

    // Poll AudioEngine events
    while let Ok(evt) = app.audio.events.try_recv() {
        match evt {
            AudioEvent::TrackStarted(tid) => {
                if app.playback.abx_playback_active {
                    continue;
                }
                app.playback.on_track_started(tid, &app.visible_track_ids);
                app.lyrics_last_scrolled = None;
                match app.db.increment_play_count(tid) {
                    Ok(played_ts) => {
                        if let Some(&idx) = app.track_index.get(&tid) {
                            app.tracks[idx].play_count += 1;
                            app.tracks[idx].last_played_unix_secs = Some(played_ts);
                            app.cell_cache.borrow_mut().remove(&tid);
                        }
                    }
                    Err(e) => {
                        warn!("Failed to increment play_count for track {}: {e}", tid.0);
                    }
                }
                app.ensure_waveform(tid);
                app.ensure_dock_artwork(tid);
                if let Some(t) = app.get_track(tid).cloned() {
                    let title_win = app.window_title_pattern.evaluate(&t);
                    app.current_window_title = title_win.clone();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Title(title_win));
                    let title = rb_titlefmt::resolve_field("title", &t).text;
                    let artist = rb_titlefmt::resolve_field("artist", &t).text;
                    let album = rb_titlefmt::resolve_field("album", &t).text;
                    app.os_media.set_metadata(
                        Some(&title),
                        Some(&artist),
                        (!album.is_empty()).then_some(album.as_str()),
                        t.effective_duration_ms(),
                    );
                    app.os_media.set_playing(true, 0);
                    app.last_os_media_state = Some(PlaybackState::Playing);
                    app.last_os_media_pos_ms = 0;
                    app.last_os_media_sync = Instant::now();
                }
                app.queue_next_track();
            }
            AudioEvent::StreamMetadata { track_id, title } => {
                if let Some(&idx) = app.track_index.get(&track_id) {
                    if let Some((artist, song)) = title.split_once(" - ") {
                        let art = artist.trim();
                        let t_str = song.trim();
                        if !art.is_empty() && !t_str.is_empty() {
                            app.tracks[idx].tags.set_single("ARTIST", art.to_string());
                            app.tracks[idx].tags.set_single("TITLE", t_str.to_string());
                        } else {
                            app.tracks[idx].tags.set_single("TITLE", title.clone());
                        }
                    } else {
                        app.tracks[idx].tags.set_single("TITLE", title.clone());
                    }
                    app.cell_cache.borrow_mut().remove(&track_id);
                    if app.playback.playing_track_id == Some(track_id) {
                        let t = app.tracks[idx].clone();
                        let title_win = app.window_title_pattern.evaluate(&t);
                        app.current_window_title = title_win.clone();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title_win));
                        let md_title = rb_titlefmt::resolve_field("title", &t).text;
                        let md_artist = rb_titlefmt::resolve_field("artist", &t).text;
                        let md_album = rb_titlefmt::resolve_field("album", &t).text;
                        app.os_media.set_metadata(
                            Some(&md_title),
                            Some(&md_artist),
                            (!md_album.is_empty()).then_some(md_album.as_str()),
                            t.effective_duration_ms(),
                        );
                    }
                }
                app.log(format!("Stream now playing: {title}"));
            }
            AudioEvent::TrackFinished(_tid) => {
                if app.playback.on_track_finished_stop_check() {
                    app.log("Stopped playback (Stop After Current).");
                }
            }
            AudioEvent::OutputDeviceChanged(name) => {
                app.active_output_device = Some(name.clone());
                app.log(format!("Audio output switched to: {name}"));
            }
            AudioEvent::Error(e) => {
                error!("Audio error: {e}");
                app.log(format!("Audio error: {e}"));
            }
        }
    }

    // Sync OS playback state only on transitions, seeks, or 1 Hz intervals (never every 120Hz frame).
    let cur_state = app.audio.metrics.state();
    let cur_pos = app.audio.metrics.position_ms();
    let state_changed = app.last_os_media_state != Some(cur_state);
    let pos_jumped = cur_pos.abs_diff(app.last_os_media_pos_ms) >= 1500;
    let tick_due = cur_state == PlaybackState::Playing
        && app.last_os_media_sync.elapsed() >= Duration::from_secs(1);
    if state_changed || pos_jumped || tick_due {
        match cur_state {
            PlaybackState::Playing => app.os_media.set_playing(true, cur_pos),
            PlaybackState::Paused => app.os_media.set_playing(false, cur_pos),
            PlaybackState::Stopped => app.os_media.set_stopped(),
        }
        app.last_os_media_state = Some(cur_state);
        app.last_os_media_pos_ms = cur_pos;
        app.last_os_media_sync = Instant::now();
    }

    // Poll filesystem watcher with 1.5s debounce
    if let Some(ref watcher) = app.watcher {
        while watcher.events.try_recv().is_ok() {
            app.last_fs_event = Some(Instant::now());
        }
    }
    if let Some(t0) = app.last_fs_event
        && t0.elapsed() >= Duration::from_millis(1500)
    {
        app.last_fs_event = None;
        app.trigger_rescan(Vec::new());
    }
}
