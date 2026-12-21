use crate::RustbarApp;
use crate::panes::PendingAction;
use crate::theme::ThemeTokens;
use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Sense, Vec2};
use rb_core::{Track, TrackId};

pub(crate) struct LyricsState {
    pub(crate) track_id: Option<TrackId>,
    pub(crate) lines: Vec<LyricLine>,
    pub(crate) is_synced: bool,
    pub(crate) follow_selection: bool,
    pub(crate) backdrop: bool,
    pub(crate) loading: Option<TrackId>,
    pub(crate) fetching: Option<TrackId>,
    pub(crate) fetch_status: Option<(TrackId, String)>,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LyricLine {
    pub(crate) timestamp_ms: Option<u64>,
    pub(crate) text: String,
}

pub(crate) fn parse_lyrics(raw: &str) -> (Vec<LyricLine>, bool) {
    let mut synced = Vec::new();
    let mut plain = Vec::new();

    for raw_line in raw.lines() {
        let mut rest = raw_line.trim();
        let mut stamps = Vec::new();
        while rest.starts_with('[')
            && let Some(end) = rest.find(']')
        {
            let tag = &rest[1..end];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                stamps.push(ms);
                rest = rest[end + 1..].trim_start();
            } else {
                // Metadata tag like [ar:...], [ti:...], skip bracket if timed line or stop
                rest = rest[end + 1..].trim_start();
                break;
            }
        }
        if stamps.is_empty() {
            plain.push(LyricLine {
                timestamp_ms: None,
                text: raw_line.trim_end().to_string(),
            });
        } else {
            for ts in stamps {
                synced.push(LyricLine {
                    timestamp_ms: Some(ts),
                    text: rest.to_string(),
                });
            }
        }
    }

    if !synced.is_empty() {
        synced.sort_by_key(|l| l.timestamp_ms.unwrap_or(0));
        (synced, true)
    } else {
        (plain, false)
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (min_s, sec_s) = tag.split_once(':')?;
    let mins: u64 = min_s.trim().parse().ok()?;
    let (sec_part, frac_ms) = if let Some((s, frac)) = sec_s.split_once('.') {
        let s_val: u64 = s.trim().parse().ok()?;
        let frac = frac.trim();
        let ms = match frac.len() {
            0 => 0,
            1 => frac.parse::<u64>().ok()? * 100,
            2 => frac.parse::<u64>().ok()? * 10,
            _ => frac[..3].parse::<u64>().ok()?,
        };
        (s_val, ms)
    } else {
        (sec_s.trim().parse::<u64>().ok()?, 0)
    };
    Some(mins * 60_000 + sec_part * 1000 + frac_ms)
}

pub(crate) fn load_lyrics_for_track(track: &Track) -> (Vec<LyricLine>, bool) {
    if !track.is_stream() {
        for ext in ["lrc", "LRC", "txt"] {
            let candidate = track.path.with_extension(ext);
            if candidate.is_file()
                && let Ok(text) = std::fs::read_to_string(&candidate)
            {
                return parse_lyrics(&text);
            }
        }
    }
    if let Some(embedded) = track
        .tags
        .get_first("LYRICS")
        .or_else(|| track.tags.get_first("UNSYNCEDLYRICS"))
    {
        return parse_lyrics(embedded);
    }
    (Vec::new(), false)
}

pub(crate) fn show_lyrics_pane(
    app: &mut RustbarApp,
    action: &mut PendingAction,
    tokens: ThemeTokens,
    ui: &mut egui::Ui,
) {
    let sel_tid = app
        .primary_row
        .and_then(|r| app.visible_track_ids.get(r).copied());
    let target_tid = if app.lyrics.follow_selection {
        sel_tid.or(app.playback.playing_track_id)
    } else {
        app.playback.playing_track_id.or(sel_tid)
    };

    ui.horizontal(|ui| {
        let follow_lbl = if app.lyrics.follow_selection {
            "Follow: Selection"
        } else {
            "Follow: Playing"
        };
        if ui.small_button(follow_lbl).clicked() {
            app.lyrics.follow_selection = !app.lyrics.follow_selection;
        }
        if ui
            .selectable_label(app.lyrics.backdrop, "Backdrop")
            .on_hover_text("Show dimmed album cover behind lyrics")
            .clicked()
        {
            app.lyrics.backdrop = !app.lyrics.backdrop;
        }
        if let Some(tid) = target_tid {
            let fetching = app.lyrics.fetching == Some(tid);
            let btn_lbl = if fetching { "Fetching..." } else { "Fetch Lyrics" };
            if ui
                .add_enabled(!fetching, egui::Button::new(btn_lbl).small())
                .on_hover_text("Fetch synced (.lrc) or plain lyrics from LRCLIB.net")
                .clicked()
            {
                action.tools.fetch_lyrics = Some(tid);
            }
        }
        if app.lyrics.is_synced {
            ui.label(RichText::new("Synced").small().color(tokens.accent));
        }
    });
    ui.separator();

    let Some(tid) = target_tid else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No track selected.").weak());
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
                app.db_path.clone(),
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
            .map(|(_, s)| s.as_str());
        let (msg, col) = if app.lyrics.fetching == Some(tid) {
            ("Fetching lyrics from LRCLIB...", tokens.accent)
        } else if app.lyrics.loading == Some(tid) {
            ("Loading lyrics...", tokens.text_muted)
        } else if let Some(s) = status_msg {
            let c = if s.starts_with("Fetch failed") {
                tokens.danger
            } else {
                tokens.text_muted
            };
            (s, c)
        } else {
            ("No lyrics found.", tokens.text_muted)
        };
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(msg).color(col));
        });
        return;
    }

    let is_active_playing = app.playback.playing_track_id == Some(tid);
    let pos_ms = app.audio.metrics.position_ms();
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
        .show_rows(ui, row_h, line_count, |ui, row_range| {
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
                    action.queue.seek_ms = Some(ts);
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synced_lrc_timestamps_and_multi_tags() {
        let raw = "[ti:Song]\n[00:12.50][01:02.00]Chorus line\n[00:05.125]Intro line\n";
        let (lines, synced) = parse_lyrics(raw);
        assert!(synced);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].timestamp_ms, Some(5125));
        assert_eq!(lines[0].text, "Intro line");
        assert_eq!(lines[1].timestamp_ms, Some(12_500));
        assert_eq!(lines[2].timestamp_ms, Some(62_000));
    }
}

