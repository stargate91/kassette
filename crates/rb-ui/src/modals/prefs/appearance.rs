use super::section::pref_section;
use super::{PreferencesState, UiPrefActions};
use crate::i18n::{Locale, t, tf};
use crate::icons::{IconKind, paint_icon};
use crate::theme::{
    DEFAULT_WINDOW_TITLE_FORMAT, NoctaliaLoadStatus, PlayerDockPosition, PlayerDockStyle,
    ThemeConfig, ThemePreset, ThemeTokens, default_noctalia_theme_path,
};
use eframe::egui;
use rb_core::{AudioProperties, ReplayGainInfo, TagMap, Track, TrackId};
use rb_titlefmt::TitleFormat;
use std::path::PathBuf;
use std::sync::OnceLock;

fn sample_preview_track() -> &'static Track {
    static SAMPLE: OnceLock<Track> = OnceLock::new();
    SAMPLE.get_or_init(|| {
        let mut tags = TagMap::new();
        tags.set_single("ARTIST", "Ay Yola");
        tags.set_single("ALBUM ARTIST", "Ay Yola");
        tags.set_single("TITLE", "Homay");
        tags.set_single("ALBUM", "Ural Batyr");
        tags.set_single("TRACKNUMBER", "04");
        tags.set_single("DATE", "2025");
        tags.set_single("GENRE", "Folk Electronic");
        Track {
            id: TrackId(0),
            path: PathBuf::from("04. Ay Yola - Homay.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 28_000_000,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                duration_ms: 244_000,
                sample_rate: 44_100,
                channels: 2,
                codec: "FLAC".into(),
                bit_depth: Some(16),
                bitrate_kbps: Some(976),
            },
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: Some(4),
            play_count: 12,
            in_library: true,
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show_appearance_tab(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut PreferencesState,
    locale: &mut Locale,
    theme: &mut ThemeConfig,
    tokens: &ThemeTokens,
    actions: &mut UiPrefActions,
) {
    let accent = tokens.accent;

    pref_section(ui, tokens, t("prefs.appearance.theme_layout"), |ui| {
        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.language"));
            let prev = *locale;
            egui::ComboBox::from_id_salt("pref_language_combo")
                .selected_text(locale.native_name())
                .show_ui(ui, |ui| {
                    for &loc in Locale::ALL {
                        ui.selectable_value(locale, loc, loc.native_name());
                    }
                });
            if *locale != prev {
                actions.locale_changed = Some(*locale);
            }
        });

        ui.label(t("prefs.appearance.preset"));
        ui.horizontal_wrapped(|ui| {
            for preset in ThemePreset::ALL {
                if ui
                    .selectable_label(theme.preset == preset, preset.label())
                    .clicked()
                {
                    theme.preset = preset;
                    theme.accent_rgb = preset.default_accent();
                    actions.theme_changed = true;
                }
            }
        });
    });

    pref_section(ui, tokens, t("prefs.appearance.layout_scale_heading"), |ui| {
        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.player_dock"));
            if ui
                .radio_value(
                    &mut theme.dock_position,
                    PlayerDockPosition::Bottom,
                    t("prefs.appearance.dock_bottom"),
                )
                .clicked()
            {
                actions.theme_changed = true;
            }
            if ui
                .radio_value(
                    &mut theme.dock_position,
                    PlayerDockPosition::Top,
                    t("prefs.appearance.dock_top"),
                )
                .clicked()
            {
                actions.theme_changed = true;
            }
        });

        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.dock_style"));
            if ui
                .radio_value(
                    &mut theme.dock_style,
                    PlayerDockStyle::Standard,
                    t("prefs.appearance.dock_standard"),
                )
                .clicked()
            {
                actions.theme_changed = true;
            }
            if ui
                .radio_value(
                    &mut theme.dock_style,
                    PlayerDockStyle::Compact,
                    t("prefs.appearance.dock_compact"),
                )
                .clicked()
            {
                actions.theme_changed = true;
            }
        });

        if ui
            .add(
                egui::Slider::new(&mut theme.row_height, 18.0..=34.0)
                    .text(t("prefs.appearance.row_height"))
                    .fixed_decimals(0),
            )
            .changed()
        {
            actions.theme_changed = true;
        }

        ui.horizontal(|ui| {
            let scale_resp = ui.add(
                egui::Slider::new(&mut theme.font_scale, 0.85..=1.4)
                    .text(t("prefs.appearance.ui_scale"))
                    .fixed_decimals(2),
            );
            if scale_resp.dragged() {
                state.pending_scale_commit_at = None;
                ui.label(
                    egui::RichText::new(t("prefs.appearance.release_to_apply"))
                        .small()
                        .weak(),
                );
            } else if scale_resp.drag_stopped() || scale_resp.lost_focus() {
                state.pending_scale_commit_at = None;
                actions.theme_changed = true;
            } else if scale_resp.changed() {
                state.pending_scale_commit_at =
                    Some(std::time::Instant::now() + std::time::Duration::from_millis(160));
            }
            if ui.button("100%").clicked() {
                theme.font_scale = 1.0;
                state.pending_scale_commit_at = None;
                actions.theme_changed = true;
            }
        });
        if let Some(deadline) = state.pending_scale_commit_at {
            let now = std::time::Instant::now();
            if now >= deadline {
                state.pending_scale_commit_at = None;
                actions.theme_changed = true;
            } else {
                ctx.request_repaint_after(deadline - now);
            }
        }
    });

    pref_section(ui, tokens, t("prefs.appearance.accent_glow_heading"), |ui| {
        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.base_accent"));
            let mut c = accent;
            if ui.color_edit_button_srgba(&mut c).changed() {
                theme.accent_rgb = [c.r(), c.g(), c.b()];
                actions.theme_changed = true;
            }
        });
        if ui
            .checkbox(
                &mut theme.adaptive_accent,
                t("prefs.appearance.adaptive_accent"),
            )
            .changed()
        {
            actions.theme_changed = true;
        }
    });

    pref_section(ui, tokens, t("prefs.appearance.noctalia_heading"), |ui| {
        ui.label(
            egui::RichText::new(t("prefs.appearance.noctalia_desc"))
                .small()
                .color(tokens.text_muted),
        );
        if ui
            .checkbox(&mut theme.noctalia_enabled, t("prefs.appearance.noctalia_enable"))
            .changed()
        {
            actions.theme_changed = true;
        }
        ui.add_enabled_ui(theme.noctalia_enabled, |ui| {
            if ui
                .checkbox(
                    &mut theme.noctalia_follow_mode,
                    t("prefs.appearance.noctalia_follow_mode"),
                )
                .changed()
            {
                actions.theme_changed = true;
            }
            if ui
                .checkbox(
                    &mut theme.noctalia_accent_overrides_adaptive,
                    t("prefs.appearance.noctalia_accent_override"),
                )
                .changed()
            {
                actions.theme_changed = true;
            }
            ui.horizontal(|ui| {
                ui.label(t("prefs.appearance.noctalia_path"));
                let mut path_str = theme
                    .noctalia_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let hint = default_noctalia_theme_path()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| t("prefs.appearance.noctalia_path_hint").to_string());
                let avail_w = (ui.available_width() - 140.0).clamp(160.0, 380.0);
                if ui
                    .add_sized(
                        [avail_w, 22.0],
                        egui::TextEdit::singleline(&mut path_str).hint_text(hint),
                    )
                    .changed()
                {
                    let trimmed = path_str.trim();
                    theme.noctalia_path = if trimmed.is_empty() {
                        None
                    } else {
                        Some(PathBuf::from(trimmed))
                    };
                    actions.theme_changed = true;
                }
                if ui.button(t("prefs.appearance.noctalia_reload")).clicked() {
                    actions.noctalia_reload = true;
                }
                if ui
                    .add_enabled(
                        theme.noctalia_path.is_some(),
                        egui::Button::new(t("common.reset")),
                    )
                    .clicked()
                {
                    theme.noctalia_path = None;
                    actions.noctalia_reload = true;
                }
            });
            match &state.noctalia_status {
                NoctaliaLoadStatus::Loaded(p) => {
                    let ps = p.to_string_lossy();
                    ui.label(
                        egui::RichText::new(tf(
                            "prefs.appearance.noctalia_status_loaded",
                            &[("path", &ps)],
                        ))
                        .small()
                        .color(tokens.success),
                    );
                }
                NoctaliaLoadStatus::Missing(p) => {
                    let ps = p.to_string_lossy();
                    ui.label(
                        egui::RichText::new(tf(
                            "prefs.appearance.noctalia_status_missing",
                            &[("path", &ps)],
                        ))
                        .small()
                        .color(tokens.warn),
                    );
                }
                NoctaliaLoadStatus::Error(p, err) => {
                    let ps = p.to_string_lossy();
                    ui.label(
                        egui::RichText::new(tf(
                            "prefs.appearance.noctalia_status_error",
                            &[("path", &ps), ("err", err)],
                        ))
                        .small()
                        .color(tokens.danger),
                    );
                }
                NoctaliaLoadStatus::NoPath => {
                    ui.label(
                        egui::RichText::new(t("prefs.appearance.noctalia_status_no_path"))
                            .small()
                            .color(tokens.warn),
                    );
                }
                NoctaliaLoadStatus::Disabled => {}
            }
        });
    });

    pref_section(ui, tokens, t("prefs.appearance.window_title_heading"), |ui| {
        ui.horizontal(|ui| {
            ui.label(t("prefs.appearance.window_title_format"));
            let avail_w = (ui.available_width() - 96.0).clamp(160.0, 420.0);
            if ui
                .add_sized(
                    [avail_w, 22.0],
                    egui::TextEdit::singleline(&mut theme.window_title_format),
                )
                .changed()
            {
                actions.window_title_changed = true;
            }
            if let Err(err) = TitleFormat::compile(theme.window_title_format.trim())
                && !theme.window_title_format.trim().is_empty()
            {
                let (warn_r, warn_resp) =
                    ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                paint_icon(ui.painter(), warn_r.shrink(1.0), IconKind::Warning, tokens.danger);
                let err_s = err.to_string();
                warn_resp.on_hover_text(tf("prefs.columns.pattern_error", &[("err", &err_s)]));
            }
            if ui
                .add_enabled(
                    theme.window_title_format != DEFAULT_WINDOW_TITLE_FORMAT,
                    egui::Button::new(t("common.reset")),
                )
                .clicked()
            {
                theme.window_title_format = DEFAULT_WINDOW_TITLE_FORMAT.to_string();
                actions.window_title_changed = true;
            }
        });
        let preview_txt = match TitleFormat::compile(theme.window_title_format.trim()) {
            Ok(tf) if !theme.window_title_format.trim().is_empty() => {
                tf.evaluate(sample_preview_track())
            }
            _ => String::new(),
        };
        if !preview_txt.is_empty() {
            ui.label(
                egui::RichText::new(tf("prefs.appearance.window_title_preview", &[("val", &preview_txt)]))
                    .small()
                    .color(tokens.accent_text),
            );
        }
        ui.label(
            egui::RichText::new(t("prefs.appearance.window_title_hint"))
                .small()
                .color(tokens.text_muted),
        );
    });
}
