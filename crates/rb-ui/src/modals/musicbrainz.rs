use super::release_lookup::{
    CoverPreviewCache, LookupCandidate, LookupDetailHeader, LookupTrackRow, draw_error_banner,
    draw_lookup_split_panes, draw_search_bar,
};
use crate::i18n::{t, tf};
use crate::theme::ThemeTokens;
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
    pub(crate) candidates: Vec<MbReleaseCandidate>,
    pub(crate) selected_mbid: Option<String>,
    pub(crate) detail: Option<(MbReleaseCandidate, Option<Vec<u8>>)>,
    pub(crate) error: Option<String>,
    cover_cache: CoverPreviewCache,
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
            candidates: Vec::new(),
            selected_mbid: None,
            detail: None,
            error: None,
            cover_cache: CoverPreviewCache::default(),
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
        self.cover_cache.reset();
        self.open = true;
    }

    pub(crate) fn begin_search(&mut self) {
        self.searching = true;
        self.error = None;
        self.cover_cache.reset();
    }

    pub(crate) fn begin_detail(&mut self) {
        self.fetching_detail = true;
        self.error = None;
        self.cover_cache.reset();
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
        self.cover_cache.reset();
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
    let mut request_close = false;

    super::show_themed_window(
        ctx,
        t("modals.musicbrainz.title"),
        &mut open,
        tokens,
        [820.0, 560.0],
        true,
        Some("kassette_musicbrainz_lookup"),
        |ui| {
            let busy = dlg.searching || dlg.fetching_detail;
            if draw_search_bar(
                ui,
                tokens,
                t("modals.musicbrainz.artist"),
                &mut dlg.artist_query,
                t("modals.musicbrainz.album"),
                &mut dlg.album_query,
                !busy,
                busy,
            ) {
                action = Some(MbDialogAction::Search {
                    artist: dlg.artist_query.clone(),
                    album: dlg.album_query.clone(),
                });
            }

            ui.add_space(4.0);
            ui.checkbox(&mut dlg.fetch_cover, t("modals.musicbrainz.fetch_cover"));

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
                    if !c.country.is_empty() {
                        meta.push(c.country.clone());
                    }
                    if c.track_count > 0 {
                        meta.push(format!("{} trk", c.track_count));
                    }
                    let title_line = if c.artist.is_empty() {
                        c.title.clone()
                    } else {
                        format!("{} - {}", c.artist, c.title)
                    };
                    let year = c.date.split('-').next().unwrap_or("");
                    LookupCandidate {
                        selected: dlg.selected_mbid.as_deref() == Some(c.mbid.as_str()),
                        title_line,
                        year_badge: (!year.is_empty()).then_some(year),
                        meta_line: meta.join(" · "),
                    }
                })
                .collect();

            let cov_tex = if let Some((ref rel, ref cov)) = dlg.detail {
                let tex_id = format!("mb_cov_{}", rel.mbid);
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

                let mut line1 = Vec::new();
                if !rel.label.is_empty() {
                    line1.push(rel.label.as_str());
                }
                if !rel.country.is_empty() {
                    line1.push(rel.country.as_str());
                }
                if !rel.date.is_empty() {
                    line1.push(rel.date.as_str());
                }

                let header_title = if rel.artist.is_empty() {
                    rel.title.clone()
                } else {
                    format!("{} - {}", rel.artist, rel.title)
                };

                detail_pos_strings = rel
                    .tracks
                    .iter()
                    .map(|t| t.number.to_string())
                    .collect();

                detail_rows = rel
                    .tracks
                    .iter()
                    .enumerate()
                    .map(|(idx, trk)| LookupTrackRow {
                        pos: &detail_pos_strings[idx],
                        remote_title: &trk.title,
                        duration_ms: trk.length_ms,
                        local_title: dlg
                            .tracks
                            .get(idx)
                            .and_then(|lt| lt.tags.get_first("TITLE")),
                    })
                    .collect();

                Some((
                    LookupDetailHeader {
                        title: header_title,
                        meta_lines: vec![line1.join(" · "), cov_note],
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
                t("modals.musicbrainz.candidates"),
                &candidates_ui,
                "mb_candidates_scroll",
                t("modals.musicbrainz.preview"),
                detail_ui,
                "mb_detail_scroll",
                t("modals.musicbrainz.select_prompt"),
                dlg.tracks.len(),
                can_apply,
                t("modals.musicbrainz.apply_tags_cover"),
                busy,
            );

            if let Some(idx) = split_res.clicked_candidate
                && let Some(cand) = dlg.candidates.get(idx)
            {
                dlg.selected_mbid = Some(cand.mbid.clone());
                action = Some(MbDialogAction::FetchDetail {
                    mbid: cand.mbid.clone(),
                    fetch_cover: dlg.fetch_cover,
                });
            }
            if split_res.apply_clicked
                && let Some((ref release, ref cover_bytes)) = dlg.detail
            {
                action = Some(MbDialogAction::Apply {
                    tracks: dlg.tracks.clone(),
                    release: Box::new(release.clone()),
                    cover_bytes: cover_bytes.clone(),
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
