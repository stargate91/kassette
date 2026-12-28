use crate::KassetteApp;
use crate::i18n::{t, tf};
use crate::panes::{PaneKind, PendingAction, pane_count_in_tree, pane_header_bar};
use crate::theme::{KassetteScrollAreaExt, ThemeTokens};
use crate::widgets::pane_pill_button;
use eframe::egui;
use egui::{Pos2, Rect, RichText, Sense, Vec2};
use rb_core::{Track, TrackId};
use rb_services::lyrics::LyricLine;
use std::collections::HashSet;

#[derive(Clone)]
pub(crate) enum LyricsFetchStatus {
    NotFound,
    Failed(String),
}

#[derive(Default)]
pub(crate) struct LyricsState {
    pub(crate) track_id: Option<TrackId>,
    pub(crate) lines: Vec<LyricLine>,
    pub(crate) is_synced: bool,
    pub(crate) follow_selection: bool,
    pub(crate) local_checked_tid: Option<TrackId>,
    pub(crate) loading: Option<TrackId>,
    pub(crate) fetching: Option<TrackId>,
    pub(crate) fetch_status: Option<(TrackId, LyricsFetchStatus)>,
    pub(crate) last_scrolled: Option<usize>,
    pub(crate) auto_attempted: HashSet<String>,
}

