use crate::KassetteApp;
use crate::jobs::{ScrobbleCmd, send_scrobble_cmd, send_scrobble_transition};
use crate::library_watcher::WatcherAction;
use crate::tray::TrayAction;
use eframe::egui;
use rb_audio::{AudioCommand, AudioEvent};
use rb_core::PlaybackState;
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
    app.os_media
        .sync_playback(st, app.active_position_ms());

    tick_filter_debounces(app, ctx);

    if let Some(action) = app.watcher_state.poll() {
        match action {
            WatcherAction::FullRescan => app.trigger_rescan(Vec::new()),
            WatcherAction::Incremental(paths) => app.trigger_incremental_library_scan(paths),
        }
    }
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
                app.refresh_active_autoplaylist_if_stale();
                app.playback.record_history(tid);
                app.playback
                    .on_track_started(tid, &app.playlist.visible_track_ids);
                if app.playback.cursor_follows_playback
                    && app.playback.library_play_tracks.is_empty()
                    && let Some(row) = app.playback.playing_row_idx
                {
                    app.playlist.scroll_to_row = Some((row, None));
                }
                app.lyrics.last_scrolled = None;
                app.ensure_waveform(tid);
                app.ensure_dock_artwork(tid);
                if let Some(t) = app.get_track(tid).cloned() {
                    let yt_video = app
                        .resolved_youtube
                        .get(&tid)
                        .and_then(|(u, _, st)| {
                            (u == &t.path.to_string_lossy())
                                .then(|| st.video_url.clone())
                                .flatten()
                        })
                        .or_else(|| {
                            let url = t.path.to_string_lossy().into_owned();
                            rb_services::ytdlp::is_youtube_url(&url)
                                .then(|| app.cached_youtube_streams(tid, &url))
                                .flatten()
                                .and_then(|streams| {
                                    let vid = streams.video_url.clone();
                                    app.resolved_youtube.insert(
                                        tid,
                                        (url, Instant::now(), streams),
                                    );
                                    vid
                                })
                        });
                    app.video_player.start_for_track(&t, yt_video.as_deref(), 0);
                    if let Some(done) = app.playback.play_tracker.on_track_started(&t) {
                        app.record_completed_play(done);
                    }
                    let tr = app.scrobble_tracker.on_track_started(&t, &app.lastfm);
                    send_scrobble_transition(app.scrobble_tx.as_ref(), tr);
                    if app.theme.auto_fetch_artist_art
                        && let Some(artist) = rb_library::artist_art::primary_artist_for_art(&t)
                        && app.artist_art.resolve(&artist, Some(&t)).is_empty()
                    {
                        app.trigger_fetch_artist_art(artist, true);
                    }
                    let title_win = app.window_title_pattern.evaluate(&t);
                    app.current_window_title = title_win.clone();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Title(title_win));
                    let title = rb_titlefmt::resolve_field("title", &t).text;
                    let artist = rb_titlefmt::resolve_field("artist", &t).text;
                    let album = rb_titlefmt::resolve_field("album", &t).text;
                    app.os_media.notify_track_started(
                        Some(&title),
                        Some(&artist),
                        (!album.is_empty()).then_some(album.as_str()),
                        t.effective_duration_ms(),
                    );
                }
                app.queue_next_track();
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
                        if app.theme.auto_fetch_artist_art
                            && let Some(artist) = rb_library::artist_art::primary_artist_for_art(&t)
                            && app.artist_art.resolve(&artist, Some(&t)).is_empty()
                        {
                            app.trigger_fetch_artist_art(artist, true);
                        }
                    }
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
                app.log(format!("Stream now playing: {title}"));
            }
            AudioEvent::TrackFinished(_tid) => {
                if app.playback.on_track_finished_stop_check() {
                    if let Some(item) = app.scrobble_tracker.on_stop_or_clear(&app.lastfm) {
                        send_scrobble_cmd(app.scrobble_tx.as_ref(), ScrobbleCmd::EnqueueAndFlush(item));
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
