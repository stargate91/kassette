pub mod about;
pub mod artwork_fullscreen;
pub mod dispatch;
mod lastfm_popover;
pub mod open_location;
pub mod playlist_dialogs;
pub mod prefs;
pub mod properties;
pub mod scheduler;
pub mod signal_path;
pub mod spectrogram;

pub(crate) use about::show_about_window;
pub(crate) use dispatch::handle_modals_and_dialogs;
pub use spectrogram::{SpectrogramAction, SpectrogramDialog, show_spectrogram_dialog};
pub(crate) use lastfm_popover::draw_lastfm_popover;
pub use open_location::{
    OpenLocationAction, OpenLocationDialog, OpenLocationOutcome, show_open_location_dialog,
};
pub use playlist_dialogs::{
    AutoplaylistDialog, RenamePlaylistDialog, show_autoplaylist_dialog,
    show_rename_playlist_dialog,
};
pub use prefs::{PrefTab, PreferencesState};
pub(crate) use prefs::show_preferences_window;
pub(crate) use scheduler::{SleepTimerDialog, SleepTimerDialogAction, show_sleep_timer_dialog};
pub(crate) use signal_path::draw_signal_path_popover;

use crate::icons::{IconKind, icon_button};
use crate::theme::ThemeTokens;
use eframe::egui;
use rb_core::TrackId;

/// Owns visibility flags and transient state for all modal dialogs and popovers.
#[derive(Default)]
pub(crate) struct ModalState {
    pub(crate) prefs: PreferencesState,
    pub(crate) autoplaylist: AutoplaylistDialog,
    pub(crate) rename_playlist: RenamePlaylistDialog,
    pub(crate) open_location: OpenLocationDialog,
    pub(crate) spectrogram: SpectrogramDialog,
    pub(crate) sleep_timer: SleepTimerDialog,
    pub(crate) properties_open: bool,
    pub(crate) properties_ids: Vec<TrackId>,
    pub(crate) properties_tab: properties::PropertiesTab,
    pub(crate) properties_artwork: properties::PropertiesArtworkState,
    pub(crate) properties_tags_gen_id: u64,
    pub(crate) properties_tags_target_ids: Vec<TrackId>,
    pub(crate) signal_path_open: bool,
    pub(crate) about_open: bool,
    pub(crate) lastfm_popover_open: bool,
    pub(crate) pending_artist_image_target: Option<String>,
    pub(crate) pending_save_clips_ids: Vec<TrackId>,
    pub(crate) pending_url_download: Option<(String, OpenLocationAction)>,
}

fn closed_layers_id() -> egui::Id {
    egui::Id::unique("kassette_closed_modal_layers")
}

pub(crate) fn mark_window_open_state(
    ctx: &egui::Context,
    layer_id: egui::LayerId,
    is_open: bool,
) {
    ctx.data_mut(|d| {
        let closed = d.get_temp_mut_or_default::<std::collections::HashSet<egui::LayerId>>(
            closed_layers_id(),
        );
        if is_open {
            closed.remove(&layer_id);
        } else {
            closed.insert(layer_id);
        }
    });
}

fn is_top_open_window(ctx: &egui::Context, layer_id: egui::LayerId) -> bool {
    let top = ctx.data(|d| {
        let closed =
            d.get_temp::<std::collections::HashSet<egui::LayerId>>(closed_layers_id());
        ctx.memory(|m| {
            m.layer_ids()
                .filter(|l| {
                    l.order == egui::Order::Middle
                        && m.areas().is_visible(l)
                        && !closed.as_ref().is_some_and(|c| c.contains(l))
                })
                .last()
        })
    });
    top == Some(layer_id)
}

impl ModalState {
    pub(crate) fn any_window_open(&self) -> bool {
        self.prefs.open
            || self.autoplaylist.open
            || self.rename_playlist.open
            || self.open_location.open
            || self.spectrogram.open
            || self.sleep_timer.open
            || self.properties_open
            || self.signal_path_open
            || self.about_open
            || self.lastfm_popover_open
    }
}

