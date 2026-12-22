pub mod artwork_fullscreen;
pub mod converter;
pub mod dispatch;
pub mod dr_report;
pub mod file_ops;
pub mod musicbrainz;
pub mod playlist_dialogs;
pub mod prefs;
pub mod properties;
pub mod signal_path;

pub use converter::{ConverterDialog, show_converter_dialog};
pub(crate) use dispatch::handle_modals_and_dialogs;
pub use dr_report::{DrReportDialog, show_dr_report_dialog};
pub use file_ops::{FileOpsDialog, show_file_ops_dialog};
pub(crate) use musicbrainz::{MbDialogAction, MusicBrainzDialog, show_musicbrainz_dialog};
pub use playlist_dialogs::{
    AutoplaylistDialog, OpenLocationDialog, RenamePlaylistDialog, show_autoplaylist_dialog,
    show_open_location_dialog, show_rename_playlist_dialog,
};
pub use prefs::{PrefTab, PreferencesState};
pub(crate) use prefs::{PrefActions, show_preferences_window};
pub(crate) use signal_path::draw_signal_path_popover;

use crate::abx::AbxState;
use crate::command_palette::CommandPaletteState;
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
    pub(crate) file_ops: FileOpsDialog,
    pub(crate) converter: ConverterDialog,
    pub(crate) musicbrainz: MusicBrainzDialog,
    pub(crate) open_location: OpenLocationDialog,
    pub(crate) dr_report: DrReportDialog,
    pub(crate) abx: AbxState,
    pub(crate) command_palette: CommandPaletteState,
    pub(crate) properties_open: bool,
    pub(crate) properties_ids: Vec<TrackId>,
    pub(crate) signal_path_open: bool,
    pub(crate) queue_popover_open: bool,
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
    if !*open {
        return;
    }

    let title_str = title.into();
    let max_win = (ctx.content_rect().size() - egui::vec2(32.0, 32.0)).max(egui::vec2(320.0, 240.0));
    let mut win = egui::Window::new(&title_str)
        .title_bar(false)
        .collapsible(false)
        .resizable(resizable)
        .constrain(true)
        .default_size([
            default_size[0].min(max_win.x),
            default_size[1].min(max_win.y),
        ])
        .min_size([260.0, 110.0])
        .max_size(max_win)
        .frame(themed_window_frame(ctx, tokens));
    if let Some(salt) = id_salt {
        win = win.id(egui::Id::unique(salt));
    }

    let mut close_clicked = false;
    win.show(ctx, |ui| {
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.y = 0.0;

        egui::Frame::NONE
            .fill(tokens.bg_header)
            .corner_radius(egui::CornerRadius {
                nw: 7,
                ne: 7,
                sw: 0,
                se: 0,
            })
            .inner_margin(egui::Margin {
                left: 10,
                right: 8,
                top: 5,
                bottom: 5,
            })
            .show(ui, |ui| {
                ui.set_min_height(22.0);
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if icon_button(
                            ui,
                            IconKind::Close,
                            egui::Vec2::splat(20.0),
                            "Close",
                            false,
                            tokens.danger,
                        )
                        .clicked()
                        {
                            close_clicked = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let (pill, _) =
                                ui.allocate_exact_size(egui::vec2(3.0, 14.0), egui::Sense::hover());
                            ui.painter().rect_filled(pill, 1.5, tokens.accent);
                            ui.add_space(2.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&title_str)
                                        .size(12.5)
                                        .strong()
                                        .color(tokens.text_primary),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        });
                    },
                );
            });

        let sep_x = ui.max_rect().x_range();
        let (_, sep_rect) = ui.allocate_space(egui::vec2(0.0, 1.0));
        ui.painter().hline(
            sep_x,
            sep_rect.center().y,
            egui::Stroke::new(1.0, tokens.border_subtle),
        );

        ui.spacing_mut().item_spacing = prev_spacing;
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(12))
            .show(ui, add_contents);
    });

    if close_clicked {
        *open = false;
    }
}
