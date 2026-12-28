use crate::KassetteApp;
use crate::i18n::{Locale, active_locale, t, tf};
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::RichText;
use rb_audio::OutputMode;
use rb_core::{ReplayGainMode, format_duration_ms};
use std::sync::Arc;

fn cached_status_text(app: &mut KassetteApp) -> Arc<str> {
    let Some(tid) = app.playback.playing_track_id else {
        return Arc::from(t("status_bar.ready"));
    };
    let rev = app.catalog.metadata_rev();
    if let Some((c_tid, c_rev, ref text)) = app.caches.status_text
        && c_tid == tid
        && c_rev == rev
    {
        return Arc::clone(text);
    }
    let Some(t_ref) = app.get_track(tid) else {
        return Arc::from(t("status_bar.ready"));
    };
    let text: Arc<str> = Arc::from(app.status_pattern.evaluate(t_ref));
    app.caches.status_text = Some((tid, rev, Arc::clone(&text)));
    text
}

#[derive(Clone)]
struct CachedTrackCountSummary {
    sig: (usize, usize, u64),
    locale: Locale,
    text: String,
}

fn cached_count_summary(app: &KassetteApp, ui: &egui::Ui) -> String {
    let vis_len = app.playlist.visible_track_ids.len();
    let sel_count = app.playlist.selected_rows.len();
    let sel_rev = app.playlist.selected_rows.rev();
    let meta_rev = app.catalog.metadata_rev();
    let sig = (vis_len, sel_count, sel_rev ^ meta_rev.rotate_left(17));
    let locale = active_locale();
    let cache_id = egui::Id::unique("status_count_summary");
    if let Some(hit) = ui.ctx().data(|d| {
        d.get_temp::<CachedTrackCountSummary>(cache_id)
            .filter(|c| c.sig == sig && c.locale == locale)
            .map(|c| c.text)
    }) {
        return hit;
    }
    let text = if sel_count > 0 {
        tf(
            "status_bar.tracks_selected",
            &[
                ("count", &vis_len.to_string()),
                ("selected", &sel_count.to_string()),
                ("duration", &format_duration_ms(app.selected_total_duration_ms())),
            ],
        )
    } else {
        tf("status_bar.tracks_only", &[("count", &vis_len.to_string())])
    };
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            cache_id,
            CachedTrackCountSummary {
                sig,
                locale,
                text: text.clone(),
            },
        );
    });
    text
}

#[derive(Clone, PartialEq, Eq)]
struct SignalPathStatusSig {
    src_rate: u32,
    out_rate: u32,
    out_mode: OutputMode,
    is_bit_perfect: bool,
    resampling_active: bool,
}

#[derive(Clone)]
struct CachedSignalPathStatus {
    sig: SignalPathStatusSig,
    locale: Locale,
    label: String,
}

fn format_khz(rate: u32) -> String {
    if rate.is_multiple_of(1000) {
        format!("{}kHz", rate / 1000)
    } else {
        format!("{:.1}kHz", rate as f32 / 1000.0)
    }
}

fn cached_status_signal_label(
    ui: &egui::Ui,
    sp: &rb_audio::SignalPathSnapshot,
) -> String {
    let sig = SignalPathStatusSig {
        src_rate: sp.source_sample_rate,
        out_rate: sp.output_sample_rate,
        out_mode: sp.output_mode,
        is_bit_perfect: sp.is_bit_perfect,
        resampling_active: sp.resampling_active,
    };
    let locale = active_locale();
    let cache_id = egui::Id::unique("status_bar_signal_path_label");
    if let Some(hit) = ui.ctx().data(|d| {
        d.get_temp::<CachedSignalPathStatus>(cache_id)
            .filter(|c| c.sig == sig && c.locale == locale)
            .map(|c| c.label)
    }) {
        return hit;
    }
    let mode_tag = match sp.output_mode {
        OutputMode::WasapiExclusive => t("status_bar.wasapi_excl"),
        OutputMode::Shared => t("status_bar.shared"),
    };
    let label = if sp.source_sample_rate == 0 {
        format!("{mode_tag} · {}", format_khz(sp.output_sample_rate))
    } else if sp.is_bit_perfect {
        format!(
            "{mode_tag} · {} {}",
            t("status_bar.bit_perfect"),
            format_khz(sp.output_sample_rate)
        )
    } else if sp.resampling_active {
        format!(
            "{mode_tag} · {} -> {}",
            format_khz(sp.source_sample_rate),
            format_khz(sp.output_sample_rate)
        )
    } else {
        format!("{mode_tag} · {}", format_khz(sp.output_sample_rate))
    };
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            cache_id,
            CachedSignalPathStatus {
                sig,
                locale,
                label: label.clone(),
            },
        );
    });
    label
}

