use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::icons::{IconKind, icon_button, paint_icon};
use crate::panes::{PaneKind, PendingAction, pane_count_in_tree, pane_header_bar};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crate::widgets::{pane_pill_button, search_filter_input};
use eframe::egui;
use egui::{RichText, Sense, Vec2};
use rb_services::radio::RadioStation;

const COUNTRY_PRESETS: &[(&str, &str)] = &[
    ("", "All Countries"),
    ("RU", "RU - Russia"),
    ("HU", "HU - Hungary"),
    ("US", "US - United States"),
    ("GB", "GB - United Kingdom"),
    ("DE", "DE - Germany"),
    ("FR", "FR - France"),
    ("NL", "NL - Netherlands"),
    ("PL", "PL - Poland"),
    ("UA", "UA - Ukraine"),
    ("JP", "JP - Japan"),
];

#[derive(Default)]
pub(crate) struct RadioState {
    pub(crate) query: String,
    pub(crate) tag: String,
    pub(crate) countrycode: String,
    pub(crate) stations: Vec<RadioStation>,
    pub(crate) searching: bool,
    pub(crate) error: Option<String>,
}

impl RadioState {
    pub(crate) fn on_search_done(
        &mut self,
        res: Result<Vec<RadioStation>, String>,
    ) -> Result<usize, String> {
        self.searching = false;
        match res {
            Ok(stations) => {
                let count = stations.len();
                self.error = None;
                self.stations = stations;
                Ok(count)
            }
            Err(e) => {
                self.error = Some(e.clone());
                Err(e)
            }
        }
    }
}

pub(crate) fn show_radio_browser_pane(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let close_kind = (pane_count_in_tree(&app.tree) > 1).then_some(PaneKind::RadioBrowser);
    let mut trigger_search = false;
    pane_header_bar(ui, action, tokens, close_kind, |ui, _action| {
        ui.strong(t("radio.title"));
        if app.radio.searching {
            ui.spinner();
        }
        if pane_pill_button(ui, t("radio.top_popular"), false, tokens).clicked() {
            app.radio.query.clear();
            app.radio.tag.clear();
            trigger_search = true;
        }
    });

    ui.horizontal_wrapped(|ui| {
        let avail = ui.available_width();
        let name_w = (avail * 0.36).clamp(110.0, 185.0);
        let tag_w = (avail * 0.24).clamp(80.0, 130.0);
        let name_sr = search_filter_input(
            ui,
            "radio_name_filter",
            &mut app.radio.query,
            t("radio.station_hint"),
            name_w,
            false,
            t("radio.clear_station_tip"),
            &tokens,
        );
        let tag_resp = ui.add_sized(
            [tag_w, 22.0],
            egui::TextEdit::singleline(&mut app.radio.tag).hint_text(t("radio.tag_hint")),
        );
        let cc_resp = ui
            .add_sized(
                [38.0, 22.0],
                egui::TextEdit::singleline(&mut app.radio.countrycode)
                    .hint_text(t("radio.cc_hint"))
                    .char_limit(2),
            )
            .on_hover_text(t("radio.cc_tip"));
        ui.menu_button("▾", |ui| {
            for &(code, label) in COUNTRY_PRESETS {
                let lbl = if code.is_empty() {
                    t("radio.all_countries")
                } else {
                    label
                };
                let selected = app.radio.countrycode.trim().eq_ignore_ascii_case(code);
                if ui.selectable_label(selected, lbl).clicked() {
                    app.radio.countrycode = code.to_string();
                    trigger_search = true;
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text(t("radio.country_filter_tip"));

        if name_sr.submitted
            || ((tag_resp.lost_focus() || cc_resp.lost_focus())
                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            trigger_search = true;
        }
        if pane_pill_button(ui, t("common.search"), false, tokens).clicked() {
            trigger_search = true;
        }
    });

    ui.horizontal_wrapped(|ui| {
        for (lbl_key, q, tag) in [
            ("radio.genre_flac", "flac", ""),
            ("radio.genre_ambient", "", "ambient"),
            ("radio.genre_jazz", "", "jazz"),
            ("radio.genre_electronic", "", "electronic"),
            ("radio.genre_classical", "", "classical"),
            ("radio.genre_rock", "", "rock"),
        ] {
            let active = app.radio.query.eq_ignore_ascii_case(q)
                && app.radio.tag.eq_ignore_ascii_case(tag)
                && (!q.is_empty() || !tag.is_empty());
            if pane_pill_button(ui, t(lbl_key), active, tokens).clicked() {
                app.radio.query = q.to_string();
                app.radio.tag = tag.to_string();
                trigger_search = true;
            }
        }
    });

    if trigger_search && !app.radio.searching {
        action.tools.search_radio = Some((
            app.radio.query.clone(),
            app.radio.tag.clone(),
            app.radio.countrycode.clone(),
        ));
    }

    if let Some(ref err) = app.radio.error {
        ui.colored_label(tokens.danger, tf("radio.lookup_error", &[("err", err)]));
    }

    ui.separator();

    if app.radio.stations.is_empty() {
        ui.label(
            RichText::new(t("radio.empty_hint"))
                .small()
                .color(tokens.text_muted),
        );
        return;
    }

    let row_h = ui.spacing().interact_size.y.max(22.0);
    let count = app.radio.stations.len();
    egui::ScrollArea::vertical()
        .id_salt("radio_browser_scroll")
        .auto_shrink([false, false])
        .show_rows_kassette(ui, row_h, count, |ui, row_range| {
            for idx in row_range {
                let Some(st) = app.radio.stations.get(idx) else {
                    continue;
                };
                let Some(url) = st.stream_url() else {
                    continue;
                };
                ui.horizontal(|ui| {
                    if icon_button(
                        ui,
                        IconKind::Play,
                        Vec2::splat(20.0),
                        t("radio.play_stream_tip"),
                        true,
                        tokens.accent,
                    )
                    .clicked()
                    {
                        action.playlist.play_or_add_stream =
                            Some((url.to_string(), st.name.trim().to_string(), true));
                    }
                    if ui
                        .small_button(t("radio.add_list_btn"))
                        .on_hover_text(t("radio.add_list_tip"))
                        .clicked()
                    {
                        action.playlist.play_or_add_stream =
                            Some((url.to_string(), st.name.trim().to_string(), false));
                    }
                    ui.add(
                        egui::Label::new(RichText::new(st.name.trim()).strong()).truncate(),
                    );
                    let codec = if st.codec.trim().is_empty() {
                        t("radio.stream_codec")
                    } else {
                        st.codec.trim()
                    };
                    let meta = if st.bitrate > 0 {
                        let br_s = st.bitrate.to_string();
                        tf(
                            "radio.bitrate_meta",
                            &[
                                ("codec", codec),
                                ("bitrate", &br_s),
                                ("country", &st.countrycode),
                            ],
                        )
                    } else {
                        tf(
                            "radio.meta_only",
                            &[("codec", codec), ("country", &st.countrycode)],
                        )
                    };
                    ui.label(RichText::new(meta).small().color(tokens.accent));
                    let (heart_r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    paint_icon(ui.painter(), heart_r.shrink(1.5), IconKind::Heart, tokens.accent);
                    ui.label(RichText::new(format!("{}", st.votes)).small().color(tokens.accent));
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

