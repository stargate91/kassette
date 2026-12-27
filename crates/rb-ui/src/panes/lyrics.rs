use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::panes::{PaneKind, PendingAction, pane_count_in_tree, pane_header_bar};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crate::widgets::pane_pill_button;
use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Sense, Vec2};
use rb_core::TrackId;
use rb_services::lyrics::LyricLine;

#[derive(Clone)]
pub(crate) enum LyricsFetchStatus {
    NotFound,
    Failed(String),
}

pub(crate) struct LyricsState {
    pub(crate) track_id: Option<TrackId>,
    pub(crate) lines: Vec<LyricLine>,
    pub(crate) is_synced: bool,
    pub(crate) follow_selection: bool,
    pub(crate) backdrop: bool,
    pub(crate) loading: Option<TrackId>,
    pub(crate) fetching: Option<TrackId>,
    pub(crate) fetch_status: Option<(TrackId, LyricsFetchStatus)>,
    pub(crate) last_scrolled: Option<usize>,
}

impl LyricsState {
    pub(crate) fn new(backdrop: bool) -> Self {
        Self {
            track_id: None,
            lines: Vec::new(),
            is_synced: false,
            follow_selection: false,
            backdrop,
            loading: None,
            fetching: None,
            fetch_status: None,
            last_scrolled: None,
        }
    }

    pub(crate) fn on_local_loaded(
        &mut self,
        track_id: TrackId,
        lines: Vec<LyricLine>,
        is_synced: bool,
    ) {
        if self.loading == Some(track_id) {
            self.loading = None;
        }
        if self.track_id == Some(track_id) {
            self.lines = lines;
            self.is_synced = is_synced;
            self.last_scrolled = None;
        }
    }

    pub(crate) fn on_fetched(
        &mut self,
        track_id: TrackId,
        result: Result<Option<String>, String>,
    ) -> Result<bool, String> {
        if self.fetching == Some(track_id) {
            self.fetching = None;
        }
        match result {
            Ok(Some(raw)) => {
                if self.track_id == Some(track_id) {
                    let (lines, synced) = rb_services::lyrics::parse_lyrics(&raw);
                    self.lines = lines;
                    self.is_synced = synced;
                    self.last_scrolled = None;
                    self.fetch_status = None;
                }
                Ok(true)
            }
            Ok(None) => {
                self.fetch_status = Some((track_id, LyricsFetchStatus::NotFound));
                Ok(false)
            }
            Err(e) => {
                self.fetch_status = Some((track_id, LyricsFetchStatus::Failed(e.clone())));
                Err(e)
            }
        }
    }
}

