use crate::i18n::{t, tf};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use eframe::egui;
use rb_core::Track;
use rb_services::musicbrainz::MbReleaseCandidate;

pub(crate) struct MusicBrainzDialog {
    pub(crate) open: bool,
    pub(crate) artist_query: String,
    pub(crate) album_query: String,
    pub(crate) tracks: Vec<Track>,
    pub(crate) searching: bool,
    pub(crate) fetching_detail: bool,
    pub(crate) fetch_cover: bool,
    pub(crate) link_only: bool,
    pub(crate) candidates: Vec<MbReleaseCandidate>,
    pub(crate) selected_mbid: Option<String>,
    pub(crate) detail: Option<(MbReleaseCandidate, Option<Vec<u8>>)>,
    pub(crate) error: Option<String>,
}

impl Default for MusicBrainzDialog {
    fn default() -> Self {
        Self {
            open: false,
            artist_query: String::new(),
            album_query: String::new(),
            tracks: Vec::new(),
            searching: false,
            fetching_detail: false,
            fetch_cover: true,
            link_only: false,
            candidates: Vec::new(),
            selected_mbid: None,
            detail: None,
            error: None,
        }
    }
}

impl MusicBrainzDialog {
    pub(crate) fn open_for_tracks(&mut self, tracks: Vec<Track>) {
        if tracks.is_empty() {
            return;
        }
        let first = &tracks[0];
        self.artist_query = first
            .tags
            .get_first("ALBUM ARTIST")
            .or_else(|| first.tags.get_first("ARTIST"))
            .unwrap_or("")
            .to_string();
        self.album_query = first.tags.get_first("ALBUM").unwrap_or("").to_string();
        self.tracks = tracks;
        self.candidates.clear();
        self.selected_mbid = None;
        self.detail = None;
        self.error = None;
        self.open = true;
    }

    pub(crate) fn begin_search(&mut self) {
        self.searching = true;
        self.error = None;
    }

    pub(crate) fn begin_detail(&mut self) {
        self.fetching_detail = true;
        self.error = None;
    }

    pub(crate) fn on_search_done(&mut self, res: Result<Vec<MbReleaseCandidate>, String>) {
        self.searching = false;
        match res {
            Ok(candidates) => {
                self.error = None;
                self.candidates = candidates;
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub(crate) fn on_detail_done(
        &mut self,
        res: Result<(MbReleaseCandidate, Option<Vec<u8>>), String>,
    ) {
        self.fetching_detail = false;
        match res {
            Ok(pair) => {
                self.error = None;
                self.detail = Some(pair);
            }
            Err(e) => self.error = Some(e),
        }
    }
}

pub(crate) enum MbDialogAction {
    Search { artist: String, album: String },
    FetchDetail { mbid: String, fetch_cover: bool },
    Apply {
        tracks: Vec<Track>,
        release: Box<MbReleaseCandidate>,
        cover_bytes: Option<Vec<u8>>,
        link_only: bool,
    },
}

pub(crate) fn show_musicbrainz_dialog(
    ctx: &egui::Context,
    dlg: &mut MusicBrainzDialog,
    tokens: &ThemeTokens,
) -> Option<MbDialogAction> {
    if !dlg.open {
        return None;
    }
    let mut action = None;
    let mut open = dlg.open;

    super::show_themed_window(
        ctx,
        t("modals.musicbrainz.title"),
        &mut open,
        tokens,
        [660.0, 440.0],
        true,
        None,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                let avail = ui.available_width();
                let artist_w = (avail * 0.30).clamp(110.0, 190.0);
                let album_w = (avail * 0.34).clamp(120.0, 220.0);
                ui.label(t("modals.musicbrainz.artist"));
                ui.add_sized([artist_w, 20.0], egui::TextEdit::singleline(&mut dlg.artist_query));
                ui.label(t("modals.musicbrainz.album"));
                ui.add_sized([album_w, 20.0], egui::TextEdit::singleline(&mut dlg.album_query));
                if ui
                    .add_enabled(!dlg.searching, egui::Button::new(t("common.search")))
                    .clicked()
                {
                    action = Some(MbDialogAction::Search {
                        artist: dlg.artist_query.clone(),
                        album: dlg.album_query.clone(),
                    });
                }
                if dlg.searching || dlg.fetching_detail {
                    ui.spinner();
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut dlg.link_only, t("modals.musicbrainz.link_only"));
                ui.add_enabled(
                    !dlg.link_only,
                    egui::Checkbox::new(&mut dlg.fetch_cover, t("modals.musicbrainz.fetch_cover")),
                );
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
                cols[0].strong(t("modals.musicbrainz.candidates"));
                egui::ScrollArea::vertical()
                    .id_salt("mb_candidates_scroll")
                    .max_height(list_max_h)
                    .show_kassette(&mut cols[0], |ui| {
                        for c in &dlg.candidates {
                            let selected = dlg.selected_mbid.as_deref() == Some(c.mbid.as_str());
                            let lbl = format!(
                                "{} — {} [{} · {} · {} trk]",
                                c.artist, c.title, c.date, c.country, c.track_count
                            );
                            if ui.selectable_label(selected, lbl).clicked() {
                                dlg.selected_mbid = Some(c.mbid.clone());
                                action = Some(MbDialogAction::FetchDetail {
                                    mbid: c.mbid.clone(),
                                    fetch_cover: dlg.fetch_cover && !dlg.link_only,
                                });
                            }
                        }
                    });

                cols[1].strong(t("modals.musicbrainz.preview"));
                egui::ScrollArea::vertical()
                    .id_salt("mb_detail_scroll")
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
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · {} · {}",
                                    rel.label, rel.date, cov_note
                                ))
                                .small()
                                .weak(),
                            );
                            ui.separator();
                            for (idx, t) in rel.tracks.iter().enumerate() {
                                let local_title = dlg
                                    .tracks
                                    .get(idx)
                                    .and_then(|lt| lt.tags.get_first("TITLE"))
                                    .unwrap_or("-");
                                let len_str = t
                                    .length_ms
                                    .map(|ms| format!(" ({})", rb_core::format_duration_ms(ms)))
                                    .unwrap_or_default();
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}. {}{}  <-  {}",
                                        t.number, t.title, len_str, local_title
                                    ))
                                    .small(),
                                );
                            }
                        } else {
                            ui.colored_label(
                                tokens.text_muted,
                                t("modals.musicbrainz.select_prompt"),
                            );
                        }
                    });
            });

            ui.separator();
            let can_apply = dlg.detail.is_some() && !dlg.tracks.is_empty() && !dlg.fetching_detail;
            let apply_label = if dlg.link_only {
                t("modals.musicbrainz.link_release")
            } else {
                t("modals.musicbrainz.apply_tags_cover")
            };
            if ui
                .add_enabled(can_apply, egui::Button::new(apply_label))
                .clicked()
                && let Some((ref release, ref cover_bytes)) = dlg.detail
            {
                action = Some(MbDialogAction::Apply {
                    tracks: dlg.tracks.clone(),
                    release: Box::new(release.clone()),
                    cover_bytes: (!dlg.link_only).then(|| cover_bytes.clone()).flatten(),
                    link_only: dlg.link_only,
                });
            }
        });

    if matches!(action, Some(MbDialogAction::Apply { .. })) {
        dlg.open = false;
    } else {
        dlg.open = open;
    }
    action
}

