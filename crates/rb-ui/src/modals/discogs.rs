use crate::i18n::{t, tf};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use rb_core::Track;
use rb_services::discogs::{DiscogsReleaseDetail, DiscogsReleaseSummary};

pub(crate) enum DiscogsDialogAction {
    Search { artist: String, query: String },
    FetchDetail { release_id: u64, fetch_cover: bool },
    Apply {
        tracks: Vec<Track>,
        release: Box<DiscogsReleaseDetail>,
        cover_bytes: Option<Vec<u8>>,
        normalize_vinyl_pos: bool,
    },
    OpenSettings,
}

#[derive(Default)]
pub struct DiscogsDialog {
    pub open: bool,
    pub tracks: Vec<Track>,
    pub artist_query: String,
    pub release_query: String,
    pub searching: bool,
    pub fetching_detail: bool,
    pub fetch_cover: bool,
    pub normalize_vinyl_pos: bool,
    pub candidates: Vec<DiscogsReleaseSummary>,
    pub selected_id: Option<u64>,
    pub detail: Option<(DiscogsReleaseDetail, Option<Vec<u8>>)>,
    pub error: Option<String>,
}

impl DiscogsDialog {
    pub fn open_for_tracks(&mut self, tracks: Vec<Track>) {
        self.tracks = tracks;
        let first = self.tracks.first();
        self.artist_query = first
            .and_then(|t| t.tags.get_first("ALBUM ARTIST").or_else(|| t.tags.get_first("ARTIST")))
            .unwrap_or_default()
            .to_string();
        self.release_query = first
            .and_then(|t| t.tags.get_first("ALBUM"))
            .unwrap_or_default()
            .to_string();
        self.candidates.clear();
        self.selected_id = None;
        self.detail = None;
        self.error = None;
        self.searching = false;
        self.fetching_detail = false;
        self.fetch_cover = true;
        self.normalize_vinyl_pos = true;
        self.open = true;
    }

    pub(crate) fn begin_search(&mut self) {
        self.searching = true;
        self.error = None;
        self.candidates.clear();
        self.selected_id = None;
        self.detail = None;
    }

    pub(crate) fn on_search_done(&mut self, res: Result<Vec<DiscogsReleaseSummary>, String>) {
        self.searching = false;
        match res {
            Ok(list) => {
                if list.is_empty() {
                    self.error = Some(t("modals.discogs.no_results").into());
                }
                self.candidates = list;
            }
            Err(e) => {
                self.error = Some(e);
            }
        }
    }

    pub(crate) fn begin_detail(&mut self) {
        self.fetching_detail = true;
        self.error = None;
        self.detail = None;
    }

    pub(crate) fn on_detail_done(
        &mut self,
        res: Result<(DiscogsReleaseDetail, Option<Vec<u8>>), String>,
    ) {
        self.fetching_detail = false;
        match res {
            Ok(pair) => self.detail = Some(pair),
            Err(e) => self.error = Some(e),
        }
    }
}