pub(crate) fn show_lyrics_pane(
    app: &mut KassetteApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let sel_tid = app
        .playlist
        .primary_row
        .and_then(|r| app.playlist.visible_track_ids.get(r).copied());
    let target_tid = if app.lyrics.follow_selection {
        sel_tid.or(app.playback.playing_track_id)
    } else {
        app.playback.playing_track_id.or(sel_tid)
    };

    let close_kind = (pane_count_in_tree(&app.tree) > 1).then_some(PaneKind::Lyrics);
    pane_header_bar(ui, action, tokens, close_kind, |ui, action| {
        ui.strong(t("lyrics.title"));
        let follow_lbl = if app.lyrics.follow_selection {
            t("artwork.follow_selection")
        } else {
            t("artwork.follow_playing")
        };
        if pane_pill_button(ui, follow_lbl, app.lyrics.follow_selection, tokens).clicked() {
            app.lyrics.follow_selection = !app.lyrics.follow_selection;
        }
        if pane_pill_button(ui, t("lyrics.backdrop"), app.lyrics.backdrop, tokens)
            .on_hover_text(t("lyrics.backdrop_tip"))
            .clicked()
        {
            app.lyrics.backdrop = !app.lyrics.backdrop;
        }
        if let Some(tid) = target_tid {
            let fetching = app.lyrics.fetching == Some(tid);
            let btn_lbl = if fetching {
                t("lyrics.fetching")
            } else {
                t("lyrics.fetch_lyrics")
            };
            if ui
                .add_enabled_ui(!fetching, |ui| pane_pill_button(ui, btn_lbl, fetching, tokens))
                .inner
                .on_hover_text(t("lyrics.fetch_tip"))
                .clicked()
            {
                action.tools.fetch_lyrics = Some(tid);
            }
        }
        if app.lyrics.is_synced {
            ui.label(RichText::new(t("lyrics.synced")).small().color(tokens.accent));
        }
    });

    let Some(tid) = target_tid else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(t("lyrics.no_track_selected")).weak());
        });
        return;
    };

    if app.lyrics.track_id != Some(tid) {
        app.lyrics.track_id = Some(tid);
        app.lyrics.lines.clear();
        app.lyrics.is_synced = false;
        app.lyrics.last_scrolled = None;
        if app
            .lyrics
            .fetch_status
            .as_ref()
            .is_some_and(|(id, _)| *id != tid)
        {
            app.lyrics.fetch_status = None;
        }
        if let Some(t) = app.get_track(tid).cloned() {
            app.lyrics.loading = Some(tid);
            crate::jobs::spawn_load_local_lyrics(
                app.db.path.clone(),
                t,
                app.bg_tx.clone(),
            );
        } else {
            app.lyrics.loading = None;
        }
    }

    // Optional dimmed cover art backdrop behind the lyrics area
    let body_rect = ui.available_rect_before_wrap();
    if app.lyrics.backdrop
        && let Some(t) = app.get_track(tid)
        && let Some((tex_id, _)) = app
            .artwork_cache
            .borrow_mut()
            .get_or_request_thumb_for_track(t)
    {
        let side = body_rect.width().min(body_rect.height()).max(64.0);
        let img_rect = Rect::from_center_size(body_rect.center(), Vec2::splat(side));
        let p = ui.painter_at(body_rect);
        p.image(
            tex_id,
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::from_rgba_unmultiplied(255, 255, 255, if tokens.is_dark { 28 } else { 22 }),
        );
    }

    if app.lyrics.lines.is_empty() {
        let status_msg = app
            .lyrics
            .fetch_status
            .as_ref()
            .filter(|(id, _)| *id == tid)
            .map(|(_, s)| s);
        let (msg, col) = if app.lyrics.fetching == Some(tid) {
            (t("lyrics.fetching_status").to_string(), tokens.accent)
        } else if app.lyrics.loading == Some(tid) {
            (t("lyrics.loading_status").to_string(), tokens.text_muted)
        } else if let Some(s) = status_msg {
            match s {
                LyricsFetchStatus::NotFound => {
                    (t("lyrics.lrclib_not_found").to_string(), tokens.text_muted)
                }
                LyricsFetchStatus::Failed(e) => {
                    (tf("lyrics.fetch_failed", &[("err", e)]), tokens.danger)
                }
            }
        } else {
            (t("lyrics.not_found").to_string(), tokens.text_muted)
        };
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(msg).color(col));
        });
        return;
    }

    let is_active_playing = app.playback.playing_track_id == Some(tid);
    let pos_ms = app.active_position_ms();
    let active_idx = if app.lyrics.is_synced && is_active_playing {
        let pp = app
            .lyrics
            .lines
            .partition_point(|l| l.timestamp_ms.unwrap_or(0) <= pos_ms);
        pp.checked_sub(1)
    } else {
        None
    };

    let accent = tokens.accent;
    let line_count = app.lyrics.lines.len();
    let row_h = (ui.text_style_height(&egui::TextStyle::Body) * 1.45).max(26.0);
    let need_scroll = active_idx.filter(|&a| app.lyrics.last_scrolled != Some(a));

    egui::ScrollArea::vertical()
        .id_salt("lyrics_scroll")
        .auto_shrink([false, false])
        .show_rows_kassette(ui, row_h, line_count, |ui, row_range| {
            if let Some(target_idx) = need_scroll
                && !row_range.contains(&target_idx)
            {
                let stride = row_h + ui.spacing().item_spacing.y;
                let y = ui.min_rect().top() + target_idx as f32 * stride;
                let target_rect = Rect::from_min_size(
                    Pos2::new(ui.min_rect().left(), y),
                    Vec2::new(10.0, row_h),
                );
                ui.scroll_to_rect(target_rect, Some(egui::Align::Center));
                app.lyrics.last_scrolled = Some(target_idx);
            }
            let row_w = ui.available_width().max(40.0);
            for i in row_range {
                let Some(line) = app.lyrics.lines.get(i) else {
                    continue;
                };
                let is_cur = active_idx == Some(i);
                let txt = if line.text.is_empty() { " " } else { line.text.as_str() };
                let mut rt = RichText::new(txt);
                if is_cur {
                    rt = rt.size(16.5).strong().color(accent);
                } else if app.lyrics.is_synced && line.timestamp_ms.is_some() {
                    let dist = active_idx.map(|a| a.abs_diff(i)).unwrap_or(4);
                    let col = if dist <= 1 {
                        tokens.text_primary.gamma_multiply(0.72)
                    } else {
                        tokens.text_muted.gamma_multiply(0.78)
                    };
                    rt = rt.size(13.5).color(col);
                } else {
                    rt = rt.size(13.5).color(tokens.text_primary);
                }
                let resp = ui.add_sized(
                    [row_w, row_h],
                    egui::Label::new(rt).truncate().sense(Sense::click()),
                );
                if is_cur && app.lyrics.last_scrolled != Some(i) {
                    app.lyrics.last_scrolled = Some(i);
                    resp.scroll_to_me(Some(egui::Align::Center));
                }
                if resp.clicked()
                    && is_active_playing
                    && let Some(ts) = line.timestamp_ms
                {
                    action.playlist.seek_ms = Some(ts);
                }
            }
        });
}

