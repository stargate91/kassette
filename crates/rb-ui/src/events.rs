use crate::KassetteApp;
use crate::jobs::{
    LbCmd, ScrobbleCmd, send_lb_cmd, send_lb_transition, send_scrobble_cmd,
    send_scrobble_transition,
};
use crate::library_watcher::WatcherAction;
use crate::tray::TrayAction;
use eframe::egui;
use rb_audio::{AudioCommand, AudioEvent};
use rb_core::{PlaybackOrder, PlaybackState, TrackId};
use rb_services::http_control::RemoteCommand;
use souvlaki::{MediaControlEvent, SeekDirection};
use std::path::PathBuf;
use std::time::Instant;
use tracing::error;

/// Polls single-instance IPC, system tray, OS media keys, audio/mpv engine events, and FS watcher.
pub(crate) fn poll_external_events(app: &mut KassetteApp, ctx: &egui::Context) {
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
    } else if let Some(done) = app
        .playback
        .play_tracker
        .tick(st, app.playback.abx_playback_active)
    {
        app.record_completed_play(done);
    }
    if let Some(item) = app.scrobble_tracker.tick(
        st,
        app.playback.abx_playback_active,
        &app.lastfm,
    ) {
        send_scrobble_cmd(app.scrobble_tx.as_ref(), ScrobbleCmd::EnqueueAndFlush(item));
    }
    if let Some(item) = app.lb_tracker.tick_enabled(
        st,
        app.playback.abx_playback_active,
        app.listenbrainz.enabled,
    ) {
        send_lb_cmd(app.lb_tx.as_ref(), LbCmd::EnqueueAndFlush(item));
    }
    let pos_ms = app.active_position_ms();
    app.os_media.sync_playback(st, pos_ms);
    app.sync_discord_presence(st, pos_ms, false);

    poll_remote_commands(app);
    sync_remote_snapshot(app, st, pos_ms);
    tick_sleep_timer(app, ctx, st);
    tick_filter_debounces(app, ctx);

    if let Some(action) = app.watcher_state.poll() {
        match action {
            WatcherAction::FullRescan => app.trigger_rescan(Vec::new()),
            WatcherAction::Incremental(paths) => app.trigger_incremental_library_scan(paths),
        }
    }
}

