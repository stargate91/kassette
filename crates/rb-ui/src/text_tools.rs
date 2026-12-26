use rb_core::Track;
use rb_titlefmt::{TitleFormat, strip_style_sentinels};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextToolPreset {
    pub name: String,
    pub header: String,
    pub row_pattern: String,
    pub footer: String,
}

pub fn default_text_tool_presets() -> Vec<TextToolPreset> {
    vec![
        TextToolPreset {
            name: "Tracklist (Plain)".into(),
            header: "[%album artist% - %album%[ (%date%)]]\n".into(),
            row_pattern: "[%tracknumber%. ][%artist% - ]%title%[ (%length%)]".into(),
            footer: String::new(),
        },
        TextToolPreset {
            name: "Markdown Table".into(),
            header: "| # | Artist | Title | Length |\n|---|---|---|---|\n".into(),
            row_pattern: "| [%tracknumber%] | [%artist%] | %title% | %length% |".into(),
            footer: String::new(),
        },
        TextToolPreset {
            name: "BBCode Tracklist".into(),
            header: "'[b]'[%album artist% - %album%]'[/b]'\n'[list]'\n".into(),
            row_pattern: "'[*]'[%tracknumber%. ][%artist% - ]%title%[' ['%length%']']".into(),
            footer: "\n'[/list]'".into(),
        },
        TextToolPreset {
            name: "File Paths".into(),
            header: String::new(),
            row_pattern: "%path%".into(),
            footer: String::new(),
        },
    ]
}

/// Evaluates `preset` over `tracks` (`header` on first track, `row_pattern` per track, `footer` on last).
pub fn format_tracks_with_preset(preset: &TextToolPreset, tracks: &[Track]) -> Result<String, String> {
    if tracks.is_empty() {
        return Ok(String::new());
    }
    let row_tf = TitleFormat::compile(&preset.row_pattern)
        .map_err(|e| format!("Invalid row pattern: {e}"))?;
    let header_text = if preset.header.is_empty() {
        String::new()
    } else {
        let tf = TitleFormat::compile(&preset.header)
            .map_err(|e| format!("Invalid header pattern: {e}"))?;
        strip_style_sentinels(&tf.evaluate(&tracks[0]))
    };
    let footer_text = if preset.footer.is_empty() {
        String::new()
    } else {
        let tf = TitleFormat::compile(&preset.footer)
            .map_err(|e| format!("Invalid footer pattern: {e}"))?;
        strip_style_sentinels(&tf.evaluate(&tracks[tracks.len() - 1]))
    };

    let mut out = String::new();
    if !header_text.is_empty() {
        out.push_str(&header_text);
        if !out.ends_with('\n') && !preset.header.ends_with('\n') {
            out.push('\n');
        }
    }
    for (idx, t) in tracks.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&strip_style_sentinels(&row_tf.evaluate(t)));
    }
    if !footer_text.is_empty() {
        if !out.ends_with('\n') && !preset.footer.starts_with('\n') {
            out.push('\n');
        }
        out.push_str(footer_text.trim_start_matches('\n'));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};
    use std::path::PathBuf;

    fn sample_track(id: i64, num: &str, artist: &str, title: &str, path: &str) -> Track {
        let mut tags = TagMap::new();
        tags.set_single("TRACKNUMBER", num);
        tags.set_single("ARTIST", artist);
        tags.set_single("ALBUM ARTIST", artist);
        tags.set_single("ALBUM", "Midnight Album");
        tags.set_single("TITLE", title);
        Track {
            id: TrackId(id),
            path: PathBuf::from(path),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 0,
            modified_unix_secs: 0,
            added_unix_secs: 0,
            last_played_unix_secs: None,
            audio: AudioProperties {
                duration_ms: 185_000,
                ..Default::default()
            },
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: None,
            play_count: 0,
            in_library: true,
        }
    }

    #[test]
    fn formats_multi_track_bbcode_preset_cleanly() {
        let tracks = vec![
            sample_track(1, "01", "Burial", "Archangel", "E:/Music/01.flac"),
            sample_track(2, "02", "Burial", "Near Dark", "E:/Music/02.flac"),
        ];
        let preset = &default_text_tool_presets()[2];
        let out = format_tracks_with_preset(preset, &tracks).unwrap();
        assert!(out.contains("[b]Burial - Midnight Album[/b]"));
        assert!(out.contains("[*]01. Burial - Archangel [3:05]"));
        assert!(out.contains("[*]02. Burial - Near Dark [3:05]"));
        assert!(out.ends_with("[/list]"));
    }
}