impl LyricsState {
    pub(crate) fn seed_auto_attempted(&mut self, keys: HashSet<String>) {
        self.auto_attempted.extend(keys);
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
            self.local_checked_tid = Some(track_id);
            self.lines = lines;
            self.is_synced = is_synced;
            self.last_scrolled = None;
        }
    }

    pub(crate) fn active_line_index(&self, is_playing_track: bool, pos_ms: u64) -> Option<usize> {
        if !self.is_synced || !is_playing_track {
            return None;
        }
        let pp = self
            .lines
            .partition_point(|l| l.timestamp_ms.unwrap_or(0) <= pos_ms);
        pp.checked_sub(1)
    }

    pub(crate) fn empty_status_message(
        &self,
        tid: TrackId,
        tokens: &ThemeTokens,
    ) -> (String, egui::Color32) {
        let status_msg = self
            .fetch_status
            .as_ref()
            .filter(|(id, _)| *id == tid)
            .map(|(_, s)| s);
        if self.fetching == Some(tid) {
            (t("lyrics.fetching_status").to_string(), tokens.accent)
        } else if self.loading == Some(tid) {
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

pub(crate) fn resolve_lyrics_metadata(track: &Track) -> (String, String, String) {
    let artist_val = rb_titlefmt::resolve_field("artist", track);
    let title_val = rb_titlefmt::resolve_field("title", track);
    let album_val = rb_titlefmt::resolve_field("album", track);

    let artist = if artist_val.present {
        artist_val.text.trim().to_string()
    } else {
        String::new()
    };
    let title = if title_val.present || !track.is_stream() {
        title_val.text.trim().to_string()
    } else {
        String::new()
    };
    let album = if album_val.present {
        album_val.text.trim().to_string()
    } else {
        String::new()
    };
    (artist, title, album)
}

pub(crate) fn lyrics_lookup_key(track: &Track) -> Option<String> {
    let (artist, title, _) = resolve_lyrics_metadata(track);
    let t = title.to_lowercase();
    let a = artist.to_lowercase();
    if t.is_empty() || (track.is_stream() && a.is_empty()) {
        return None;
    }
    Some(format!("{a}|{t}"))
}

pub(crate) fn ensure_lyrics_loaded(app: &mut KassetteApp, tid: TrackId) {
    if app.lyrics.track_id == Some(tid) {
        return;
    }
    app.lyrics.track_id = Some(tid);
    app.lyrics.local_checked_tid = None;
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
        crate::jobs::spawn_load_local_lyrics(app.db.path.clone(), t, app.bg_tx.clone());
    } else {
        app.lyrics.loading = None;
        app.lyrics.local_checked_tid = Some(tid);
    }
}

pub(crate) fn maybe_auto_fetch_lyrics(app: &mut KassetteApp, tid: TrackId) {
    if !app.appearance.theme.auto_fetch_lyrics
        || app.lyrics.track_id != Some(tid)
        || app.lyrics.local_checked_tid != Some(tid)
        || !app.lyrics.lines.is_empty()
        || app.lyrics.loading.is_some()
        || app.lyrics.fetching.is_some()
        || app
            .lyrics
            .fetch_status
            .as_ref()
            .is_some_and(|(id, _)| *id == tid)
    {
        return;
    }
    let Some(t) = app.get_track(tid).cloned() else {
        return;
    };
    let Some(key) = lyrics_lookup_key(&t) else {
        return;
    };
    if app.lyrics.auto_attempted.contains(&key) {
        return;
    }
    let Some(writer) = app.db.clone_writer() else {
        return;
    };
    app.lyrics.auto_attempted.insert(key);
    app.lyrics.fetching = Some(tid);
    app.lyrics.fetch_status = None;
    app.active_bg_jobs += 1;
    crate::jobs::spawn_lyrics_fetch(writer, tid, t, app.bg_tx.clone());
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
    pane_header_bar(ui, action, tokens, close_kind, |ui, _action| {
        ui.strong(t("lyrics.title"));
        let follow_lbl = if app.lyrics.follow_selection {
            t("artwork.follow_selection")
        } else {
            t("artwork.follow_playing")
        };
        if pane_pill_button(ui, follow_lbl, app.lyrics.follow_selection, tokens).clicked() {
            app.lyrics.follow_selection = !app.lyrics.follow_selection;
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

    ensure_lyrics_loaded(app, tid);
    maybe_auto_fetch_lyrics(app, tid);

    if app.lyrics.lines.is_empty() {
        let (msg, col) = app.lyrics.empty_status_message(tid, &tokens);
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(msg).color(col));
        });
        return;
    }

    let is_active_playing = app.playback.playing_track_id == Some(tid);
    let pos_ms = app.active_position_ms();
    let active_idx = app.lyrics.active_line_index(is_active_playing, pos_ms);

    let accent = tokens.accent;
    let line_count = app.lyrics.lines.len();
    let row_h = (ui.text_style_height(&egui::TextStyle::Body) * 1.45).max(26.0);
    let need_scroll = active_idx.filter(|&a| app.lyrics.last_scrolled != Some(a));

    egui::ScrollArea::vertical()
        .id_salt("lyrics_scroll")
        .auto_shrink([false, false])
        .show_rows_kassette(ui, row_h, line_count, |ui, row_range| {
            scroll_lyrics_to_active_if_offscreen(
                ui,
                &row_range,
                row_h,
                need_scroll,
                &mut app.lyrics.last_scrolled,
            );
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
                let (row_rect, resp) = ui.allocate_exact_size(
                    Vec2::new(row_w, row_h),
                    if is_active_playing && line.timestamp_ms.is_some() {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                if is_active_playing && line.timestamp_ms.is_some() && resp.hovered() {
                    ui.painter().rect_filled(
                        row_rect,
                        4.0,
                        tokens.bg_hover.gamma_multiply(0.55),
                    );
                }
                let galley = egui::WidgetText::from(rt).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    row_w,
                    egui::TextStyle::Body,
                );
                let text_pos = Pos2::new(
                    row_rect.left(),
                    row_rect.center().y - galley.size().y * 0.5,
                );
                ui.painter_at(row_rect).galley(text_pos, galley, tokens.text_primary);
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

pub(crate) fn scroll_lyrics_to_active_if_offscreen(
    ui: &mut egui::Ui,
    row_range: &std::ops::Range<usize>,
    row_h: f32,
    need_scroll: Option<usize>,
    last_scrolled: &mut Option<usize>,
) {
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
        *last_scrolled = Some(target_idx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn lyrics_lookup_key_normalizes_and_skips_empty_or_artistless_streams() {
        let mut local = Track::new_stream(PathBuf::from("https://example.com/live"), Some("Stream"));
        assert_eq!(lyrics_lookup_key(&local), None);

        local.tags.set_single("ARTIST", "  Daft Punk ");
        local.tags.set_single("TITLE", " Veridis Quo ");
        assert_eq!(
            lyrics_lookup_key(&local).as_deref(),
            Some("daft punk|veridis quo")
        );

        let mut file_track = Track::new_stream(PathBuf::from("song.flac"), None);
        file_track.path = PathBuf::from("song.flac");
        file_track.tags.set_single("TITLE", "Untitled");
        assert_eq!(lyrics_lookup_key(&file_track).as_deref(), Some("|untitled"));
    }

    #[test]
    fn lyrics_state_tracks_local_checked_and_negative_cache() {
        let mut st = LyricsState::default();
        st.track_id = Some(TrackId(42));
        st.loading = Some(TrackId(42));
        st.on_local_loaded(TrackId(42), Vec::new(), false);
        assert_eq!(st.loading, None);
        assert_eq!(st.local_checked_tid, Some(TrackId(42)));

        let mut seeded = HashSet::new();
        seeded.insert("daft punk|veridis quo".to_string());
        st.seed_auto_attempted(seeded);
        assert!(st.auto_attempted.contains("daft punk|veridis quo"));
    }
}

