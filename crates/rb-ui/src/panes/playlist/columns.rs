use super::table::format_col0_into;
use crate::KassetteApp;
use crate::library_catalog::LibraryCatalog;
use crate::playback::PlaybackController;
use crate::playlist_state::{PlaylistDisplayRow, PlaylistWorkspace};
use eframe::egui;
use egui::Color32;
use egui_table::TableState;
use rb_core::format_duration_ms;
use rb_titlefmt::TitleFormat;
use serde::{Deserialize, Serialize};
use tracing::warn;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub title: String,
    pub pattern: String,
    pub width: f32,
}

impl ColumnSpec {
    pub(crate) const PRESETS: &'static [(&'static str, &'static str, f32)] = &[
        ("Artist / Album", "[%album artist% - ][%album%]", 240.0),
        ("Track", "[%discnumber%.]%tracknumber%", 56.0),
        ("Title", "$if2(%title%,%filename%)", 280.0),
        ("Duration", "%length%", 72.0),
        ("Codec", "%codec% [%samplerate%Hz]", 120.0),
        ("RG", "[%replaygain_track_gain%]", 80.0),
        ("Artist", "%artist%", 180.0),
        ("Album Artist", "%album artist%", 170.0),
        ("Album", "%album%", 180.0),
        ("Rating", "%rating_stars%", 92.0),
        ("Play Count", "%play_count%", 72.0),
        ("Genre", "%genre%", 110.0),
        ("BPM", "%bpm%", 56.0),
        ("Year", "%date%", 58.0),
        ("Path", "%path%", 320.0),
    ];

    pub(crate) fn matches_preset(&self, title: &str, pattern: &str) -> bool {
        self.pattern.eq_ignore_ascii_case(pattern) || self.title.eq_ignore_ascii_case(title)
    }

    pub(crate) fn toggle_preset(columns: &mut Vec<Self>, title: &str, pattern: &str, width: f32) {
        if let Some(pos) = columns.iter().position(|c| c.matches_preset(title, pattern))
            && pos > 0
        {
            columns.remove(pos);
        } else {
            columns.push(Self {
                title: title.into(),
                pattern: pattern.into(),
                width,
            });
        }
    }

    pub(crate) fn defaults() -> Vec<Self> {
        let mut cols = vec![Self {
            title: "Playing".into(),
            pattern: String::new(),
            width: 56.0,
        }];
        for &(title, pattern, width) in Self::PRESETS.iter().take(6) {
            cols.push(Self {
                title: title.into(),
                pattern: pattern.into(),
                width,
            });
        }
        cols
    }
}

pub(crate) fn compile_columns(cols: &[ColumnSpec]) -> Vec<Option<TitleFormat>> {
    cols.iter()
        .map(|c| {
            if c.pattern.is_empty() {
                None
            } else {
                match TitleFormat::compile(&c.pattern) {
                    Ok(tf) => Some(tf),
                    Err(e) => {
                        warn!("Invalid column pattern '{}' ({}): {e}", c.title, c.pattern);
                        None
                    }
                }
            }
        })
        .collect()
}

pub(crate) fn playlist_col_id(col_idx: usize) -> egui::Id {
    egui::Id::unique(("pl_col", col_idx))
}

pub(crate) fn playlist_col_range(col_idx: usize) -> egui::Rangef {
    if col_idx == 0 {
        egui::Rangef::new(36.0, 160.0)
    } else {
        egui::Rangef::new(40.0, 1400.0)
    }
}

fn approx_text_weight(s: &str) -> usize {
    s.chars()
        .map(|c| match c {
            'i' | 'l' | 'I' | '1' | '.' | ',' | ':' | ';' | '|' | '!' | '\'' | ' ' | '-' => 1,
            'W' | 'M' | 'w' | 'm' | '@' | '%' | '#' => 3,
            c if !c.is_ascii() => 3,
            _ => 2,
        })
        .sum()
}

pub(crate) fn compute_auto_fit_column_width(
    app: &KassetteApp,
    ui: &egui::Ui,
    col_nr: usize,
) -> f32 {
    let Some(col) = app.columns.get(col_nr) else {
        return playlist_col_range(col_nr).min;
    };

    let item_spacing = ui.spacing().item_spacing.x;
    let header_font = egui::TextStyle::Small.resolve(ui.style());
    let body_font = egui::FontSelection::Default.resolve(ui.style());
    let mono_small_font = egui::FontId::new(header_font.size, egui::FontFamily::Monospace);

    measure_auto_fit_column_width(
        col_nr,
        col,
        app.compiled_cols.get(col_nr).and_then(|o| o.as_ref()),
        &app.playlist,
        &app.catalog,
        &app.playback,
        ui,
        item_spacing,
        header_font,
        body_font,
        mono_small_font,
    )
}

