use crate::RustbarApp;
use crate::panes::PendingAction;
use crate::radio::RadioStation;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::RichText;

#[derive(Default)]
pub(crate) struct RadioState {
    pub(crate) query: String,
    pub(crate) tag: String,
    pub(crate) stations: Vec<RadioStation>,
    pub(crate) searching: bool,
    pub(crate) error: Option<String>,
}

pub(crate) fn show_radio_browser_pane(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    ui.horizontal(|ui| {
        ui.strong("Internet Radio Browser");
        if app.radio.searching {
            ui.spinner();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Top Popular").clicked() {
                app.radio.query.clear();
                app.radio.tag.clear();
                action.search_radio = Some((String::new(), String::new()));
            }
        });
    });

    let mut trigger_search = false;
    ui.horizontal(|ui| {
        let name_resp = ui.add_sized(
            [170.0, 22.0],
            egui::TextEdit::singleline(&mut app.radio.query).hint_text("Station name..."),
        );
        let tag_resp = ui.add_sized(
            [120.0, 22.0],
            egui::TextEdit::singleline(&mut app.radio.tag).hint_text("Genre / tag..."),
        );
        if (name_resp.lost_focus() || tag_resp.lost_focus())
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
        {
            trigger_search = true;
        }
        if ui.button("Search").clicked() {
            trigger_search = true;
        }
    });

    ui.horizontal_wrapped(|ui| {
        for (lbl, q, tag) in [
            ("FLAC", "flac", ""),
            ("Ambient", "", "ambient"),
            ("Jazz", "", "jazz"),
            ("Electronic", "", "electronic"),
            ("Classical", "", "classical"),
            ("Rock", "", "rock"),
        ] {
            if ui.small_button(lbl).clicked() {
                app.radio.query = q.to_string();
                app.radio.tag = tag.to_string();
                trigger_search = true;
            }
        }
    });

    if trigger_search && !app.radio.searching {
        action.search_radio = Some((app.radio.query.clone(), app.radio.tag.clone()));
    }

    if let Some(ref err) = app.radio.error {
        ui.colored_label(tokens.danger, format!("Radio lookup error: {err}"));
    }

    ui.separator();

    if app.radio.stations.is_empty() {
        ui.label(
            RichText::new("Search Radio Browser or click a genre chip to discover live streams (with live ICY track titles).")
                .small()
                .color(tokens.text_muted),
        );
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("radio_browser_scroll")
        .show(ui, |ui| {
            for st in &app.radio.stations {
                let Some(url) = st.stream_url() else {
                    continue;
                };
                ui.horizontal(|ui| {
                    if ui
                        .small_button("▶ Play")
                        .on_hover_text("Add and play stream immediately")
                        .clicked()
                    {
                        action.play_or_add_stream =
                            Some((url.to_string(), st.name.trim().to_string(), true));
                    }
                    if ui
                        .small_button("+ List")
                        .on_hover_text("Add station to active playlist")
                        .clicked()
                    {
                        action.play_or_add_stream =
                            Some((url.to_string(), st.name.trim().to_string(), false));
                    }
                    ui.strong(st.name.trim());
                    let codec = if st.codec.trim().is_empty() {
                        "STREAM"
                    } else {
                        st.codec.trim()
                    };
                    let meta = if st.bitrate > 0 {
                        format!("{codec} {} kbps · {} · ♥ {}", st.bitrate, st.countrycode, st.votes)
                    } else {
                        format!("{codec} · {} · ♥ {}", st.countrycode, st.votes)
                    };
                    ui.label(RichText::new(meta).small().color(tokens.accent));
                    if !st.tags.trim().is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(st.tags.trim())
                                    .small()
                                    .color(tokens.text_muted),
                            )
                            .truncate(),
                        );
                    }
                });
            }
        });
}

