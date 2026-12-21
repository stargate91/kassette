use eframe::egui;
use rb_audio::OutputMode;
use rb_audio::dsp::{
    CrossfeedConfig, DownmixMode, DspKind, EQ_BAND_CENTERS_HZ, EqConfig, ParametricBand,
    ParametricEqConfig, ParametricFilterKind, SkipSilenceConfig, TrackCrossfadeConfig,
};
use rb_core::{PlaybackOrder, ReplayGainMode};
use rb_titlefmt::TitleFormat;
use std::path::PathBuf;

use crate::ColumnSpec;
use crate::icons::{IconKind, icon_button, paint_icon};
use crate::shortcuts::{ShortcutAction, ShortcutCombo, capture_pressed_combo, default_shortcuts};
use crate::theme::{PlayerDockPosition, ThemeConfig, ThemePreset, ThemeTokens};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrefTab {
    #[default]
    Playback,
    Equalizer,
    Columns,
    Appearance,
    Shortcuts,
    Library,
}

#[derive(Default)]
pub struct PreferencesState {
    pub open: bool,
    pub tab: PrefTab,
    pub available_devices: Vec<String>,
    pub new_col_title: String,
    pub new_col_pattern: String,
    pub pending_scale_commit_at: Option<std::time::Instant>,
    pub capturing_shortcut: Option<ShortcutAction>,
    pub peq_import_error: Option<String>,
}

#[derive(Default)]
pub struct PrefActions {
    pub set_output_config: Option<(Option<String>, OutputMode)>,
    pub eq_changed: bool,
    pub peq_changed: bool,
    pub crossfeed_changed: bool,
    pub skip_silence_changed: bool,
    pub downmix_changed: bool,
    pub dsp_order_changed: bool,
    pub limiter_changed: bool,
    pub track_crossfade_changed: bool,
    pub columns_changed: bool,
    pub theme_changed: bool,
    pub import_autoeq: bool,
    pub pick_add_root: bool,
    pub remove_root: Option<PathBuf>,
    pub rescan_now: bool,
}

pub struct PrefWindowArgs<'a> {
    pub selected_device: &'a mut Option<String>,
    pub output_mode: &'a mut OutputMode,
    pub replay_gain_mode: &'a mut ReplayGainMode,
    pub rg_preamp_db: &'a mut f32,
    pub rg_prevent_clipping: &'a mut bool,
    pub playback_order: &'a mut PlaybackOrder,
    pub eq_config: &'a mut EqConfig,
    pub peq_config: &'a mut ParametricEqConfig,
    pub crossfeed: &'a mut CrossfeedConfig,
    pub skip_silence: &'a mut SkipSilenceConfig,
    pub downmix_mode: &'a mut DownmixMode,
    pub dsp_order: &'a mut Vec<DspKind>,
    pub limiter_enabled: &'a mut bool,
    pub track_crossfade: &'a mut TrackCrossfadeConfig,
    pub columns: &'a mut Vec<ColumnSpec>,
    pub theme: &'a mut ThemeConfig,
    pub shortcuts: &'a mut std::collections::BTreeMap<ShortcutAction, ShortcutCombo>,
    pub roots: &'a [PathBuf],
}

