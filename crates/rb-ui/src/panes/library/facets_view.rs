use crate::SondeApp;
use crate::i18n::{t, tf};
use crate::panes::{
    DragTracksPayload, PendingAction, draw_library_playlist_menu,
    draw_library_properties_menu_item,
};
use crate::facets_state::eval_facet_values_into;
use crate::shortcuts::ShortcutAction;
use crate::theme::{SondeScrollAreaExt, ThemeTokens};
use eframe::egui;
use egui::{RichText, Sense};
use rb_core::TrackId;
use std::sync::Arc;

#[derive(Clone)]
struct CachedFacetMenuIds {
    col_idx: usize,
    val: String,
    rev: u64,
    ids: Arc<Vec<TrackId>>,
}

fn cached_facet_matching_ids(
    app: &SondeApp,
    ui: &egui::Ui,
    col_idx: usize,
    val: &str,
) -> Vec<TrackId> {
    let cache_id = egui::Id::unique("facet_ctx_menu_ids");
    let rev = app.catalog.metadata_rev();
    if let Some(hit) = ui.ctx().data(|d| {
        d.get_temp::<CachedFacetMenuIds>(cache_id)
            .filter(|c| c.col_idx == col_idx && c.val == val && c.rev == rev)
            .map(|c| c.ids)
    }) {
        return hit.as_ref().clone();
    }
    let ids = Arc::new(facet_matching_ids(app, col_idx, val));
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            cache_id,
            CachedFacetMenuIds {
                col_idx,
                val: val.to_string(),
                rev,
                ids: Arc::clone(&ids),
            },
        );
    });
    ids.as_ref().clone()
}

const FACET_PATTERN_PRESETS: &[(&str, &str)] = &[
    ("facets.preset_genre", "%genre%"),
    ("facets.preset_album_artist", "%album artist%"),
    ("facets.preset_artist", "%artist%"),
    ("facets.preset_album", "%album%"),
    ("facets.preset_year", "%date%"),
    ("facets.preset_codec", "%codec%"),
];

fn facet_matching_ids(app: &SondeApp, col_idx: usize, val: &str) -> Vec<TrackId> {
    let Some(Some(tf)) = app.facets.compiled.get(col_idx) else {
        return Vec::new();
    };
    let pat = app.facets.patterns.get(col_idx).map(String::as_str).unwrap_or("");
    let mut vals = Vec::with_capacity(4);
    let mut scratch = String::with_capacity(64);
    app.catalog
        .tracks
        .iter()
        .filter(|t| {
            if !t.in_library || !app.facets.matches_track(t, col_idx) {
                return false;
            }
            eval_facet_values_into(pat, tf, t, &mut vals, &mut scratch);
            vals.iter().any(|v| v == val)
        })
        .map(|t| t.id)
        .collect()
}

pub(super) fn render_facets_view(
    app: &mut SondeApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    if app.catalog.cached_all_library_ids.is_empty() {
        super::draw_library_empty_state(app, action, tokens, ui);
        return;
    }

    let col_count = app.facets.patterns.len().max(1);
    ui.columns(col_count, |cols| {
        for (col_idx, col_ui) in cols.iter_mut().enumerate() {
            let cur_pat = app
                .facets
                .patterns
                .get(col_idx)
                .map(String::as_str)
                .unwrap_or("");
            let cur_name = FACET_PATTERN_PRESETS
                .iter()
                .find(|&&(_, p)| p == cur_pat)
                .map(|&(key, _)| t(key))
                .unwrap_or(cur_pat);

            col_ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(("facet_pat", col_idx))
                    .selected_text(cur_name)
                    .width(ui.available_width() - 8.0)
                    .show_ui(ui, |ui| {
                        for &(key, pat) in FACET_PATTERN_PRESETS {
                            if ui.selectable_label(cur_pat == pat, t(key)).clicked() {
                                action.library.facet_pattern_change = Some((col_idx, pat.to_string()));
                            }
                        }
                    });
            });
            col_ui.separator();

            let selected_val = app.facets.selected.get(col_idx).and_then(|o| o.as_ref());
            let entries = app
                .facets
                .cached_cols
                .get(col_idx)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let total_entries = entries.len();

            let row_h = col_ui.spacing().interact_size.y.max(18.0);
            if entries.is_empty() {
                let count_s = total_entries.to_string();
                if col_ui
                    .add(
                        egui::Button::selectable(
                            selected_val.is_none(),
                            tf("facets.all_count", &[("count", &count_s)]),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .clicked()
                {
                    action.library.facet_select = Some((col_idx, None));
                }
                col_ui.add_space(12.0);
                col_ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new(t("facets.no_matching_tracks"))
                            .small()
                            .color(tokens.text_muted),
                    );
                });
                continue;
            }
            egui::ScrollArea::both()
                .id_salt(("facet_scroll", col_idx))
                .auto_shrink([false, false])
                .show_rows_sonde(col_ui, row_h, 1 + entries.len(), |ui, row_range| {
                    for r in row_range {
                        if r == 0 {
                            let count_s = total_entries.to_string();
                            if ui
                                .add(
                                    egui::Button::selectable(
                                        selected_val.is_none(),
                                        tf("facets.all_count", &[("count", &count_s)]),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                )
                                .clicked()
                            {
                                action.library.facet_select = Some((col_idx, None));
                            }
                        } else if let Some((val, count)) = entries.get(r - 1) {
                            let is_sel = selected_val.is_some_and(|s| s == val);
                            let resp = ui.add(
                                egui::Button::selectable(is_sel, format!("{val} ({count})"))
                                    .wrap_mode(egui::TextWrapMode::Extend)
                                    .sense(Sense::click_and_drag()),
                            );
                            if resp.clicked() {
                                action.library.facet_select = Some((col_idx, Some(val.clone())));
                            }
                            if resp.double_clicked() {
                                action.library.facet_play = Some((col_idx, val.clone()));
                            }
                            if resp.drag_started() {
                                let ids = facet_matching_ids(app, col_idx, val);
                                if !ids.is_empty() {
                                    resp.dnd_set_drag_payload(DragTracksPayload {
                                        source_playlist_idx: None,
                                        track_ids: ids,
                                        label: val.clone(),
                                        playlist_name: Some(val.clone()),
                                    });
                                }
                            }
                            resp.context_menu(|ui| {
                                let ids = cached_facet_matching_ids(app, ui, col_idx, val);
                                if ids.is_empty() {
                                    ui.label(t("facets.no_matching_tracks"));
                                    return;
                                }
                                draw_library_playlist_menu(
                                    ui,
                                    action,
                                    &app.playlist.playlists,
                                    app.playlist.active_idx,
                                    val,
                                    ids.clone(),
                                    None,
                                );
                                ui.separator();
                                draw_library_properties_menu_item(
                                    ui,
                                    action,
                                    app.shortcuts.get(&ShortcutAction::EditTags),
                                    ids,
                                );
                            });
                        }
                    }
                });
        }
    });
}