pub(crate) fn draw_status_bar(app: &mut KassetteApp, ui: &mut egui::Ui, tokens: &ThemeTokens) {
    let accent = tokens.accent;

    egui::Panel::bottom("status_bar")
        .frame(
            egui::Frame::new()
                .fill(tokens.header_fill(app.appearance.backdrop_rendered))
                .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                .inner_margin(egui::Margin::symmetric(10, 3)),
        )
        .show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let count_summary = cached_count_summary(app, ui);
                let sp = app.audio.metrics.signal_path();
                let sp_label = cached_status_signal_label(ui, &sp);
                let sp_color = if sp.source_sample_rate == 0 {
                    tokens.text_muted
                } else if sp.is_bit_perfect {
                    tokens.success
                } else {
                    accent
                };
                let sp_resp = ui.add(
                    egui::Button::new(RichText::new(sp_label).small().color(sp_color))
                        .frame(false),
                );
                if sp_resp
                    .on_hover_text(t("status_bar.signal_path_tip"))
                    .clicked()
                {
                    app.modals.signal_path_open = !app.modals.signal_path_open;
                }
                let active_tags: [(&str, &str, bool); 4] = [
                    (
                        "RG",
                        t("status_bar.rg_tip"),
                        app.playback.replay_gain_mode != ReplayGainMode::Off,
                    ),
                    (
                        "BS2B",
                        t("status_bar.bs2b_tip"),
                        app.audio_cfg.crossfeed.enabled,
                    ),
                    (
                        "PEQ",
                        t("status_bar.peq_tip"),
                        app.audio_cfg.parametric_eq.enabled
                            && !app.audio_cfg.parametric_eq.bands.is_empty(),
                    ),
                    (
                        "EQ",
                        t("status_bar.eq_tip"),
                        app.audio_cfg.eq_config.enabled,
                    ),
                ];
                let mut any_tag = false;
                for (tag, tip, active) in active_tags {
                    if active {
                        if !any_tag {
                            ui.separator();
                            any_tag = true;
                        }
                        ui.label(RichText::new(tag).small().strong().color(accent))
                            .on_hover_text(tip);
                    }
                }
                if app.services.lastfm.enabled
                    || app.services.lastfm.is_connected()
                    || app.services.lastfm_status.pending_count > 0
                {
                    ui.separator();
                    let (lfm_text, lfm_col, lfm_tip) = if !app.services.lastfm.is_connected() {
                        (
                            t("status_bar.lfm_off").to_string(),
                            tokens.text_muted,
                            t("status_bar.lfm_off_tip"),
                        )
                    } else if app.services.lastfm_status.auth_invalid {
                        (
                            "LFM !".to_string(),
                            tokens.danger,
                            t("status_bar.lfm_expired_tip"),
                        )
                    } else if app.services.lastfm_status.pending_count > 0 {
                        (
                            format!("LFM ({})", app.services.lastfm_status.pending_count),
                            tokens.warn,
                            t("status_bar.lfm_pending_tip"),
                        )
                    } else {
                        (
                            "LFM".to_string(),
                            tokens.success,
                            t("status_bar.lfm_connected_tip"),
                        )
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(lfm_text).small().color(lfm_col))
                                .frame(false),
                        )
                        .on_hover_text(lfm_tip)
                        .clicked()
                    {
                        app.modals.lastfm_popover_open = !app.modals.lastfm_popover_open;
                    }
                }
                ui.separator();
                ui.label(RichText::new(count_summary).small().color(tokens.text_muted));
                if app.playback.stop_after_current {
                    ui.separator();
                    ui.label(
                        RichText::new(t("status_bar.stop_after_current"))
                            .small()
                            .color(tokens.warn),
                    );
                }
                if let Some(ref active_st) = app.sleep_timer.active {
                    ui.separator();
                    let label_txt = match active_st.trigger {
                        crate::scheduler::SleepTrigger::AfterMinutes => {
                            let secs = app
                                .sleep_timer
                                .remaining_secs(std::time::Instant::now())
                                .unwrap_or(0);
                            let tm = format!("{:02}:{:02}", secs / 60, secs % 60);
                            tf("status_bar.sleep_timer_min", &[("time", &tm)])
                        }
                        crate::scheduler::SleepTrigger::EndOfTrack => {
                            t("status_bar.sleep_timer_track").to_owned()
                        }
                        crate::scheduler::SleepTrigger::EndOfAlbum => {
                            t("status_bar.sleep_timer_album").to_owned()
                        }
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(label_txt).small().color(tokens.warn))
                                .frame(false),
                        )
                        .clicked()
                    {
                        app.modals.sleep_timer.open = true;
                    }
                }
                if app.portable_mode {
                    ui.separator();
                    ui.label(RichText::new(t("status_bar.portable")).small().color(tokens.text_muted));
                }
                if let Some(ref werr) = app.watcher_error {
                    ui.separator();
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Watcher !").small().color(tokens.danger),
                            )
                            .frame(false),
                        )
                        .on_hover_text(werr)
                        .clicked()
                    {
                        app.trigger_rescan(Vec::new());
                    }
                }

                // Fill the full remaining left/center span: track audio format first, then let
                // background progress use all leftover horizontal space instead of cramping right.
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let status_text = cached_status_text(app);
                    let snap = app.job_progress.snapshot();
                    let has_progress =
                        snap.is_some() || app.active_bg_jobs > 0 || app.scanning;
                    let audio_max_w = if has_progress {
                        (ui.available_width() * 0.34).clamp(90.0, 260.0)
                    } else {
                        ui.available_width()
                    };
                    let status_resp = ui
                        .scope(|ui| {
                            ui.set_max_width(audio_max_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(status_text.as_ref())
                                        .small()
                                        .color(tokens.text_muted),
                                )
                                .truncate()
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text(t("status_bar.jump_tip"))
                        })
                        .inner;
                    if status_resp.double_clicked()
                        && let Some(row) = app.playback.playing_row_idx
                    {
                        app.select_single_row(row);
                        app.playlist.scroll_to_row = Some((row, Some(egui::Align::Center)));
                    }

                    if let Some(snap) = snap {
                        ui.separator();
                        let extra = if snap.extra_tasks > 0 {
                            format!(" (+{})", snap.extra_tasks)
                        } else {
                            String::new()
                        };
                        if let Some(frac) = snap.primary.fraction {
                            let avail = ui.available_width();
                            let bar_w = (avail * 0.30).clamp(80.0, 220.0).min(avail.max(40.0));
                            let bar_text = snap
                                .primary
                                .count_text
                                .as_deref()
                                .map(|c| format!("{c}{extra}"))
                                .unwrap_or_else(|| format!("{:.0}%{extra}", frac * 100.0));
                            ui.add_sized(
                                [bar_w, 14.0],
                                egui::ProgressBar::new(frac)
                                    .text(RichText::new(bar_text).small())
                                    .fill(accent),
                            );
                        } else {
                            ui.spinner();
                            if let Some(ref c) = snap.primary.count_text {
                                ui.label(
                                    RichText::new(format!("{c}{extra}"))
                                        .small()
                                        .strong()
                                        .color(tokens.accent_text),
                                );
                            }
                        }
                        let summary = if snap.primary.item.is_empty() {
                            snap.primary.label.clone()
                        } else {
                            format!("{}: {}", snap.primary.label, snap.primary.item)
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(&summary).small().color(tokens.text_primary),
                            )
                            .truncate(),
                        )
                        .on_hover_text(summary);
                    } else if app.active_bg_jobs > 0 || app.scanning {
                        ui.separator();
                        ui.spinner();
                        ui.label(
                            RichText::new(tf(
                                "status_bar.working",
                                &[("count", &app.active_bg_jobs.max(1).to_string())],
                            ))
                            .small(),
                        );
                    }
                });
            });
        });
}