fn themed_window_frame(ctx: &egui::Context, tokens: &ThemeTokens) -> egui::Frame {
    let shadow = if tokens.is_dark {
        egui::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: egui::Color32::from_black_alpha(115),
        }
    } else {
        egui::Shadow {
            offset: [0, 6],
            blur: 16,
            spread: 0,
            color: egui::Color32::from_black_alpha(38),
        }
    };
    egui::Frame::window(&ctx.style_of(ctx.theme()))
        .fill(tokens.bg_surface)
        .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
        .corner_radius(egui::CornerRadius::same(8))
        .shadow(shadow)
        .inner_margin(egui::Margin::same(1))
}

/// Renders a modal or floating window using Kassette's integrated titlebar chrome.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_themed_window(
    ctx: &egui::Context,
    title: impl Into<String>,
    open: &mut bool,
    tokens: &ThemeTokens,
    default_size: [f32; 2],
    resizable: bool,
    id_salt: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    show_themed_window_inner(
        ctx,
        title,
        open,
        tokens,
        default_size,
        resizable,
        false,
        id_salt,
        add_contents,
    );
}

/// Renders a floating window that also supports maximizing/restoring to the full viewport
/// via a titlebar button or double-clicking the titlebar.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_themed_window_maximizable(
    ctx: &egui::Context,
    title: impl Into<String>,
    open: &mut bool,
    tokens: &ThemeTokens,
    default_size: [f32; 2],
    resizable: bool,
    id_salt: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    show_themed_window_inner(
        ctx,
        title,
        open,
        tokens,
        default_size,
        resizable,
        true,
        id_salt,
        add_contents,
    );
}

