use crate::SondeApp;
use crate::playback_sync::TrackServiceSyncMode;
use crate::tray::TrayAction;
use eframe::egui;
use rb_audio::{AudioCommand, AudioEvent};
use rb_core::PlaybackState;
use souvlaki::{MediaControlEvent, SeekDirection};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tracing::{debug, error};

/// Polls single-instance IPC, system tray, OS media keys, audio/mpv engine events, and FS watcher.
pub(crate) fn poll_external_events(app: &mut SondeApp, ctx: &egui::Context) {
    poll_ipc(app, ctx);
    poll_tray(app, ctx);
    poll_media_keys(app);
    poll_audio_events(app, ctx);
    poll_mpv_events(app, ctx);

    let st = app.active_playback_state();
    if st == PlaybackState::Stopped {
        if let Some(done) = app.playback.play_tracker.on_stop_or_clear() {
            app.record_completed_play(done);
        }
        app.refresh_active_autoplaylist_if_stale();
    } else if let Some(done) = app.playback.play_tracker.tick(st) {
        app.record_completed_play(done);
    }
    let dur_ms = app.active_duration_ms();
    app.services.tick_scrobblers(st, dur_ms);
    let pos_ms = app.active_position_ms();
    app.os_media.sync_playback(st, pos_ms);
    app.sync_discord_presence(st, pos_ms, false);

    tick_sleep_timer(app, ctx, st);
    tick_filter_debounces(app, ctx);

    let w_out = app.watcher_state.poll(app.scanning);
    if let Some(err) = w_out.error {
        app.log(err.clone());
        app.watcher_error = Some(err);
    }
    if w_out.overflow_rescan {
        app.needs_full_reconcile = true;
    }
    if let Some(batch) = w_out.batch {
        app.trigger_watcher_sync(batch);
    }
    if !app.scanning {
        app.flush_queued_watcher_sync();
    }
}