#[allow(clippy::too_many_arguments)]
fn measure_auto_fit_column_width(
    col_nr: usize,
    col: &crate::ColumnSpec,
    compiled_tf: Option<&rb_titlefmt::TitleFormat>,
    playlist: &PlaylistWorkspace,
    catalog: &LibraryCatalog,
    playback: &PlaybackController,
    ui: &egui::Ui,
    item_spacing: f32,
    header_font: egui::FontId,
    body_font: egui::FontId,
    mono_small_font: egui::FontId,
) -> f32 {
    const CELL_H_PAD: f32 = 14.0;
    let range = playlist_col_range(col_nr);

    let mut max_w = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(col.title.clone(), header_font.clone(), Color32::WHITE)
            .size()
            .x
    }) + CELL_H_PAD;
    if playlist.sort_col.is_some_and(|(c, _)| c == col_nr) {
        max_w += 11.0 + item_spacing;
    }

    if col_nr == 0 {
        let mut buf = String::with_capacity(16);
        let mut best_text = String::new();
        let mut best_weight = 0_usize;
        let mut playing_text: Option<String> = None;

        for (row_idx, &tid) in playlist.visible_track_ids.iter().enumerate() {
            let is_playing = playback.playing_track_id == Some(tid);
            let txt = format_col0_into(playback, row_idx, tid, is_playing, &mut buf);
            if is_playing {
                playing_text = Some(txt.to_string());
            } else {
                let w = approx_text_weight(txt);
                if w >= best_weight {
                    best_weight = w;
                    best_text.clear();
                    best_text.push_str(txt);
                }
            }
        }
        ui.fonts_mut(|fonts| {
            if !best_text.is_empty() {
                let tw = fonts
                    .layout_no_wrap(best_text, mono_small_font.clone(), Color32::WHITE)
                    .size()
                    .x;
                max_w = max_w.max(tw + CELL_H_PAD);
            }
            if let Some(pt) = playing_text {
                let mut pw = 11.0 + CELL_H_PAD;
                if !pt.is_empty() {
                    pw += item_spacing
                        + fonts
                            .layout_no_wrap(pt, mono_small_font, Color32::WHITE)
                            .size()
                            .x;
                }
                max_w = max_w.max(pw);
            }
        });
        return range.clamp(max_w.ceil());
    }

    if col.pattern.trim().eq_ignore_ascii_case("%rating_stars%") {
        return range.clamp(max_w.max(82.0).ceil());
    }

    if let Some(tf) = compiled_tf {
        let mut eval_buf = String::with_capacity(128);
        let mut candidates: Vec<(usize, String)> = Vec::new();
        let mut min_cand_weight = 0_usize;

        for &tid in &playlist.visible_track_ids {
            let Some(track) = catalog.get(tid) else {
                continue;
            };
            tf.evaluate_into(track, &mut eval_buf);
            if eval_buf.is_empty() {
                continue;
            }
            let w = approx_text_weight(&eval_buf);
            if (candidates.len() < 64 || w >= min_cand_weight)
                && !candidates.iter().any(|(_, s)| s == &eval_buf)
            {
                candidates.push((w, eval_buf.clone()));
                if candidates.len() > 96 {
                    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));
                    candidates.truncate(64);
                    min_cand_weight = candidates.last().map(|x| x.0).unwrap_or(0);
                }
            }
        }

        ui.fonts_mut(|fonts| {
            for (_, text) in candidates {
                let tw = fonts
                    .layout_no_wrap(text, body_font.clone(), Color32::WHITE)
                    .size()
                    .x;
                max_w = max_w.max(tw + CELL_H_PAD);
            }
            if col_nr == 1 && playlist.group_by_album {
                for row in &playlist.display_rows {
                    if let PlaylistDisplayRow::GroupHeader {
                        artist,
                        album,
                        date,
                        codec,
                        track_rows,
                        total_ms,
                        ..
                    } = row
                    {
                        let title_line = if date.is_empty() {
                            format!("{artist} - {album}")
                        } else {
                            format!("{artist} - {album} [{date}]")
                        };
                        let title_w = fonts
                            .layout_no_wrap(title_line, body_font.clone(), Color32::WHITE)
                            .size()
                            .x
                            + 16.0
                            + item_spacing
                            + CELL_H_PAD;
                        let count_s = track_rows.len().to_string();
                        let dur_s = format_duration_ms(*total_ms);
                        let sub_line = crate::i18n::tf(
                            "playlist.group_summary",
                            &[("count", &count_s), ("duration", &dur_s), ("codec", codec)],
                        );
                        let sub_w = fonts
                            .layout_no_wrap(sub_line, header_font.clone(), Color32::WHITE)
                            .size()
                            .x
                            + CELL_H_PAD;
                        max_w = max_w.max(title_w).max(sub_w);
                    }
                }
            }
        });
    }

    range.clamp(max_w.ceil())
}

