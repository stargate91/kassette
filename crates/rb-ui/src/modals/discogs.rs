use super::release_lookup::{
    CoverPreviewCache, LookupCandidate, LookupDetailHeader, LookupTrackRow, draw_error_banner,
    draw_lookup_split_panes, draw_search_bar,
};
use crate::i18n::{t, tf};
use crate::icons::{IconKind, paint_icon};
use crate::theme::ThemeTokens;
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
    cover_cache: CoverPreviewCache,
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
        self.cover_cache.reset();
        self.open = true;
    }

    pub(crate) fn begin_search(&mut self) {
        self.searching = true;
        self.error = None;
        self.candidates.clear();
        self.selected_id = None;
        self.detail = None;
        self.cover_cache.reset();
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
        self.cover_cache.reset();
    }

    pub(crate) fn on_detail_done(
        &mut self,
        res: Result<(DiscogsReleaseDetail, Option<Vec<u8>>), String>,
    ) {
        self.fetching_detail = false;
        self.cover_cache.reset();
        match res {
            Ok(pair) => self.detail = Some(pair),
            Err(e) => self.error = Some(e),
        }
    }
}

fn non_empty_catno(catno: &str) -> Option<&str> {
    let trimmed = catno.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(trimmed)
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
        [820.0, 560.0],
        true,
        Some("kassette_discogs_lookup"),
        |ui| {
            if !has_token {
                let warn_fill = tokens.warn.gamma_multiply(if tokens.is_dark { 0.14 } else { 0.10 });
                egui::Frame::NONE
                    .fill(warn_fill)
                    .stroke(egui::Stroke::new(1.0, tokens.warn.gamma_multiply(0.5)))
                    .corner_radius(5.0)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        if !ui.is_sizing_pass() {
                            ui.set_width(ui.available_width());
                        }
                        ui.horizontal(|ui| {
                            let (icon_rect, _) =
                                ui.allocate_exact_size(egui::Vec2::splat(14.0), egui::Sense::hover());
                            paint_icon(ui.painter(), icon_rect, IconKind::Warning, tokens.warn);
                            ui.colored_label(
                                tokens.warn,
                                egui::RichText::new(t("modals.discogs.missing_token")).small(),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(t("modals.discogs.configure_token")).clicked() {
                                    action = Some(DiscogsDialogAction::OpenSettings);
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }

            let busy = dlg.searching || dlg.fetching_detail;
            let can_search = has_token && !busy;
            if draw_search_bar(
                ui,
                tokens,
                t("modals.discogs.artist"),
                &mut dlg.artist_query,
                t("modals.discogs.query"),
                &mut dlg.release_query,
                can_search,
                busy,
            ) {
                action = Some(DiscogsDialogAction::Search {
                    artist: dlg.artist_query.trim().to_string(),
                    query: dlg.release_query.trim().to_string(),
                });
            }

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.checkbox(
                    &mut dlg.normalize_vinyl_pos,
                    t("modals.discogs.normalize_vinyl"),
                );
                ui.checkbox(&mut dlg.fetch_cover, t("modals.discogs.fetch_cover"));
            });

            if let Some(ref err) = dlg.error {
                ui.add_space(4.0);
                draw_error_banner(ui, tokens, err);
            }
            ui.add_space(6.0);

            let candidates_ui: Vec<LookupCandidate<'_>> = dlg
                .candidates
                .iter()
                .map(|c| {
                    let mut meta = Vec::new();
                    if !c.label.is_empty() {
                        meta.push(c.label.as_str());
                    }
                    if let Some(catno) = non_empty_catno(&c.catno) {
                        meta.push(catno);
                    }
                    if !c.format.is_empty() {
                        meta.push(c.format.as_str());
                    }
                    let title_line = if c.artist.is_empty() {
                        c.title.clone()
                    } else {
                        format!("{} - {}", c.artist, c.title)
                    };
                    LookupCandidate {
                        selected: dlg.selected_id == Some(c.id),
                        title_line,
                        year_badge: (!c.year.is_empty()).then_some(c.year.as_str()),
                        meta_line: meta.join(" · "),
                    }
                })
                .collect();

            let cov_tex = if let Some((ref rel, ref cov)) = dlg.detail {
                let tex_id = format!("discogs_cov_{}", rel.id);
                dlg.cover_cache.ensure_loaded(ctx, &tex_id, cov.as_deref())
            } else {
                None
            };

            let detail_pos_strings: Vec<String>;
            let detail_rows: Vec<LookupTrackRow<'_>>;
            let detail_ui = if let Some((ref rel, ref cov)) = dlg.detail {
                let cov_note = cov
                    .as_ref()
                    .map(|b| {
                        let kb_s = format!("{:.0}", b.len() as f32 / 1024.0);
                        tf("modals.musicbrainz.cover_kb", &[("kb", &kb_s)])
                    })
                    .unwrap_or_else(|| t("modals.musicbrainz.no_cover").into());

                let mut label_parts = Vec::new();
                if !rel.label.is_empty() {
                    label_parts.push(rel.label.as_str());
                }
                if let Some(catno) = non_empty_catno(&rel.catno) {
                    label_parts.push(catno);
                }
                if !rel.year.is_empty() {
                    label_parts.push(rel.year.as_str());
                }

                let styles = if rel.styles.is_empty() {
                    rel.genres.join(", ")
                } else {
                    rel.styles.join(", ")
                };
                let mut second_parts = Vec::new();
                if !styles.is_empty() {
                    second_parts.push(styles);
                }
                if !rel.format.is_empty() {
                    second_parts.push(rel.format.clone());
                }
                second_parts.push(cov_note);

                let header_title = if rel.artist.is_empty() {
                    rel.title.clone()
                } else {
                    format!("{} - {}", rel.artist, rel.title)
                };

                detail_pos_strings = rel
                    .tracks
                    .iter()
                    .enumerate()
                    .map(|(idx, trk)| {
                        if trk.position.is_empty() {
                            format!("{}", idx + 1)
                        } else {
                            trk.position.clone()
                        }
                    })
                    .collect();

                detail_rows = rel
                    .tracks
                    .iter()
                    .enumerate()
                    .map(|(idx, trk)| LookupTrackRow {
                        pos: &detail_pos_strings[idx],
                        remote_title: &trk.title,
                        duration_ms: trk.duration_ms,
                        local_title: dlg
                            .tracks
                            .get(idx)
                            .and_then(|lt| lt.tags.get_first("TITLE")),
                    })
                    .collect();

                Some((
                    LookupDetailHeader {
                        title: header_title,
                        meta_lines: vec![label_parts.join(" · "), second_parts.join(" · ")],
                        cover_tex: cov_tex,
                    },
                    detail_rows.as_slice(),
                ))
            } else {
                None
            };

            let can_apply = dlg.detail.is_some() && !dlg.tracks.is_empty() && !dlg.fetching_detail;
            let split_res = draw_lookup_split_panes(
                ui,
                tokens,
                t("modals.discogs.candidates"),
                &candidates_ui,
                "discogs_candidates_scroll",
                t("modals.discogs.preview"),
                detail_ui,
                "discogs_detail_scroll",
                t("modals.discogs.select_prompt"),
                dlg.tracks.len(),
                can_apply,
                t("modals.discogs.apply_tags"),
                busy,
            );

            if let Some(idx) = split_res.clicked_candidate
                && let Some(cand) = dlg.candidates.get(idx)
            {
                dlg.selected_id = Some(cand.id);
                action = Some(DiscogsDialogAction::FetchDetail {
                    release_id: cand.id,
                    fetch_cover: dlg.fetch_cover,
                });
            }
            if split_res.apply_clicked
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
            if split_res.close_clicked {
                request_close = true;
            }
        },
    );

    if request_close {
        open = false;
    }
    dlg.open = open;
    action
}