fn tick_sleep_timer(app: &mut SondeApp, ctx: &egui::Context, st: PlaybackState) {
    if !app.sleep_timer.is_active() {
        if (app.playback.sleep_attenuation - 1.0).abs() > 1e-4 {
            app.playback.sleep_attenuation = 1.0;
            let eff = app.playback.effective_volume();
            app.audio.send(AudioCommand::SetVolume(eff));
            app.mpv.set_volume(app.playback.volume, app.playback.muted);
        }
        return;
    }

    let now = Instant::now();
    let cur_tid = app.playback.playing_track_id;
    let remaining_track_ms = cur_tid
        .and_then(|id| app.get_track(id))
        .map(|t| t.effective_duration_ms())
        .filter(|&d| d > 0)
        .map(|dur| dur.saturating_sub(app.active_position_ms()));
    let cur_album_key = cur_tid
        .and_then(|id| app.get_track(id))
        .map(crate::scheduler::track_album_key);

    let outcome = app.sleep_timer.tick(
        now,
        st != PlaybackState::Stopped,
        cur_tid,
        remaining_track_ms,
        cur_album_key.as_deref(),
    );

    if (outcome.attenuation - app.playback.sleep_attenuation).abs() > 0.005 {
        app.playback.sleep_attenuation = outcome.attenuation;
        let eff = app.playback.effective_volume();
        app.audio.send(AudioCommand::SetVolume(eff));
        app.mpv.set_volume(
            (app.playback.volume * app.playback.sleep_attenuation).clamp(0.0, 1.0),
            app.playback.muted,
        );
    }

    if let Some(act) = outcome.triggered {
        app.playback.sleep_attenuation = 1.0;
        match act {
            crate::scheduler::SleepAction::StopPlayback => {
                app.stop_playback();
                app.log("Sleep timer finished: playback stopped.");
            }
            crate::scheduler::SleepAction::PausePlayback => {
                app.pause_playback();
                app.log("Sleep timer finished: playback paused.");
            }
            crate::scheduler::SleepAction::QuitApp => {
                app.stop_playback();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        let eff = app.playback.effective_volume();
        app.audio.send(AudioCommand::SetVolume(eff));
        app.mpv.set_volume(app.playback.volume, app.playback.muted);
    }

    if app.sleep_timer.is_active() {
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }
}

fn poll_ipc(app: &mut SondeApp, ctx: &egui::Context) {
    let mut incoming_batches: Vec<Vec<PathBuf>> = Vec::new();
    let mut disconnected = false;
    if let Some(ref rx) = app.ipc_rx {
        loop {
            match rx.try_recv() {
                Ok(paths) => incoming_batches.push(paths),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    error!("Single-instance IPC receiver disconnected unexpectedly");
                    disconnected = true;
                    break;
                }
            }
        }
    }
    if disconnected {
        app.ipc_rx = None;
    }
    for paths in incoming_batches {
        if app.window_hidden {
            app.window_hidden = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        if !paths.is_empty() {
            app.import_files_with_autoplay(paths, true);
        }
    }
}

fn poll_tray(app: &mut SondeApp, ctx: &egui::Context) {
    for ta in app.tray.poll_actions() {
        match ta {
            TrayAction::PlayPause => app.toggle_play_pause(),
            TrayAction::Next => app.play_next(),
            TrayAction::Prev => app.play_prev(),
            TrayAction::ShowRestore => {
                app.window_hidden = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            TrayAction::ToggleVisible => {
                let is_minimized = ctx.input(|i| i.viewport().minimized == Some(true));
                if app.window_hidden || is_minimized {
                    app.window_hidden = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                } else {
                    app.window_hidden = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                }
            }
            TrayAction::Quit => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

fn poll_media_keys(app: &mut SondeApp) {
    let media_events: Vec<MediaControlEvent> = app.os_media.events.try_iter().collect();
    for ev in media_events {
        match ev {
            MediaControlEvent::Play => match app.active_playback_state() {
                PlaybackState::Paused => {
                    if app.mpv.is_active() {
                        app.mpv.set_paused(false);
                    } else {
                        app.audio.send(AudioCommand::Resume);
                    }
                }
                PlaybackState::Stopped => {
                    let row = app.playlist.primary_row.unwrap_or(0);
                    app.play_visible_row(row);
                }
                PlaybackState::Playing => {}
            },
            MediaControlEvent::Pause => {
                if app.mpv.is_active() {
                    app.mpv.set_paused(true);
                } else {
                    app.audio.send(AudioCommand::Pause);
                }
            }
            MediaControlEvent::Toggle => app.toggle_play_pause(),
            MediaControlEvent::Stop => app.stop_playback(),
            MediaControlEvent::Next => app.play_next(),
            MediaControlEvent::Previous => app.play_prev(),
            MediaControlEvent::SeekBy(dir, dur) => {
                let cur = app.active_position_ms();
                let delta = dur.as_millis() as u64;
                let target = match dir {
                    SeekDirection::Forward => cur.saturating_add(delta),
                    SeekDirection::Backward => cur.saturating_sub(delta),
                };
                app.seek_to_ms(target);
            }
            other => {
                debug!("Ignoring unhandled OS media control event: {other:?}");
            }
        }
    }
}

fn poll_mpv_events(app: &mut SondeApp, ctx: &egui::Context) {
    let outcome = app.mpv.poll_events();
    for (tid, title) in outcome.stream_titles {
        if let Some(t) = app.catalog.get(tid) {
            let cur_title = rb_titlefmt::resolve_field("title", t).text;
            if cur_title.starts_with("http://") || cur_title.starts_with("https://") {
                app.apply_window_title_text(title, Some(ctx));
            }
        }
    }
    for err in outcome.errors {
        error!("{err}");
        app.log(err);
    }
    if let Some(finished_tid) = outcome.track_finished
        && app.playback.playing_track_id == Some(finished_tid)
    {
        if app.playback.on_track_finished_stop_check() {
            app.finalize_active_play_session();
            app.refresh_active_autoplaylist_if_stale();
            app.log("Stopped playback (Stop After Current).");
        } else {
            app.play_next();
        }
    }
}

static AUDIO_EVENTS_DISC_LOGGED: AtomicBool = AtomicBool::new(false);

fn poll_audio_events(app: &mut SondeApp, ctx: &egui::Context) {
    loop {
        let evt = match app.audio.events.try_recv() {
            Ok(evt) => evt,
            Err(crossbeam_channel::TryRecvError::Empty) => break,
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                if !AUDIO_EVENTS_DISC_LOGGED.swap(true, Ordering::AcqRel) {
                    error!("Audio engine event channel disconnected unexpectedly");
                    app.log("Audio engine thread disconnected unexpectedly.");
                }
                break;
            }
        };
        match evt {
            AudioEvent::TrackStarted(tid) => {
                app.playback.record_history(tid);
                app.ensure_waveform(tid);
                let track_opt = app.get_track(tid).cloned();
                app.on_active_track_started(tid, track_opt.as_ref(), None, Some(ctx));
            }
            AudioEvent::StreamMetadata { track_id, title } => {
                if let Some(t) = app.catalog.apply_stream_metadata(track_id, &title)
                    && app.playback.playing_track_id == Some(track_id)
                {
                    app.sync_track_external_services(
                        &t,
                        TrackServiceSyncMode::StreamMetadata,
                        Some(ctx),
                    );
                }
                app.log(format!("Stream now playing: {title}"));
            }
            AudioEvent::TrackFinished(_tid) => {
                if app.playback.on_track_finished_stop_check() {
                    app.finalize_active_play_session();
                    app.refresh_active_autoplaylist_if_stale();
                    app.log("Stopped playback (Stop After Current).");
                } else if app.playback.queued_next_unresolved_youtube {
                    app.playback.queued_next_unresolved_youtube = false;
                    app.play_next();
                }
            }
            AudioEvent::OutputDeviceChanged(name) => {
                app.audio_cfg.active_output_device = Some(name.clone());
                app.log(format!("Audio output switched to: {name}"));
            }
            AudioEvent::PlaybackDiag(msg) => {
                app.log(format!("[Playback] {msg}"));
            }
            AudioEvent::Error(e) => {
                error!("Audio error: {e}");
                app.log(format!("Audio error: {e}"));
            }
        }
    }
}

fn tick_filter_debounces(app: &mut SondeApp, ctx: &egui::Context) {
    let now = Instant::now();
    if let Some(due) = app.playlist.pending_filter_at {
        if now >= due {
            app.playlist.pending_filter_at = None;
            app.rebuild_visible_rows();
        } else {
            ctx.request_repaint_after(due.saturating_duration_since(now));
        }
    }
    if let Some(due) = app.browser.pending_filter_at {
        if now >= due {
            app.browser.pending_filter_at = None;
            app.browser.applied_search_query = app.browser.search_query.clone();
        } else {
            ctx.request_repaint_after(due.saturating_duration_since(now));
        }
    }
}