pub fn show_preferences_window(
    ctx: &egui::Context,
    state: &mut PreferencesState,
    args: PrefWindowArgs<'_>,
    tokens: &ThemeTokens,
) -> PrefActions {
    let PrefWindowArgs {
        selected_device,
        output_mode,
        replay_gain_mode,
        rg_preamp_db,
        rg_prevent_clipping,
        playback_order,
        eq_config,
        peq_config,
        crossfeed,
        skip_silence,
        downmix_mode,
        dsp_order,
        limiter_enabled,
        track_crossfade,
        columns,
        theme,
        shortcuts,
        roots,
    } = args;
    let mut actions = PrefActions::default();
    if !state.open {
        return actions;
    }

    let accent = tokens.accent;
    let mut open = state.open;
    egui::Window::new("Preferences")
        .open(&mut open)
        .default_size([590.0, 440.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut state.tab, PrefTab::Playback, "Playback & Output");
                ui.selectable_value(&mut state.tab, PrefTab::Equalizer, "Equalizer (DSP)");
                ui.selectable_value(&mut state.tab, PrefTab::Columns, "Playlist Columns");
                ui.selectable_value(&mut state.tab, PrefTab::Appearance, "Appearance");
                ui.selectable_value(&mut state.tab, PrefTab::Shortcuts, "Shortcuts");
                ui.selectable_value(&mut state.tab, PrefTab::Library, "Media Library");
            });
            ui.separator();

            match state.tab {
                PrefTab::Playback => {
                    ui.heading("Output Device");
                    ui.horizontal(|ui| {
                        let current_label = selected_device
                            .as_deref()
                            .unwrap_or("System Default");
                        let combo_w = (ui.available_width() - 80.0).clamp(140.0, 360.0);
                        egui::ComboBox::from_id_salt("output_device_combo")
                            .selected_text(current_label)
                            .width(combo_w)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(selected_device.is_none(), "System Default")
                                    .clicked()
                                {
                                    *selected_device = None;
                                    actions.set_output_config = Some((None, *output_mode));
                                }
                                for dev in &state.available_devices {
                                    let is_sel = selected_device.as_deref() == Some(dev.as_str());
                                    if ui.selectable_label(is_sel, dev).clicked() {
                                        *selected_device = Some(dev.clone());
                                        actions.set_output_config =
                                            Some((Some(dev.clone()), *output_mode));
                                    }
                                }
                            });
                        if ui.button("Refresh").clicked() {
                            state.available_devices = rb_audio::list_output_devices();
                        }
                    });
                    #[cfg(target_os = "windows")]
                    ui.horizontal(|ui| {
                        ui.label("Output Mode:");
                        if ui
                            .radio_value(output_mode, OutputMode::Shared, "Shared (Mixer)")
                            .clicked()
                        {
                            actions.set_output_config =
                                Some((selected_device.clone(), OutputMode::Shared));
                        }
                        if ui
                            .radio_value(
                                output_mode,
                                OutputMode::WasapiExclusive,
                                "WASAPI Exclusive (Bit-Perfect)",
                            )
                            .clicked()
                        {
                            actions.set_output_config =
                                Some((selected_device.clone(), OutputMode::WasapiExclusive));
                        }
                    });
                    #[cfg(not(target_os = "windows"))]
                    let _ = output_mode;

                    ui.add_space(12.0);
                    ui.heading("ReplayGain");
                    ui.horizontal(|ui| {
                        ui.label("Mode:");
                        ui.radio_value(replay_gain_mode, ReplayGainMode::Off, "Off");
                        ui.radio_value(replay_gain_mode, ReplayGainMode::Track, "Track");
                        ui.radio_value(replay_gain_mode, ReplayGainMode::Album, "Album");
                    });
                    ui.add(
                        egui::Slider::new(rg_preamp_db, -12.0..=12.0)
                            .text("Preamp (dB)")
                            .fixed_decimals(1),
                    );
                    ui.checkbox(rg_prevent_clipping, "Prevent clipping according to peak");

                    ui.add_space(12.0);
                    ui.heading("Playback Order");
                    ui.horizontal_wrapped(|ui| {
                        for ord in PlaybackOrder::ALL {
                            ui.radio_value(playback_order, ord, ord.label());
                        }
                    });

                    ui.add_space(12.0);
                    ui.heading("Track Crossfade");
                    if ui
                        .checkbox(
                            &mut track_crossfade.enabled,
                            "Enable smooth equal-power crossfade between tracks",
                        )
                        .changed()
                    {
                        actions.track_crossfade_changed = true;
                    }
                    ui.add_enabled_ui(track_crossfade.enabled, |ui| {
                        let mut secs = track_crossfade.duration_ms as f32 / 1000.0;
                        if ui
                            .add(
                                egui::Slider::new(&mut secs, 0.5..=10.0)
                                    .text("Duration (s)")
                                    .fixed_decimals(1),
                            )
                            .changed()
                        {
                            track_crossfade.duration_ms = (secs * 1000.0).round() as u32;
                            actions.track_crossfade_changed = true;
                        }
                        if ui
                            .checkbox(
                                &mut track_crossfade.skip_same_album,
                                "Preserve gapless playback on consecutive tracks from the same album",
                            )
                            .changed()
                        {
                            actions.track_crossfade_changed = true;
                        }
                    });
                }

                PrefTab::Equalizer => {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut eq_config.enabled, "Enable 10-Band Equalizer").changed() {
                            actions.eq_changed = true;
                        }
                        if ui.button("Flat").clicked() {
                            *eq_config = EqConfig::preset_flat();
                            actions.eq_changed = true;
                        }
                        if ui.button("Rock").clicked() {
                            *eq_config = EqConfig::preset_rock();
                            actions.eq_changed = true;
                        }
                        if ui.button("Bass Boost").clicked() {
                            *eq_config = EqConfig::preset_bass_boost();
                            actions.eq_changed = true;
                        }
                        if ui.button("Vocal").clicked() {
                            *eq_config = EqConfig::preset_vocal();
                            actions.eq_changed = true;
                        }
                    });
                    if ui
                        .add(
                            egui::Slider::new(&mut eq_config.preamp_db, -12.0..=12.0)
                                .text("Preamp (dB)")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        actions.eq_changed = true;
                    }
                    ui.separator();

                    egui::ScrollArea::horizontal()
                        .id_salt("eq_bands_hscroll")
                        .show(ui, |ui| {
                            let n = EQ_BAND_CENTERS_HZ.len() as f32;
                            let spacing_x = ui.spacing().item_spacing.x;
                            let col_w = ((ui.available_width() - spacing_x * (n - 1.0)) / n)
                                .clamp(36.0, 48.0);
                            ui.horizontal(|ui| {
                                for (i, &freq) in EQ_BAND_CENTERS_HZ.iter().enumerate() {
                                    ui.vertical(|ui| {
                                        ui.set_width(col_w);
                                        let resp = ui.add(
                                            egui::Slider::new(&mut eq_config.bands_db[i], -12.0..=12.0)
                                                .vertical()
                                                .show_value(false),
                                        );
                                        if resp.changed() {
                                            actions.eq_changed = true;
                                        }
                                        let lbl = if freq >= 1000.0 {
                                            format!("{}k", (freq / 1000.0) as u32)
                                        } else {
                                            format!("{}", freq as u32)
                                        };
                                        ui.label(egui::RichText::new(lbl).small());
                                        ui.label(
                                            egui::RichText::new(format!("{:+.1}", eq_config.bands_db[i]))
                                                .small()
                                                .weak(),
                                        );
                                    });
                                }
                            });
                        });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui
                            .checkbox(&mut peq_config.enabled, "Enable Parametric EQ (AutoEQ / Peace)")
                            .changed()
                        {
                            actions.peq_changed = true;
                        }
                        if ui.button("Import AutoEQ (.txt)...").clicked() {
                            actions.import_autoeq = true;
                        }
                        if ui.button("+ Band").clicked() {
                            peq_config.bands.push(ParametricBand::default());
                            actions.peq_changed = true;
                        }
                        if !peq_config.bands.is_empty() && ui.button("Clear").clicked() {
                            peq_config.bands.clear();
                            actions.peq_changed = true;
                        }
                    });
                    if let Some(ref err) = state.peq_import_error {
                        ui.colored_label(tokens.danger, err);
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut peq_config.preamp_db, -24.0..=24.0)
                                .text("PEQ Preamp (dB)")
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        actions.peq_changed = true;
                    }
                    if !peq_config.bands.is_empty() {
                        let mut remove_idx = None;
                        egui::ScrollArea::vertical()
                            .id_salt("peq_bands_scroll")
                            .max_height(130.0)
                            .show(ui, |ui| {
                                for (idx, band) in peq_config.bands.iter_mut().enumerate() {
                                    ui.horizontal(|ui| {
                                        if ui.checkbox(&mut band.enabled, "").changed() {
                                            actions.peq_changed = true;
                                        }
                                        if ui.small_button(band.kind.label()).clicked() {
                                            band.kind = match band.kind {
                                                ParametricFilterKind::Peaking => ParametricFilterKind::LowShelf,
                                                ParametricFilterKind::LowShelf => ParametricFilterKind::HighShelf,
                                                ParametricFilterKind::HighShelf => ParametricFilterKind::Peaking,
                                            };
                                            actions.peq_changed = true;
                                        }
                                        ui.label("Fc");
                                        if ui
                                            .add(
                                                egui::DragValue::new(&mut band.freq_hz)
                                                    .range(10.0..=22000.0)
                                                    .speed(10.0)
                                                    .suffix(" Hz"),
                                            )
                                            .changed()
                                        {
                                            actions.peq_changed = true;
                                        }
                                        ui.label("Gain");
                                        if ui
                                            .add(
                                                egui::DragValue::new(&mut band.gain_db)
                                                    .range(-24.0..=24.0)
                                                    .speed(0.1)
                                                    .suffix(" dB"),
                                            )
                                            .changed()
                                        {
                                            actions.peq_changed = true;
                                        }
                                        ui.label("Q");
                                        if ui
                                            .add(
                                                egui::DragValue::new(&mut band.q)
                                                    .range(0.1..=20.0)
                                                    .speed(0.05),
                                            )
                                            .changed()
                                        {
                                            actions.peq_changed = true;
                                        }
                                        if icon_button(
                                            ui,
                                            IconKind::Close,
                                            egui::vec2(18.0, 18.0),
                                            "Remove Band",
                                            false,
                                            tokens.danger,
                                        )
                                        .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                    });
                                }
                            });
                        if let Some(rm) = remove_idx {
                            peq_config.bands.remove(rm);
                            actions.peq_changed = true;
                        }
                    }
                    ui.separator();
                    ui.strong("DSP Chain (Crossfeed & Peak Limiter)");
                    if ui
                        .checkbox(
                            limiter_enabled,
                            "Enable Soft Peak Limiter (tames overs above -0.5 dBFS)",
                        )
                        .changed()
                    {
                        actions.limiter_changed = true;
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .checkbox(
                                &mut crossfeed.enabled,
                                "Enable BS2B Headphone Crossfeed",
                            )
                            .changed()
                        {
                            actions.crossfeed_changed = true;
                        }
                        if ui.button("Default").clicked() {
                            crossfeed.cutoff_hz = 700.0;
                            crossfeed.feed_db = 4.5;
                            actions.crossfeed_changed = true;
                        }
                        if ui.button("C.Moy").clicked() {
                            crossfeed.cutoff_hz = 700.0;
                            crossfeed.feed_db = 6.0;
                            actions.crossfeed_changed = true;
                        }
                        if ui.button("Jan Meier").clicked() {
                            crossfeed.cutoff_hz = 650.0;
                            crossfeed.feed_db = 9.5;
                            actions.crossfeed_changed = true;
                        }
                    });
                    ui.add_enabled_ui(crossfeed.enabled, |ui| {
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Slider::new(&mut crossfeed.cutoff_hz, 200.0..=1500.0)
                                        .text("Cutoff (Hz)")
                                        .fixed_decimals(0),
                                )
                                .changed()
                            {
                                actions.crossfeed_changed = true;
                            }
                            if ui
                                .add(
                                    egui::Slider::new(&mut crossfeed.feed_db, 1.0..=15.0)
                                        .text("Feed (dB)")
                                        .fixed_decimals(1),
                                )
                                .changed()
                            {
                                actions.crossfeed_changed = true;
                            }
                        });
                    });
                    ui.separator();

                    ui.strong("Skip Silence & Channel Mixer");
                    if ui
                        .checkbox(&mut skip_silence.enabled, "Skip Sustained Digital Silence")
                        .changed()
                    {
                        actions.skip_silence_changed = true;
                    }
                    ui.add_enabled_ui(skip_silence.enabled, |ui| {
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Slider::new(&mut skip_silence.threshold_db, -80.0..=-18.0)
                                        .text("Threshold (dBFS)")
                                        .fixed_decimals(0),
                                )
                                .changed()
                            {
                                actions.skip_silence_changed = true;
                            }
                            if ui
                                .add(
                                    egui::Slider::new(&mut skip_silence.min_silence_ms, 50..=3000)
                                        .text("Min ms"),
                                )
                                .changed()
                            {
                                actions.skip_silence_changed = true;
                            }
                        });
                    });

                    ui.horizontal(|ui| {
                        ui.label("Channel Mode:");
                        for mode in [DownmixMode::Off, DownmixMode::MonoFold, DownmixMode::SwapChannels] {
                            if ui.radio_value(downmix_mode, mode, mode.label()).changed() {
                                actions.downmix_changed = true;
                            }
                        }
                    });
                    ui.separator();

                    ui.horizontal(|ui| {
                        ui.strong("DSP Processing Order");
                        if ui.small_button("Reset Order").clicked() {
                            *dsp_order = DspKind::DEFAULT_ORDER.to_vec();
                            actions.dsp_order_changed = true;
                        }
                    });
                    let len = dsp_order.len();
                    let mut swap_idx: Option<(usize, usize)> = None;
                    for (idx, kind) in dsp_order.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled_ui(idx > 0, |ui| {
                                    icon_button(ui, IconKind::ChevronUp, egui::vec2(20.0, 20.0), "Move Up", false, accent)
                                })
                                .inner
                                .clicked()
                            {
                                swap_idx = Some((idx, idx - 1));
                            }
                            if ui
                                .add_enabled_ui(idx + 1 < len, |ui| {
                                    icon_button(ui, IconKind::ChevronDown, egui::vec2(20.0, 20.0), "Move Down", false, accent)
                                })
                                .inner
                                .clicked()
                            {
                                swap_idx = Some((idx, idx + 1));
                            }
                            ui.label(format!("{}. {}", idx + 1, kind.label()));
                        });
                    }
                    if let Some((a, b)) = swap_idx {
                        dsp_order.swap(a, b);
                        actions.dsp_order_changed = true;
                    }
                }

                PrefTab::Columns => {
                    ui.label("Configure custom Title Formatting columns (column 0 is always Playing indicator):");
                    ui.separator();
                    let mut remove_idx: Option<usize> = None;
                    let mut swap_indices: Option<(usize, usize)> = None;
                    let col_count = columns.len();
                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        for (i, col) in columns.iter_mut().enumerate().skip(1) {
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled_ui(i > 1, |ui| {
                                        icon_button(ui, IconKind::ChevronUp, egui::vec2(20.0, 20.0), "Move Left", false, accent)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    swap_indices = Some((i, i - 1));
                                }
                                if ui
                                    .add_enabled_ui(i + 1 < col_count, |ui| {
                                        icon_button(ui, IconKind::ChevronDown, egui::vec2(20.0, 20.0), "Move Right", false, accent)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    swap_indices = Some((i, i + 1));
                                }
                                let row_avail = ui.available_width();
                                let fixed_tail = 148.0;
                                let fields_w = (row_avail - fixed_tail).max(120.0);
                                let title_w = (fields_w * 0.30).clamp(64.0, 115.0);
                                let pat_w = (fields_w - title_w - 8.0).clamp(80.0, 240.0);
                                if ui
                                    .add_sized([title_w, 20.0], egui::TextEdit::singleline(&mut col.title))
                                    .changed()
                                {
                                    actions.columns_changed = true;
                                }
                                let pat_resp = ui.add_sized(
                                    [pat_w, 20.0],
                                    egui::TextEdit::singleline(&mut col.pattern),
                                );
                                if pat_resp.changed() {
                                    actions.columns_changed = true;
                                }
                                if !col.pattern.is_empty()
                                    && let Err(err) = TitleFormat::compile(&col.pattern)
                                {
                                    let (warn_r, warn_resp) = ui.allocate_exact_size(
                                        egui::vec2(14.0, 14.0),
                                        egui::Sense::hover(),
                                    );
                                    paint_icon(
                                        ui.painter(),
                                        warn_r.shrink(1.0),
                                        IconKind::Warning,
                                        tokens.danger,
                                    );
                                    warn_resp.on_hover_text(format!("Pattern error: {err}"));
                                }
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut col.width)
                                            .range(24.0..=600.0)
                                            .suffix("px"),
                                    )
                                    .changed()
                                {
                                    actions.columns_changed = true;
                                }
                                if ui.button("Remove").clicked() {
                                    remove_idx = Some(i);
                                }
                            });
                        }
                    });
                    if let Some((a, b)) = swap_indices {
                        columns.swap(a, b);
                        actions.columns_changed = true;
                    }
                    if let Some(idx) = remove_idx {
                        columns.remove(idx);
                        actions.columns_changed = true;
                    }
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        let avail = ui.available_width();
                        let title_w = (avail * 0.24).clamp(80.0, 120.0);
                        let pat_w = (avail - title_w - 105.0).clamp(110.0, 280.0);
                        ui.add_sized(
                            [title_w, 20.0],
                            egui::TextEdit::singleline(&mut state.new_col_title).hint_text("Title"),
                        );
                        ui.add_sized(
                            [pat_w, 20.0],
                            egui::TextEdit::singleline(&mut state.new_col_pattern)
                                .hint_text("%genre% / %date%"),
                        );
                        let new_valid = state.new_col_pattern.is_empty()
                            || TitleFormat::compile(&state.new_col_pattern).is_ok();
                        let can_add = !state.new_col_title.trim().is_empty() && new_valid;
                        if ui.add_enabled(can_add, egui::Button::new("Add Column")).clicked() {
                            columns.push(ColumnSpec {
                                title: std::mem::take(&mut state.new_col_title),
                                pattern: std::mem::take(&mut state.new_col_pattern),
                                width: 140.0,
                            });
                            actions.columns_changed = true;
                        }
                    });
                    if !state.new_col_pattern.is_empty()
                        && let Err(err) = TitleFormat::compile(&state.new_col_pattern)
                    {
                        ui.colored_label(
                            tokens.danger,
                            format!("Pattern error: {err}"),
                        );
                    }
                }

                PrefTab::Appearance => {
                    ui.heading("Theme & Layout");
                    ui.label("Preset:");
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
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Player Dock:");
                        if ui
                            .radio_value(&mut theme.dock_position, PlayerDockPosition::Bottom, "Bottom")
                            .clicked()
                        {
                            actions.theme_changed = true;
                        }
                        if ui
                            .radio_value(&mut theme.dock_position, PlayerDockPosition::Top, "Top")
                            .clicked()
                        {
                            actions.theme_changed = true;
                        }
                    });
                    if ui
                        .add(
                            egui::Slider::new(&mut theme.row_height, 18.0..=34.0)
                                .text("Playlist Row Height (px)")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        actions.theme_changed = true;
                    }
                    ui.horizontal(|ui| {
                        let scale_resp = ui.add(
                            egui::Slider::new(&mut theme.font_scale, 0.85..=1.4)
                                .text("UI Scale")
                                .fixed_decimals(2),
                        );
                        if scale_resp.dragged() {
                            state.pending_scale_commit_at = None;
                            ui.label(egui::RichText::new("(release to apply)").small().weak());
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
                    ui.horizontal(|ui| {
                        ui.label("Base Accent Color:");
                        let mut c = accent;
                        if ui.color_edit_button_srgba(&mut c).changed() {
                            theme.accent_rgb = [c.r(), c.g(), c.b()];
                            actions.theme_changed = true;
                        }
                    });
                    if ui
                        .checkbox(
                            &mut theme.adaptive_accent,
                            "Adaptive Accent (extract vibrant color from playing album art)",
                        )
                        .changed()
                    {
                        actions.theme_changed = true;
                    }
                }

                PrefTab::Shortcuts => {
                    if let Some(target_act) = state.capturing_shortcut {
                        let cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                        if cancel {
                            state.capturing_shortcut = None;
                        } else if let Some(combo) = ctx.input(capture_pressed_combo) {
                            shortcuts.insert(target_act, combo);
                            state.capturing_shortcut = None;
                        }
                    }

                    ui.horizontal(|ui| {
                        ui.label("Click Rebind and press any key combination (Esc to cancel).");
                        if ui.button("Reset Defaults").clicked() {
                            *shortcuts = default_shortcuts();
                            state.capturing_shortcut = None;
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        egui::Grid::new("shortcuts_grid")
                            .num_columns(3)
                            .striped(true)
                            .show(ui, |ui| {
                                for act in ShortcutAction::ALL {
                                    ui.label(act.label());
                                    let is_cap = state.capturing_shortcut == Some(act);
                                    let binding_txt = if is_cap {
                                        "Press key...".to_string()
                                    } else {
                                        shortcuts
                                            .get(&act)
                                            .map(ShortcutCombo::display)
                                            .unwrap_or_else(|| "Unbound".into())
                                    };
                                    ui.monospace(binding_txt);
                                    if ui
                                        .button(if is_cap { "Cancel" } else { "Rebind" })
                                        .clicked()
                                    {
                                        state.capturing_shortcut =
                                            if is_cap { None } else { Some(act) };
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                }

                PrefTab::Library => {
                    ui.horizontal(|ui| {
                        if ui.button("Add Music Folder...").clicked() {
                            actions.pick_add_root = true;
                        }
                        if ui.button("Rescan Library Now").clicked() {
                            actions.rescan_now = true;
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for r in roots {
                            ui.horizontal(|ui| {
                                ui.label(r.to_string_lossy().as_ref());
                                if ui.button("Remove").clicked() {
                                    actions.remove_root = Some(r.clone());
                                }
                            });
                        }
                    });
                }
            }
        });

    state.open = open;
    actions
}