pub(crate) fn show_discogs_dialog(
    ctx: &egui::Context,
    dlg: &mut DiscogsDialog,
    has_token: bool,
    tokens: &ThemeTokens,
) -> Option<DiscogsDialogAction> {
    if !dlg.open {
        return None;
    }

    let mut action: Option<DiscogsDialogAction> = None;
    let mut open = dlg.open;
    let mut request_close = false;
    crate::modals::show_themed_window(
        ctx,
        t("modals.discogs.title"),
        &mut open,
        tokens,
        [720.0, 480.0],
        true,
        None,
        |ui| {
            if !has_token {
                ui.horizontal(|ui| {
                    ui.colored_label(tokens.warn, t("modals.discogs.missing_token"));
                    if ui.button(t("modals.discogs.configure_token")).clicked() {
                        action = Some(DiscogsDialogAction::OpenSettings);
                    }
                });
                ui.separator();
            }

            ui.horizontal(|ui| {
                ui.label(t("modals.discogs.artist"));
                ui.add_sized(
                    [170.0, 20.0],
                    egui::TextEdit::singleline(&mut dlg.artist_query),
                );
                ui.label(t("modals.discogs.query"));
                ui.add_sized(
                    [200.0, 20.0],
                    egui::TextEdit::singleline(&mut dlg.release_query),
                );
                let busy = dlg.searching || dlg.fetching_detail;
                let can_search = has_token && !busy;
                if ui
                    .add_enabled(can_search, egui::Button::new(t("common.search")))
                    .clicked()
                    || (can_search && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    action = Some(DiscogsDialogAction::Search {
                        artist: dlg.artist_query.trim().to_string(),
                        query: dlg.release_query.trim().to_string(),
                    });
                }
                if busy {
                    ui.spinner();
                }
            });

            ui.horizontal(|ui| {
                ui.checkbox(
                    &mut dlg.normalize_vinyl_pos,
                    t("modals.discogs.normalize_vinyl"),
                );
                ui.checkbox(&mut dlg.fetch_cover, t("modals.discogs.fetch_cover"));
                let count_s = dlg.tracks.len().to_string();
                ui.label(
                    egui::RichText::new(tf(
                        "modals.musicbrainz.local_tracks",
                        &[("count", &count_s)],
                    ))
                    .small()
                    .weak(),
                );
            });

            if let Some(ref err) = dlg.error {
                ui.colored_label(tokens.danger, err);
            }
            ui.separator();

            let list_max_h = (ui.available_height() - 62.0).clamp(120.0, 340.0);
            ui.columns(2, |cols| {
                cols[0].strong(t("modals.discogs.candidates"));
                egui::ScrollArea::vertical()
                    .id_salt("discogs_candidates_scroll")
                    .max_height(list_max_h)
                    .show_kassette(&mut cols[0], |ui| {
                        for c in &dlg.candidates {
                            let selected = dlg.selected_id == Some(c.id);
                            let mut meta = Vec::new();
                            if !c.label.is_empty() {
                                meta.push(c.label.as_str());
                            }
                            if !c.catno.is_empty() {
                                meta.push(c.catno.as_str());
                            }
                            if !c.year.is_empty() {
                                meta.push(c.year.as_str());
                            }
                            if !c.format.is_empty() {
                                meta.push(c.format.as_str());
                            }
                            let lbl = if meta.is_empty() {
                                format!("{} - {}", c.artist, c.title)
                            } else {
                                format!("{} - {} [{}]", c.artist, c.title, meta.join(" · "))
                            };
                            if ui.selectable_label(selected, lbl).clicked() {
                                dlg.selected_id = Some(c.id);
                                action = Some(DiscogsDialogAction::FetchDetail {
                                    release_id: c.id,
                                    fetch_cover: dlg.fetch_cover,
                                });
                            }
                        }
                    });

                cols[1].strong(t("modals.discogs.preview"));
                egui::ScrollArea::vertical()
                    .id_salt("discogs_detail_scroll")
                    .max_height(list_max_h)
                    .show_kassette(&mut cols[1], |ui| {
                        if let Some((ref rel, ref cov)) = dlg.detail {
                            let cov_note = cov
                                .as_ref()
                                .map(|b| {
                                    let kb_s = format!("{:.0}", b.len() as f32 / 1024.0);
                                    tf("modals.musicbrainz.cover_kb", &[("kb", &kb_s)])
                                })
                                .unwrap_or_else(|| t("modals.musicbrainz.no_cover").into());
                            let styles = if rel.styles.is_empty() {
                                rel.genres.join(", ")
                            } else {
                                rel.styles.join(", ")
                            };
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} {} · {} · {} · {}",
                                    rel.label, rel.catno, rel.year, styles, cov_note
                                ))
                                .small()
                                .weak(),
                            );
                            ui.separator();
                            for (idx, trk) in rel.tracks.iter().enumerate() {
                                let local_title = dlg
                                    .tracks
                                    .get(idx)
                                    .and_then(|lt| lt.tags.get_first("TITLE"))
                                    .unwrap_or("-");
                                let pos = if trk.position.is_empty() {
                                    format!("{}", idx + 1)
                                } else {
                                    trk.position.clone()
                                };
                                let dur = trk
                                    .duration_ms
                                    .map(|ms| format!(" ({})", rb_core::format_duration_ms(ms)))
                                    .unwrap_or_default();
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{pos}. {}{dur}  <-  {local_title}",
                                        trk.title
                                    ))
                                    .small(),
                                );
                            }
                        } else {
                            ui.colored_label(
                                tokens.text_muted,
                                t("modals.discogs.select_prompt"),
                            );
                        }
                    });
            });

            ui.separator();
            let can_apply = dlg.detail.is_some() && !dlg.tracks.is_empty() && !dlg.fetching_detail;
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(can_apply, egui::Button::new(t("modals.discogs.apply_tags")))
                    .clicked()
                    && let Some((ref release, ref cover_bytes)) = dlg.detail
                {
                    action = Some(DiscogsDialogAction::Apply {
                        tracks: dlg.tracks.clone(),
                        release: Box::new(release.clone()),
                        cover_bytes: cover_bytes.clone(),
                        normalize_vinyl_pos: dlg.normalize_vinyl_pos,
                    });
                    request_close = true;
                }
                if ui.button(t("common.close")).clicked() {
                    request_close = true;
                }
            });
        },
    );
    if request_close {
        open = false;
    }
    dlg.open = open;
    action
}