/// Writes `columns` widths directly into `egui_table::TableState` with `needs_refit = false`
/// so adding/reordering/resetting columns preserves their configured widths instead of triggering
/// an `auto_size` pass.
pub(crate) fn sync_playlist_table_state(
    ctx: &egui::Context,
    table_id: egui::Id,
    columns: &[crate::ColumnSpec],
) {
    let mut state = TableState::default();
    for (idx, col) in columns.iter().enumerate() {
        let range = playlist_col_range(idx);
        state.columns.insert(
            playlist_col_id(idx),
            egui_table::ColumnState {
                width: range.clamp(col.width),
                needs_refit: false,
            },
        );
    }
    state.store(ctx, table_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, Playlist, PlaylistId, ReplayGainInfo, TagMap, Track, TrackId};
    use std::path::PathBuf;

    fn make_track(id: i64, title: &str) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("TITLE", title.to_string());
        Track {
            id: TrackId(id),
            path: PathBuf::from(format!("/music/{id}.flac")),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 100,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties::default(),
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn sync_playlist_table_state_preserves_widths_without_refit() {
        let ctx = egui::Context::default();
        let table_id = egui::Id::unique("test_playlist_table");
        let cols = ColumnSpec::defaults();

        sync_playlist_table_state(&ctx, table_id, &cols);
        let loaded = TableState::load(&ctx, table_id).expect("TableState should be stored");
        assert_eq!(loaded.columns.len(), cols.len());
        for (idx, col) in cols.iter().enumerate() {
            let cs = loaded
                .columns
                .get(&playlist_col_id(idx))
                .expect("column state missing");
            assert!((cs.width - col.width).abs() < 0.01);
            assert!(!cs.needs_refit);
        }
    }

    #[test]
    fn auto_fit_column_width_fits_longest_track_value_and_clamps() {
        let t_short = make_track(1, "Hi");
        let t_long = make_track(
            2,
            "An Exceptionally Long Track Title For Auto Fit Width Measurement",
        );
        let catalog = LibraryCatalog::new(vec![t_short, t_long], vec![PathBuf::from("/music")]);
        let mut pl_ws = PlaylistWorkspace::new(
            vec![Playlist {
                id: PlaylistId(1),
                name: "Main".into(),
                tracks: vec![TrackId(1), TrackId(2)],
                active_index: None,
                auto_query: None,
            }],
            false,
            Default::default(),
        );
        pl_ws.visible_track_ids = vec![TrackId(1), TrackId(2)];
        let playback = PlaybackController::new(
            rb_core::ReplayGainMode::Off,
            0.0,
            false,
            rb_core::PlaybackOrder::Default,
            1.0,
            false,
            false,
            true,
        );

        let col_title = ColumnSpec {
            title: "Title".into(),
            pattern: "%title%".into(),
            width: 80.0,
        };
        let col_rating = ColumnSpec {
            title: "Rating".into(),
            pattern: "%rating_stars%".into(),
            width: 50.0,
        };
        let tf_title = rb_titlefmt::TitleFormat::compile(&col_title.pattern).unwrap();

        let ctx = egui::Context::default();
        let mut measured_long = 0.0_f32;
        let mut measured_short = 0.0_f32;
        let mut measured_rating = 0.0_f32;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let item_spacing = ui.spacing().item_spacing.x;
            let header_font = egui::TextStyle::Small.resolve(ui.style());
            let body_font = egui::FontSelection::Default.resolve(ui.style());
            let mono_small_font =
                egui::FontId::new(header_font.size, egui::FontFamily::Monospace);

            measured_long = measure_auto_fit_column_width(
                1,
                &col_title,
                Some(&tf_title),
                &pl_ws,
                &catalog,
                &playback,
                ui,
                item_spacing,
                header_font.clone(),
                body_font.clone(),
                mono_small_font.clone(),
            );
            measured_rating = measure_auto_fit_column_width(
                2,
                &col_rating,
                None,
                &pl_ws,
                &catalog,
                &playback,
                ui,
                item_spacing,
                header_font.clone(),
                body_font.clone(),
                mono_small_font.clone(),
            );

            pl_ws.visible_track_ids = vec![TrackId(1)];
            measured_short = measure_auto_fit_column_width(
                1,
                &col_title,
                Some(&tf_title),
                &pl_ws,
                &catalog,
                &playback,
                ui,
                item_spacing,
                header_font,
                body_font,
                mono_small_font,
            );
        });
        out.textures_delta.clear();

        assert!(measured_long > measured_short + 150.0);
        assert!(measured_short >= playlist_col_range(1).min);
        assert!(measured_rating >= 82.0);
    }

    #[test]
    fn column_presets_include_path_and_toggle_cleanly() {
        let mut cols = ColumnSpec::defaults();
        let path_preset = ColumnSpec::PRESETS
            .iter()
            .find(|&&(t, _, _)| t == "Path")
            .expect("Path preset present");
        assert_eq!(path_preset.1, "%path%");
        assert!(!cols.iter().any(|c| c.matches_preset(path_preset.0, path_preset.1)));

        ColumnSpec::toggle_preset(&mut cols, path_preset.0, path_preset.1, path_preset.2);
        assert!(cols.iter().any(|c| c.matches_preset(path_preset.0, path_preset.1)));

        ColumnSpec::toggle_preset(&mut cols, path_preset.0, path_preset.1, path_preset.2);
        assert!(!cols.iter().any(|c| c.matches_preset(path_preset.0, path_preset.1)));
    }
}

