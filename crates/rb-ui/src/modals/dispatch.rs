use crate::SondeApp;
use crate::actions::modals::{apply_autoplaylist_submit, apply_sleep_timer_action};
use crate::modals::{
    OpenLocationOutcome, PrefTab, SpectrogramAction, draw_lastfm_popover, draw_signal_path_popover,
    show_about_window, show_autoplaylist_dialog, show_open_location_dialog,
    show_sleep_timer_dialog, show_spectrogram_dialog,
};
use crate::theme::ThemeTokens;
use eframe::egui;

pub(crate) fn handle_modals_and_dialogs(
    app: &mut SondeApp,
    ctx: &egui::Context,
    tokens: &ThemeTokens,
) {
    if let Some((edit_idx, name, query)) =
        show_autoplaylist_dialog(ctx, &mut app.modals.autoplaylist, &app.catalog.tracks, tokens)
    {
        apply_autoplaylist_submit(app, edit_idx, name, query);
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
        app.modals.prefs.tools_installing,
        tokens,
    ) {
        Some(OpenLocationOutcome::Submit {
            urls,
            title,
            action,
        }) => {
            app.execute_open_urls_action(urls, title.as_deref(), action);
        }
        Some(OpenLocationOutcome::OpenSettings) => {
            app.modals.prefs.tab = PrefTab::ExternalTools;
            app.modals.prefs.open = true;
        }
        None => {}
    }

    crate::modals::properties::show_properties_window(app, ctx, tokens);

    if let Some(st_act) =
        show_sleep_timer_dialog(ctx, &mut app.modals.sleep_timer, &app.sleep_timer, tokens)
    {
        apply_sleep_timer_action(app, st_act);
    }

    show_about_window(ctx, &mut app.modals.about_open, tokens);
    crate::modals::artwork_fullscreen::show_artwork_fullscreen(app, ctx, tokens);
}