#[allow(clippy::too_many_arguments)]
fn show_themed_window_inner(
    ctx: &egui::Context,
    title: impl Into<String>,
    open: &mut bool,
    tokens: &ThemeTokens,
    default_size: [f32; 2],
    resizable: bool,
    maximizable: bool,
    id_salt: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    if !*open {
        return;
    }

    let title_str = title.into();
    let base_id = id_salt
        .map(egui::Id::unique)
        .unwrap_or_else(|| egui::Id::unique(&title_str));
    let max_state_id = base_id.with("__maximized_state");
    let maximized = maximizable
        && ctx.data(|d| d.get_temp::<bool>(max_state_id).unwrap_or(false));
    let win_id = if maximized {
        base_id.with("__maximized_win")
    } else {
        base_id
    };

    let content_rect = ctx.content_rect();
    let mut win = egui::Window::new(&title_str)
        .id(win_id)
        .title_bar(false)
        .collapsible(false)
        .constrain(true);

    if maximized {
        win = win
            .fixed_rect(content_rect)
            .resizable(false)
            .movable(false)
            .min_size(content_rect.size())
            .max_size(content_rect.size())
            .frame(
                egui::Frame::window(&ctx.style_of(ctx.theme()))
                    .fill(tokens.bg_surface)
                    .stroke(egui::Stroke::new(1.0, tokens.border_subtle))
                    .corner_radius(egui::CornerRadius::ZERO)
                    .shadow(egui::Shadow::NONE)
                    .inner_margin(egui::Margin::same(1)),
            );
    } else {
        let max_win = if maximizable {
            content_rect.size().max(egui::vec2(320.0, 240.0))
        } else {
            (content_rect.size() - egui::vec2(32.0, 32.0)).max(egui::vec2(320.0, 240.0))
        };
        win = win
            .resizable(resizable)
            .default_size([
                default_size[0].min(max_win.x),
                default_size[1].min(max_win.y),
            ])
            .min_size([260.0, 110.0])
            .max_size(max_win)
            .frame(themed_window_frame(ctx, tokens));
    }

    let any_popup_open = egui::Popup::is_any_open(ctx);
    let mut close_clicked = false;
    let mut toggle_maximize = false;
    let win_resp = win.show(ctx, |ui| {
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.y = 0.0;

        // Reserve only a compact minimum size so the titlebar never inflates the window's
        // minimum width/height or prevents horizontal shrinking, while spanning max_rect().x_range().
        let (_, slot) = ui.allocate_space(egui::vec2(180.0, 30.0));
        let bar_rect = egui::Rect::from_min_max(
            egui::pos2(ui.max_rect().left(), slot.top()),
            egui::pos2(ui.max_rect().right(), slot.bottom()),
        );
        ui.painter().rect_filled(
            bar_rect,
            if maximized {
                egui::CornerRadius::ZERO
            } else {
                egui::CornerRadius {
                    nw: 7,
                    ne: 7,
                    sw: 0,
                    se: 0,
                }
            },
            tokens.bg_header,
        );
        ui.painter().hline(
            bar_rect.left()..=bar_rect.right(),
            bar_rect.bottom(),
            egui::Stroke::new(1.0, tokens.border_subtle),
        );

        let close_rect = egui::Rect::from_center_size(
            egui::pos2(bar_rect.right() - 18.0, bar_rect.center().y),
            egui::Vec2::splat(20.0),
        );
        let mut close_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(close_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        if icon_button(
            &mut close_ui,
            IconKind::Close,
            egui::Vec2::splat(20.0),
            crate::i18n::t("common.close"),
            false,
            tokens.danger,
        )
        .clicked()
        {
            close_clicked = true;
        }

        let buttons_left = if maximizable {
            let max_rect = egui::Rect::from_center_size(
                egui::pos2(bar_rect.right() - 42.0, bar_rect.center().y),
                egui::Vec2::splat(20.0),
            );
            let mut max_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(max_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            let (max_icon, max_tip) = if maximized {
                (IconKind::Restore, crate::i18n::t("window.restore"))
            } else {
                (IconKind::Maximize, crate::i18n::t("window.maximize"))
            };
            if icon_button(
                &mut max_ui,
                max_icon,
                egui::Vec2::splat(20.0),
                max_tip,
                false,
                tokens.accent,
            )
            .clicked()
            {
                toggle_maximize = true;
            }
            max_rect.left()
        } else {
            close_rect.left()
        };

        if maximizable {
            let bar_hit_rect = egui::Rect::from_min_max(
                bar_rect.min,
                egui::pos2(
                    (buttons_left - 4.0).max(bar_rect.left() + 20.0),
                    bar_rect.bottom(),
                ),
            );
            let bar_resp = ui.interact(
                bar_hit_rect,
                win_id.with("__titlebar_dbl"),
                egui::Sense::click(),
            );
            if bar_resp.double_clicked() {
                toggle_maximize = true;
            }
        }

        let title_rect = egui::Rect::from_min_max(
            egui::pos2(bar_rect.left() + 10.0, bar_rect.top() + 4.0),
            egui::pos2(
                (buttons_left - 6.0).max(bar_rect.left() + 40.0),
                bar_rect.bottom() - 4.0,
            ),
        );
        let mut title_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(title_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        title_ui.set_clip_rect(title_rect);
        let (pill, _) =
            title_ui.allocate_exact_size(egui::vec2(3.0, 14.0), egui::Sense::hover());
        title_ui.painter().rect_filled(pill, 1.5, tokens.accent);
        title_ui.add_space(4.0);
        title_ui.add(
            egui::Label::new(
                egui::RichText::new(&title_str)
                    .size(12.5)
                    .strong()
                    .color(tokens.text_primary),
            )
            .truncate()
            .selectable(false),
        );

        ui.spacing_mut().item_spacing = prev_spacing;
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(12))
            .show(ui, add_contents);
    });

    if let Some(resp) = &win_resp {
        mark_window_open_state(ctx, resp.response.layer_id, true);
        let is_top_window = is_top_open_window(ctx, resp.response.layer_id);
        let escape_close = !any_popup_open
            && is_top_window
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));

        if toggle_maximize {
            mark_window_open_state(ctx, resp.response.layer_id, false);
            ctx.data_mut(|d| d.insert_temp(max_state_id, !maximized));
            ctx.request_repaint();
        }
        if close_clicked || escape_close {
            *open = false;
        }
        if !*open {
            mark_window_open_state(ctx, resp.response.layer_id, false);
        }
    } else if close_clicked {
        *open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeConfig, ThemeTokens};

    #[test]
    fn show_themed_window_keeps_compact_titlebar_and_body_top() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut open = true;
        let mut body_top = 0.0_f32;
        let mut win_top = 0.0_f32;
        let mut win_rect = egui::Rect::NOTHING;

        for _ in 0..3 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1920.0, 1080.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    show_themed_window(
                        ui.ctx(),
                        "Preferences",
                        &mut open,
                        &tokens,
                        [640.0, 500.0],
                        true,
                        Some("test_themed_win"),
                        |ui| {
                            win_rect = ui.max_rect();
                            body_top = ui.cursor().top();
                            win_top = ui.clip_rect().top();
                            ui.label("Body");
                        },
                    );
                },
            );
            out.textures_delta.clear();
        }

        assert!(body_top > win_top);
        assert!(
            body_top - win_top < 80.0,
            "titlebar expanded unexpectedly: body_top={body_top}, win_top={win_top}"
        );
        assert!(
            win_rect.width() <= 680.0,
            "window expanded horizontally: width={}",
            win_rect.width()
        );
    }

    fn escape_input() -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1920.0, 1080.0),
            )),
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        }
    }

    fn plain_input() -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1920.0, 1080.0),
            )),
            ..Default::default()
        }
    }

    #[test]
    fn show_themed_window_closes_on_escape_even_with_focused_text_edit() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut open = true;
        let mut text = String::from("hello");
        let te_id = egui::Id::unique("themed_win_focus_input");

        let mut out = ctx.run_ui(plain_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Rename",
                &mut open,
                &tokens,
                [400.0, 200.0],
                false,
                Some("test_esc_focused"),
                |ui| {
                    let resp = ui.add(egui::TextEdit::singleline(&mut text).id(te_id));
                    resp.request_focus();
                },
            );
        });
        out.textures_delta.clear();
        assert!(open);
        assert!(ctx.memory(|m| m.has_focus(te_id)));

        let mut out = ctx.run_ui(escape_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Rename",
                &mut open,
                &tokens,
                [400.0, 200.0],
                false,
                Some("test_esc_focused"),
                |ui| {
                    ui.add(egui::TextEdit::singleline(&mut text).id(te_id));
                },
            );
        });
        out.textures_delta.clear();
        assert!(!open, "Escape must close focused themed window");
    }

    #[test]
    fn show_themed_window_escape_closes_only_top_window_and_respects_open_popup() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut base_open = true;
        let mut top_open = true;
        let combo_id = egui::Id::unique("test_esc_combo");
        let mut selected = 0usize;

        // Frame 1: open base window, top window, and open ComboBox popup inside top window.
        let mut out = ctx.run_ui(plain_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Base",
                &mut base_open,
                &tokens,
                [400.0, 300.0],
                false,
                Some("test_esc_base"),
                |ui| {
                    ui.label("Base");
                },
            );
            show_themed_window(
                ui.ctx(),
                "Top",
                &mut top_open,
                &tokens,
                [320.0, 240.0],
                false,
                Some("test_esc_top"),
                |ui| {
                    egui::ComboBox::from_id_salt(combo_id)
                        .selected_text("A")
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut selected, 0, "A");
                            ui.selectable_value(&mut selected, 1, "B");
                        });
                },
            );
            egui::Popup::open_id(ui.ctx(), combo_id);
        });
        out.textures_delta.clear();
        assert!(egui::Popup::is_id_open(&ctx, combo_id));

        // First Escape closes only the open popup; both windows stay open.
        let mut out = ctx.run_ui(escape_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Base",
                &mut base_open,
                &tokens,
                [400.0, 300.0],
                false,
                Some("test_esc_base"),
                |ui| {
                    ui.label("Base");
                },
            );
            show_themed_window(
                ui.ctx(),
                "Top",
                &mut top_open,
                &tokens,
                [320.0, 240.0],
                false,
                Some("test_esc_top"),
                |ui| {
                    egui::ComboBox::from_id_salt(combo_id)
                        .selected_text("A")
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut selected, 0, "A");
                            ui.selectable_value(&mut selected, 1, "B");
                        });
                },
            );
        });
        out.textures_delta.clear();
        assert!(!egui::Popup::is_id_open(&ctx, combo_id));
        assert!(top_open, "top window must remain open when popup consumed Escape");
        assert!(base_open);

        // Second Escape closes the top window while keeping the base window open.
        let mut out = ctx.run_ui(escape_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Base",
                &mut base_open,
                &tokens,
                [400.0, 300.0],
                false,
                Some("test_esc_base"),
                |ui| {
                    ui.label("Base");
                },
            );
            show_themed_window(
                ui.ctx(),
                "Top",
                &mut top_open,
                &tokens,
                [320.0, 240.0],
                false,
                Some("test_esc_top"),
                |ui| {
                    ui.label("Top");
                },
            );
        });
        out.textures_delta.clear();
        assert!(!top_open, "second Escape must close the top window");
        assert!(base_open, "underlying base window must stay open");

        // Third Escape closes the base window.
        let mut out = ctx.run_ui(escape_input(), |ui| {
            show_themed_window(
                ui.ctx(),
                "Base",
                &mut base_open,
                &tokens,
                [400.0, 300.0],
                false,
                Some("test_esc_base"),
                |ui| {
                    ui.label("Base");
                },
            );
        });
        out.textures_delta.clear();
        assert!(!base_open, "third Escape must close the base window");
    }

    #[test]
    fn show_themed_window_maximizable_toggles_full_view_on_titlebar_double_click_and_restores() {
        let ctx = egui::Context::default();
        let tokens = ThemeTokens::from_config(&ThemeConfig::default(), None);
        let mut open = true;
        let mut body_rect = egui::Rect::NOTHING;

        // Establish initial floating geometry.
        for _ in 0..3 {
            let mut out = ctx.run_ui(plain_input(), |ui| {
                show_themed_window_maximizable(
                    ui.ctx(),
                    "Spectrogram - Track",
                    &mut open,
                    &tokens,
                    [860.0, 520.0],
                    true,
                    Some("test_spec_max"),
                    |ui| {
                        body_rect = ui.max_rect();
                    },
                );
            });
            out.textures_delta.clear();
        }
        let floating_rect = body_rect;
        assert!(floating_rect.width() < 1200.0);

        // Titlebar sits immediately above `body_rect` (inside 12px margin + 30px header).
        let title_pos = egui::pos2(floating_rect.center().x, floating_rect.top() - 25.0);
        let dbl_click = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1920.0, 1080.0),
            )),
            time: Some(0.1),
            events: vec![
                egui::Event::PointerMoved(title_pos),
                egui::Event::PointerButton {
                    pos: title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let mut out = ctx.run_ui(dbl_click, |ui| {
            show_themed_window_maximizable(
                ui.ctx(),
                "Spectrogram - Track",
                &mut open,
                &tokens,
                [860.0, 520.0],
                true,
                Some("test_spec_max"),
                |ui| {
                    body_rect = ui.max_rect();
                },
            );
        });
        out.textures_delta.clear();

        // Render maximized frames and verify it fills the 1920x1080 viewport.
        for _ in 0..2 {
            let mut out = ctx.run_ui(plain_input(), |ui| {
                show_themed_window_maximizable(
                    ui.ctx(),
                    "Spectrogram - Track",
                    &mut open,
                    &tokens,
                    [860.0, 520.0],
                    true,
                    Some("test_spec_max"),
                    |ui| {
                        body_rect = ui.max_rect();
                    },
                );
            });
            out.textures_delta.clear();
        }
        assert!(
            body_rect.width() > 1880.0 && body_rect.height() > 1000.0,
            "expected full-viewport maximized body, got {body_rect:?}"
        );

        // Double-click the maximized titlebar to restore original floating geometry.
        let max_title_pos = egui::pos2(960.0, 15.0);
        let dbl_restore = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1920.0, 1080.0),
            )),
            time: Some(1.0),
            events: vec![
                egui::Event::PointerMoved(max_title_pos),
                egui::Event::PointerButton {
                    pos: max_title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: max_title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: max_title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: max_title_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let mut out = ctx.run_ui(dbl_restore, |ui| {
            show_themed_window_maximizable(
                ui.ctx(),
                "Spectrogram - Track",
                &mut open,
                &tokens,
                [860.0, 520.0],
                true,
                Some("test_spec_max"),
                |ui| {
                    body_rect = ui.max_rect();
                },
            );
        });
        out.textures_delta.clear();

        for _ in 0..2 {
            let mut out = ctx.run_ui(plain_input(), |ui| {
                show_themed_window_maximizable(
                    ui.ctx(),
                    "Spectrogram - Track",
                    &mut open,
                    &tokens,
                    [860.0, 520.0],
                    true,
                    Some("test_spec_max"),
                    |ui| {
                        body_rect = ui.max_rect();
                    },
                );
            });
            out.textures_delta.clear();
        }
        assert!(
            (body_rect.width() - floating_rect.width()).abs() < 2.0
                && (body_rect.height() - floating_rect.height()).abs() < 2.0
                && (body_rect.min - floating_rect.min).length() < 2.0,
            "expected restored floating rect {floating_rect:?}, got {body_rect:?}"
        );
    }
}
