use crate::KassetteApp;
use crate::actions::modals::{
    apply_abx_action, apply_autoplaylist_submit, apply_discogs_dialog_action,
    apply_masstagger_submit, apply_mb_dialog_action, apply_sleep_timer_action,
    spawn_verify_spectrogram,
};
use crate::command_palette::show_command_palette;
use crate::jobs::{spawn_converter, spawn_file_ops};
use crate::modals::{
    OpenLocationOutcome, PrefTab, SpectrogramAction, draw_lastfm_popover, draw_signal_path_popover,
    show_about_window, show_abx_window, show_autoplaylist_dialog, show_bit_compare_dialog,
    show_converter_dialog, show_discogs_dialog, show_dr_report_dialog, show_file_ops_dialog,
    show_masstagger_dialog, show_musicbrainz_dialog, show_open_location_dialog,
    show_rename_playlist_dialog, show_sleep_timer_dialog, show_spectrogram_dialog,
    show_text_tools_dialog, show_verify_report_dialog,
};
use crate::panes::queue::show_queue_window;
use crate::theme::ThemeTokens;
use eframe::egui;

pub(crate) fn handle_modals_and_dialogs(
    app: &mut KassetteApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if let Some((edit_idx, name, query)) =
        show_autoplaylist_dialog(ctx, &mut app.modals.autoplaylist, &app.catalog.tracks, tokens)
    {
        apply_autoplaylist_submit(app, edit_idx, name, query);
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
        && let Some(writer) = app.db.clone_writer()
    {
        app.active_bg_jobs += 1;
        app.log(format!("Running File Operations on {} track(s)...", tracks.len()));
        spawn_file_ops(writer, base_dir, pattern, tracks, app.bg_tx.clone());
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
        apply_mb_dialog_action(app, mb_act);
    }

    let has_discogs_token = app.services.discogs.has_token();
    if let Some(dg_act) =
        show_discogs_dialog(ctx, &mut app.modals.discogs, has_discogs_token, tokens)
    {
        apply_discogs_dialog_action(app, dg_act);
    }

    show_dr_report_dialog(ctx, &mut app.modals.dr_report, &app.bg_tx, tokens);

    if let Some(tid) =
        show_verify_report_dialog(ctx, &mut app.modals.verify_report, &app.bg_tx, tokens)
    {
        spawn_verify_spectrogram(app, tid);
    }

    show_bit_compare_dialog(ctx, &mut app.modals.bit_compare, tokens);
    show_text_tools_dialog(
        ctx,
        &mut app.modals.text_tools,
        &mut app.text_tool_presets,
        tokens,
    );

    if let Some((tracks, script)) = show_masstagger_dialog(
        ctx,
        &mut app.modals.masstagger,
        &mut app.masstag_scripts,
        tokens,
    ) {
        apply_masstagger_submit(app, tracks, script);
    }

    if let Some(SpectrogramAction::SeekMs(ms)) = show_spectrogram_dialog(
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

    match show_open_location_dialog(
        ctx,
        &mut app.modals.open_location,
        &app.ytdlp,
        app.mpv.is_available(),
        tokens,
    ) {
        Some(OpenLocationOutcome::Submit { url, title, action }) => {
            app.execute_open_url_action(&url, title.as_deref(), action);
        }
        Some(OpenLocationOutcome::OpenSettings) => {
            app.modals.prefs.tab = PrefTab::ExternalTools;
            app.modals.prefs.open = true;
        }
        None => {}
    }

    if let Some(abx_act) = show_abx_window(
        ctx,
        &mut app.modals.abx,
        app.audio.metrics.state(),
        app.audio.metrics.position_ms(),
        tokens,
    ) {
        apply_abx_action(app, abx_act);
    }

    crate::modals::properties::show_properties_window(app, ctx, tokens);

    if let Some(st_act) =
        show_sleep_timer_dialog(ctx, &mut app.modals.sleep_timer, &app.sleep_timer, tokens)
    {
        apply_sleep_timer_action(app, st_act);
    }

    show_about_window(ctx, &mut app.modals.about_open, tokens);
    show_queue_window(app, ctx, tokens);
    crate::modals::artwork_fullscreen::show_artwork_fullscreen(app, ctx, tokens);
    show_command_palette(app, ctx, tokens);
}