fn tick_sleep_timer(app: &mut KassetteApp, ctx: &egui::Context, st: PlaybackState) {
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
    let cur_album_key = cur_tid.and_then(|id| app.get_track(id)).map(|t| {
        let art = t
            .tags
            .get_first("ALBUM ARTIST")
            .or_else(|| t.tags.get_first("ARTIST"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let alb = t
            .tags
            .get_first("ALBUM")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        format!("{art}::{alb}")
    });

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

fn poll_remote_commands(app: &mut KassetteApp) {
    let cmds: Vec<RemoteCommand> = app.remote.cmd_rx.try_iter().collect();
    for cmd in cmds {
        match cmd {
            RemoteCommand::Play => {
                if app.active_playback_state() != PlaybackState::Playing {
                    app.toggle_play_pause();
                }
            }
            RemoteCommand::Pause => app.pause_playback(),
            RemoteCommand::Toggle => app.toggle_play_pause(),
            RemoteCommand::Stop => app.stop_playback(),
            RemoteCommand::Next => app.play_next(),
            RemoteCommand::Prev => app.play_prev(),
            RemoteCommand::SeekMs(ms) => app.seek_to_ms(ms),
            RemoteCommand::SetVolume(vol) => app.apply_volume_change(vol),
            RemoteCommand::ToggleMute => app.toggle_mute(),
            RemoteCommand::CycleOrder => {
                let all = PlaybackOrder::ALL;
                let idx = all
                    .iter()
                    .position(|&o| o == app.playback.order)
                    .unwrap_or(0);
                app.playback.order = all[(idx + 1) % all.len()];
                app.rebuild_shuffle_deck();
                app.queue_next_track();
            }
            RemoteCommand::ToggleAutoDj => {
                app.playback.auto_dj.enabled = !app.playback.auto_dj.enabled;
                app.queue_next_track();
            }
            RemoteCommand::PlayRow(row) => app.play_visible_row(row),
            RemoteCommand::QueueAdd(id) => app.enqueue_tracks(&[TrackId(id)], false),
        }
    }
}

fn sync_remote_snapshot(app: &mut KassetteApp, st: PlaybackState, pos_ms: u64) {
    let playing_tid = app.playback.playing_track_id;
    let playing_track = playing_tid.and_then(|id| app.catalog.get(id));
    app.remote.sync_snapshot_throttled(
        st,
        playing_tid,
        playing_track,
        pos_ms,
        app.playback.volume,
        app.playback.muted,
        app.playback.order,
        app.playback.auto_dj.enabled,
        &app.playback.queue,
        &app.playlist.visible_track_ids,
        &app.catalog,
    );
}

fn poll_ipc(app: &mut KassetteApp, ctx: &egui::Context) {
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
            app.import_files_with_autoplay(paths, true);
        }
    }
}

fn poll_tray(app: &mut KassetteApp, ctx: &egui::Context) {
    for ta in app.tray.poll_actions() {
        match ta {
            TrayAction::PlayPause => app.toggle_play_pause(),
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
}

fn poll_media_keys(app: &mut KassetteApp) {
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
            _ => {}
        }
    }
}

fn poll_mpv_events(app: &mut KassetteApp, ctx: &egui::Context) {
    let outcome = app.mpv.poll_events();
    for (tid, title) in outcome.stream_titles {
        if let Some(t) = app.catalog.get(tid) {
            let cur_title = rb_titlefmt::resolve_field("title", t).text;
            if cur_title.starts_with("http://") || cur_title.starts_with("https://") {
                app.current_window_title = title.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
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
            if let Some(item) = app.scrobble_tracker.on_stop_or_clear(&app.lastfm) {
                send_scrobble_cmd(app.scrobble_tx.as_ref(), ScrobbleCmd::EnqueueAndFlush(item));
            }
            if let Some(item) = app
                .lb_tracker
                .on_stop_or_clear_enabled(app.listenbrainz.enabled)
            {
                send_lb_cmd(app.lb_tx.as_ref(), LbCmd::EnqueueAndFlush(item));
            }
            if let Some(done) = app.playback.play_tracker.on_stop_or_clear() {
                app.record_completed_play(done);
            }
            app.refresh_active_autoplaylist_if_stale();
            app.log("Stopped playback (Stop After Current).");
        } else {
            app.play_next();
        }
    }
}

fn poll_audio_events(app: &mut KassetteApp, ctx: &egui::Context) {
    while let Ok(evt) = app.audio.events.try_recv() {
        match evt {
            AudioEvent::TrackStarted(tid) => {
                if app.playback.abx_playback_active {
                    continue;
                }
                app.playback.record_history(tid);
                app.ensure_waveform(tid);
                let track_opt = app.get_track(tid).cloned();
                if let Some(ref t) = track_opt {
                    let yt_video = app
                        .yt_session
                        .cached_video_url(tid, &t.path.to_string_lossy())
                        .or_else(|| {
                            let url = t.path.to_string_lossy().into_owned();
                            rb_services::ytdlp::is_youtube_url(&url)
                                .then(|| app.cached_youtube_streams(tid, &url))
                                .flatten()
                                .and_then(|streams| {
                                    let vid = streams.video_url.clone();
                                    app.yt_session.insert_resolved(tid, url, streams);
                                    vid
                                })
                        });
                    app.video_player.start_for_track(t, yt_video.as_deref(), 0);
                }
                app.on_active_track_started(tid, track_opt.as_ref(), None, Some(ctx));
            }
            AudioEvent::StreamMetadata { track_id, title } => {
                if let Some(t) = app.catalog.apply_stream_metadata(track_id, &title)
                    && app.playback.playing_track_id == Some(track_id)
                {
                    if !app.playback.abx_playback_active {
                        if let Some(done) = app.playback.play_tracker.on_stream_metadata(&t) {
                            app.record_completed_play(done);
                        }
                        let tr = app.scrobble_tracker.on_stream_metadata(&t, &app.lastfm);
                        send_scrobble_transition(app.scrobble_tx.as_ref(), tr);
                        let lb_rules = app.lb_scrobble_rules();
                        let lb_tr = app.lb_tracker.on_stream_metadata_rules(&t, lb_rules, false);
                        send_lb_transition(app.lb_tx.as_ref(), lb_tr);
                    }
                    app.sync_discord_presence(app.active_playback_state(), 0, true);
                    app.sync_artist_art_and_window_title(&t, Some(ctx), !app.playback.abx_playback_active);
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
                app.log(format!("Stream now playing: {title}"));
            }
            AudioEvent::TrackFinished(_tid) => {
                if app.playback.on_track_finished_stop_check() {
                    if let Some(item) = app.scrobble_tracker.on_stop_or_clear(&app.lastfm) {
                        send_scrobble_cmd(app.scrobble_tx.as_ref(), ScrobbleCmd::EnqueueAndFlush(item));
                    }
                    if let Some(item) = app
                        .lb_tracker
                        .on_stop_or_clear_enabled(app.listenbrainz.enabled)
                    {
                        send_lb_cmd(app.lb_tx.as_ref(), LbCmd::EnqueueAndFlush(item));
                    }
                    if let Some(done) = app.playback.play_tracker.on_stop_or_clear() {
                        app.record_completed_play(done);
                    }
                    app.video_player.stop();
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

fn tick_filter_debounces(app: &mut KassetteApp, ctx: &egui::Context) {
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
