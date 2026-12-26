use crate::i18n::{t, tf};
use crate::scheduler::{SleepAction, SleepTimerState, SleepTrigger};
use crate::theme::ThemeTokens;
use eframe::egui;
use std::time::Instant;

pub struct SleepTimerDialog {
    pub open: bool,
    pub trigger: SleepTrigger,
    pub minutes: u32,
    pub fade_secs: u32,
    pub action: SleepAction,
}

impl Default for SleepTimerDialog {
    fn default() -> Self {
        Self {
            open: false,
            trigger: SleepTrigger::AfterMinutes,
            minutes: 30,
            fade_secs: 20,
            action: SleepAction::StopPlayback,
        }
    }
}

pub(crate) enum SleepTimerDialogAction {
    Start {
        trigger: SleepTrigger,
        minutes: u32,
        fade_secs: u32,
        action: SleepAction,
    },
    Cancel,
}

pub(crate) fn show_sleep_timer_dialog(
    ctx: &egui::Context,
    dlg: &mut SleepTimerDialog,
    timer: &SleepTimerState,
    tokens: &ThemeTokens,
) -> Option<SleepTimerDialogAction> {
    if !dlg.open {
        return None;
    }
    let mut result = None;
    let mut open = dlg.open;
    let mut close_now = false;
    crate::modals::show_themed_window(
        ctx,
        t("modals.sleep_timer.title"),
        &mut open,
        tokens,
        [360.0, 260.0],
        false,
        None,
        |ui| {
            let now = Instant::now();
            if let Some(ref active) = timer.active {
                let status_str = match active.trigger {
                    SleepTrigger::AfterMinutes => {
                        let secs = timer.remaining_secs(now).unwrap_or(0);
                        let time_s = format!("{:02}:{:02}", secs / 60, secs % 60);
                        tf("modals.sleep_timer.active_countdown", &[("time", &time_s)])
                    }
                    SleepTrigger::EndOfTrack => t("modals.sleep_timer.trigger_track").to_owned(),
                    SleepTrigger::EndOfAlbum => t("modals.sleep_timer.trigger_album").to_owned(),
                };
                ui.colored_label(tokens.accent, status_str);
                ui.separator();
            }

            ui.label(t("modals.sleep_timer.trigger_label"));
            ui.horizontal(|ui| {
                ui.radio_value(
                    &mut dlg.trigger,
                    SleepTrigger::AfterMinutes,
                    t("modals.sleep_timer.trigger_minutes"),
                );
                ui.radio_value(
                    &mut dlg.trigger,
                    SleepTrigger::EndOfTrack,
                    t("modals.sleep_timer.trigger_track"),
                );
                ui.radio_value(
                    &mut dlg.trigger,
                    SleepTrigger::EndOfAlbum,
                    t("modals.sleep_timer.trigger_album"),
                );
            });

            if dlg.trigger == SleepTrigger::AfterMinutes {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Slider::new(&mut dlg.minutes, 1..=240)
                            .text(t("modals.sleep_timer.minutes")),
                    );
                });
                ui.horizontal(|ui| {
                    for preset in [15_u32, 30, 45, 60, 90] {
                        if ui.selectable_label(dlg.minutes == preset, format!("{preset}m")).clicked()
                        {
                            dlg.minutes = preset;
                        }
                    }
                });
            }

            ui.add_space(4.0);
            ui.add(
                egui::Slider::new(&mut dlg.fade_secs, 0..=60)
                    .text(t("modals.sleep_timer.fade_secs")),
            );

            ui.add_space(4.0);
            ui.label(t("modals.sleep_timer.action_label"));
            ui.horizontal(|ui| {
                ui.radio_value(
                    &mut dlg.action,
                    SleepAction::StopPlayback,
                    t("modals.sleep_timer.action_stop"),
                );
                ui.radio_value(
                    &mut dlg.action,
                    SleepAction::PausePlayback,
                    t("modals.sleep_timer.action_pause"),
                );
                ui.radio_value(
                    &mut dlg.action,
                    SleepAction::QuitApp,
                    t("modals.sleep_timer.action_quit"),
                );
            });

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(t("modals.sleep_timer.start")).clicked() {
                    result = Some(SleepTimerDialogAction::Start {
                        trigger: dlg.trigger,
                        minutes: dlg.minutes,
                        fade_secs: dlg.fade_secs,
                        action: dlg.action,
                    });
                    close_now = true;
                }
                if timer.is_active() && ui.button(t("modals.sleep_timer.cancel_timer")).clicked() {
                    result = Some(SleepTimerDialogAction::Cancel);
                    close_now = true;
                }
                if ui.button(t("common.close")).clicked() {
                    close_now = true;
                }
            });
        },
    );
    if close_now {
        open = false;
    }
    dlg.open = open;
    result
}

