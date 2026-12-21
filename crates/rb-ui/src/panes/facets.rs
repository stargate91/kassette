use crate::RustbarApp;
use crate::panes::PendingAction;
use eframe::egui;
use egui::RichText;

const FACET_PATTERN_PRESETS: &[(&str, &str)] = &[
    ("Genre", "%genre%"),
    ("Album Artist", "%album artist%"),
    ("Artist", "%artist%"),
    ("Album", "%album%"),
    ("Year", "%date%"),
    ("Codec", "%codec%"),
];

pub(crate) fn show_facets_pane(
    app: &RustbarApp,
    action: &mut PendingAction,
    ui: &mut egui::Ui,
) {
    ui.horizontal(|ui| {
        ui.strong("Facets");
        if app.facets.has_active_filter() && ui.small_button("Reset All").clicked() {
            action.facet_reset = true;
        }
        ui.label(
            RichText::new("Double-click any entry to play matching tracks")
                .small()
                .weak(),
        );
    });
    ui.separator();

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
                .map(|&(lbl, _)| lbl)
                .unwrap_or(cur_pat);

            col_ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(("facet_pat", col_idx))
                    .selected_text(cur_name)
                    .width(ui.available_width() - 8.0)
                    .show_ui(ui, |ui| {
                        for &(lbl, pat) in FACET_PATTERN_PRESETS {
                            if ui.selectable_label(cur_pat == pat, lbl).clicked() {
                                action.facet_pattern_change = Some((col_idx, pat.to_string()));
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

            egui::ScrollArea::vertical()
                .id_salt(("facet_scroll", col_idx))
                .auto_shrink([false, false])
                .show(col_ui, |ui| {
                    if ui
                        .selectable_label(
                            selected_val.is_none(),
                            format!("All ({total_entries})"),
                        )
                        .clicked()
                    {
                        action.facet_select = Some((col_idx, None));
                    }
                    for (val, count) in entries {
                        let is_sel = selected_val.is_some_and(|s| s == val);
                        let resp = ui.selectable_label(is_sel, format!("{val} ({count})"));
                        if resp.clicked() {
                            action.facet_select = Some((col_idx, Some(val.clone())));
                        }
                        if resp.double_clicked() {
                            action.facet_play = Some((col_idx, val.clone()));
                        }
                    }
                });
        }
    });
}

