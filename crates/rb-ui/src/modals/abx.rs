use crate::abx::{AbxAction, AbxState, AbxTrial};
use crate::i18n::{t, tf};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_core::{PlaybackState, Track};

pub fn show_abx_window(
    ctx: &egui::Context,
    state: &mut AbxState,
    playback_state: PlaybackState,
    current_pos_ms: u64,
    tokens: &ThemeTokens,
) -> Option<AbxAction> {
    if !state.open {
        return None;
    }
    let mut action = None;
    let mut open = state.open;

    let ready = state.track_a.is_some() && state.track_b.is_some();
    if playback_state == PlaybackState::Stopped {
        state.active_slot = None;
    }

    super::show_themed_window(
        ctx,
        t("modals.abx.title"),
        &mut open,
        tokens,
        [460.0, 290.0],
        true,
        None,
        |ui| {
            let label_for = |opt: &Option<Track>| -> String {
                match opt {
                    Some(t) => format!(
                        "{} ({})",
                        t.path.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                        t.audio.codec
                    ),
                    None => t("modals.abx.none_selected").into(),
                }
            };

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(ready, egui::Button::new(t("modals.abx.swap")))
                    .clicked()
                {
                    std::mem::swap(&mut state.track_a, &mut state.track_b);
                    state.trials.clear();
                    state.active_slot = None;
                    state.next_random_x();
                    action = Some(AbxAction::Stop);
                }
                ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                    let a_lbl = label_for(&state.track_a);
                    let b_lbl = label_for(&state.track_b);
                    ui.add(
                        egui::Label::new(tf("modals.abx.track_a", &[("label", &a_lbl)]))
                            .truncate(),
                    );
                    ui.add(
                        egui::Label::new(tf("modals.abx.track_b", &[("label", &b_lbl)]))
                            .truncate(),
                    );
                });
            });
            ui.separator();

            ui.add_enabled_ui(ready, |ui| {
                let seek_pos = if playback_state == PlaybackState::Stopped {
                    0
                } else {
                    current_pos_ms
                };

                let (key_a, key_b, key_x) = if !ctx.egui_wants_keyboard_input() {
                    ctx.input(|i| {
                        (
                            i.key_pressed(egui::Key::A),
                            i.key_pressed(egui::Key::B),
                            i.key_pressed(egui::Key::X),
                        )
                    })
                } else {
                    (false, false, false)
                };

                ui.horizontal_wrapped(|ui| {
                    if (ui
                        .selectable_label(state.active_slot == Some('A'), t("modals.abx.play_a"))
                        .clicked()
                        || key_a)
                        && let Some(ref a) = state.track_a
                    {
                        state.active_slot = Some('A');
                        action = Some(AbxAction::PlaySlot {
                            track: Box::new(a.clone()),
                            seek_ms: seek_pos,
                        });
                    }
                    if (ui
                        .selectable_label(state.active_slot == Some('B'), t("modals.abx.play_b"))
                        .clicked()
                        || key_b)
                        && let Some(ref b) = state.track_b
                    {
                        state.active_slot = Some('B');
                        action = Some(AbxAction::PlaySlot {
                            track: Box::new(b.clone()),
                            seek_ms: seek_pos,
                        });
                    }
                    if ui
                        .selectable_label(state.active_slot == Some('X'), t("modals.abx.play_x"))
                        .clicked()
                        || key_x
                    {
                        let target = if state.current_x_is_b {
                            state.track_b.as_ref()
                        } else {
                            state.track_a.as_ref()
                        };
                        if let Some(t) = target {
                            state.active_slot = Some('X');
                            action = Some(AbxAction::PlaySlot {
                                track: Box::new(t.clone()),
                                seek_ms: seek_pos,
                            });
                        }
                    }
                    if ui.button(t("common.stop")).clicked() {
                        state.active_slot = None;
                        action = Some(AbxAction::Stop);
                    }
                });

                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(t("modals.abx.identify_x"));
                    if ui.button(t("modals.abx.x_is_a")).clicked() {
                        state.trials.push(AbxTrial {
                            x_is_b: state.current_x_is_b,
                            guessed_b: false,
                        });
                        state.next_random_x();
                    }
                    if ui.button(t("modals.abx.x_is_b")).clicked() {
                        state.trials.push(AbxTrial {
                            x_is_b: state.current_x_is_b,
                            guessed_b: true,
                        });
                        state.next_random_x();
                    }
                    if ui.button(t("modals.abx.reset_trials")).clicked() {
                        state.trials.clear();
                        state.next_random_x();
                    }
                });
            });

            ui.separator();
            let total = state.trials.len();
            let correct = state.correct_count();
            let p = state.p_value();
            let correct_s = correct.to_string();
            let total_s = total.to_string();
            let p_s = format!("{p:.4}");
            ui.strong(tf(
                "modals.abx.score_line",
                &[("correct", &correct_s), ("total", &total_s), ("p", &p_s)],
            ));
            if total >= 8 && p < 0.05 {
                ui.colored_label(tokens.success, t("modals.abx.significant"));
            }
        });

    state.open = open;
    action
}

