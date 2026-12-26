use crate::KassetteApp;
use crate::abx::{AbxAction, show_abx_window};
use crate::command_palette::show_command_palette;
use crate::jobs::{
    spawn_converter, spawn_file_ops, spawn_mb_apply, spawn_mb_detail, spawn_mb_search,
};
use crate::modals::{
    MbDialogAction, draw_lastfm_popover, draw_signal_path_popover, show_autoplaylist_dialog,
    show_converter_dialog, show_dr_report_dialog, show_file_ops_dialog, show_musicbrainz_dialog,
    show_open_location_dialog, show_rename_playlist_dialog,
};
use crate::panes::queue::show_queue_window;
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_audio::AudioCommand;
use rb_core::{Playlist, PlaylistId};

pub(crate) fn handle_modals_and_dialogs(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if let Some((edit_idx, name, query)) =
        show_autoplaylist_dialog(ctx, &mut app.modals.autoplaylist, &app.catalog.tracks, tokens)
    {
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

    if let Some((idx, new_name)) =
        show_rename_playlist_dialog(ctx, &mut app.modals.rename_playlist, tokens)
        && let Some(pl) = app.playlist.playlists.get_mut(idx)
    {
        pl.name = new_name;
        app.save_playlist_persist(idx);
    }

    if let Some((base_dir, pattern, tracks)) =
        show_file_ops_dialog(ctx, &mut app.modals.file_ops, &app.bg_tx, tokens)
        && let Some(writer) = app.db_writer.clone()
    {
        app.active_bg_jobs += 1;
        app.log(format!("Running File Operations on {} track(s)...", tracks.len()));
        spawn_file_ops(
            writer,
            base_dir,
            pattern,
            tracks,
            app.bg_tx.clone(),
        );
    }

    if let Some((out_dir, fmt, tracks)) =
        show_converter_dialog(ctx, &mut app.modals.converter, &app.bg_tx, tokens)
    {
        let total = tracks.len();
        app.active_bg_jobs += 1;
        app.converter_progress = Some((0, total));
        app.log(format!("Converting {total} track(s) to {}...", fmt.label()));
        spawn_converter(out_dir, fmt, tracks, app.bg_tx.clone());
    }

    if let Some(mb_act) = show_musicbrainz_dialog(ctx, &mut app.modals.musicbrainz, tokens) {
        match mb_act {
            MbDialogAction::Search { artist, album } => {
                app.modals.musicbrainz.begin_search();
                app.active_bg_jobs += 1;
                spawn_mb_search(artist, album, app.bg_tx.clone());
            }
            MbDialogAction::FetchDetail { mbid, fetch_cover } => {
                app.modals.musicbrainz.begin_detail();
                app.active_bg_jobs += 1;
                spawn_mb_detail(mbid, fetch_cover, app.bg_tx.clone());
            }
            MbDialogAction::Apply {
                tracks,
                release,
                cover_bytes,
                link_only,
            } => {
                if let Some(writer) = app.db_writer.clone() {
                    app.active_bg_jobs += 1;
                    if link_only {
                        app.log(format!(
                            "Linking MusicBrainz release '{}' in DB to {} track(s) (files untouched)...",
                            release.title,
                            tracks.len()
                        ));
                    } else {
                        app.log(format!(
                            "Applying MusicBrainz release '{}' to {} track(s)...",
                            release.title,
                            tracks.len()
                        ));
                    }
                    spawn_mb_apply(
                        app.db_path.clone(),
                        writer,
                        tracks,
                        *release,
                        cover_bytes,
                        link_only,
                        app.bg_tx.clone(),
                    );
                }
            }
        }
    }

    show_dr_report_dialog(ctx, &mut app.modals.dr_report, &app.bg_tx, tokens);
    if let Some(tid) = crate::modals::show_verify_report_dialog(
        ctx,
        &mut app.modals.verify_report,
        &app.bg_tx,
        tokens,
    ) && let Some(track) = app.get_track(tid).cloned()
    {
        app.active_bg_jobs += 1;
        app.log(format!("Computing spectrogram for {}...", track.path.display()));
        crate::jobs::spawn_spectrogram(track, app.bg_tx.clone());
    }
    crate::modals::show_bit_compare_dialog(ctx, &mut app.modals.bit_compare, tokens);
    if let Some(crate::modals::SpectrogramAction::SeekMs(ms)) = crate::modals::show_spectrogram_dialog(
        ctx,
        &mut app.modals.spectrogram,
        app.playback.playing_track_id,
        &app.bg_tx,
        tokens,
    ) {
        app.seek_to_ms(ms);
    }

    if app.modals.signal_path_open {
        let mut sp_open = app.modals.signal_path_open;
        let playing_track = app.playback.playing_track_id.and_then(|id| app.get_track(id));
        let sp = app.audio.metrics.signal_path();
        let dev_label = app.audio_cfg.active_device_label();
        draw_signal_path_popover(
            ctx,
            &mut sp_open,
            playing_track,
            &sp,
            &app.audio_cfg.dsp_order,
            dev_label,
            tokens,
        );
        app.modals.signal_path_open = sp_open;
    }

    draw_lastfm_popover(app, ctx, tokens);

    if let Some((url, title, action)) =
        show_open_location_dialog(ctx, &mut app.modals.open_location, tokens)
    {
        app.execute_open_url_action(&url, title.as_deref(), action);
    }

    if let Some(abx_act) = show_abx_window(
        ctx,
        &mut app.modals.abx,
        app.audio.metrics.state(),
        app.audio.metrics.position_ms(),
        tokens,
    ) {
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

    crate::modals::properties::show_properties_window(app, ctx, tokens);
    crate::modals::show_about_window(ctx, &mut app.modals.about_open, tokens);
    show_queue_window(app, ctx, tokens);
    crate::modals::artwork_fullscreen::show_artwork_fullscreen(app, ctx, tokens);
    show_command_palette(app, ctx, tokens);
}

