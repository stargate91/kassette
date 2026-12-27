use crate::KassetteApp;
use crate::actions::modals::{
    apply_abx_action, apply_autoplaylist_submit, apply_sleep_timer_action, spawn_verify_spectrogram,
};
use crate::command_palette::show_command_palette;
use crate::jobs::spawn_converter;
use crate::modals::{
    OpenLocationOutcome, PrefTab, SpectrogramAction, draw_lastfm_popover, draw_signal_path_popover,
    show_about_window, show_abx_window, show_autoplaylist_dialog, show_bit_compare_dialog,
    show_converter_dialog, show_dr_report_dialog, show_open_location_dialog,
    show_rename_playlist_dialog, show_sleep_timer_dialog, show_spectrogram_dialog,
    show_text_tools_dialog, show_verify_report_dialog,
};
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

    if let Some((out_dir, fmt, tracks)) =
        show_converter_dialog(ctx, &mut app.modals.converter, &app.bg_tx, tokens)
    {
        let total = tracks.len();
        app.active_bg_jobs += 1;
        app.converter_progress = Some((0, total));
        app.log(format!("Converting {total} track(s) to {}...", fmt.label()));
        spawn_converter(out_dir, fmt, tracks, app.bg_tx.clone());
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
    crate::modals::artwork_fullscreen::show_artwork_fullscreen(app, ctx, tokens);
    show_command_palette(app, ctx, tokens);
}
