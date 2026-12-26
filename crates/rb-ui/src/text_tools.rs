use rb_core::Track;
use rb_titlefmt::{TitleFormat, strip_style_sentinels};
use serde::{Deserialize, Serialize};
use std::process::Command;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunServiceEntry {
    pub name: String,
    pub command: String,
    pub per_track: bool,
}

pub fn default_run_services() -> Vec<RunServiceEntry> {
    #[cfg(target_os = "windows")]
    let reveal_cmd = r#"explorer.exe /select,"%path%""#;
    #[cfg(target_os = "macos")]
    let reveal_cmd = r#"open -R "%path%""#;
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let reveal_cmd = r#"xdg-open "%directoryname%""#;

    vec![RunServiceEntry {
        name: "Open Containing Folder".into(),
        command: reveal_cmd.into(),
        per_track: false,
    }]
}

/// Splits a shell-style command line into tokens, expanding any Titleformat expressions per token.
pub fn split_and_expand_command(template: &str, track: &Track) -> Result<Vec<String>, String> {
    let mut raw_tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in template.trim().chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    raw_tokens.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if in_quotes {
        return Err("Unterminated quote in command template".into());
    }
    if !cur.is_empty() {
        raw_tokens.push(cur);
    }
    if raw_tokens.is_empty() {
        return Err("Command template is empty".into());
    }

    let mut expanded = Vec::with_capacity(raw_tokens.len());
    for tok in raw_tokens {
        let tf = TitleFormat::compile(&tok)
            .map_err(|e| format!("Invalid command titleformat '{tok}': {e}"))?;
        let val = strip_style_sentinels(&tf.evaluate(track));
        expanded.push(val);
    }
    Ok(expanded)
}

pub fn execute_run_service(entry: &RunServiceEntry, tracks: &[Track]) -> Result<usize, String> {
    if tracks.is_empty() {
        return Ok(0);
    }
    let targets = if entry.per_track {
        tracks
    } else {
        &tracks[..1]
    };
    let mut launched = 0_usize;
    for t in targets {
        let args = split_and_expand_command(&entry.command, t)?;
        let prog = &args[0];
        if prog.trim().is_empty() {
            return Err("Empty executable in command".into());
        }
        Command::new(prog)
            .args(&args[1..])
            .spawn()
            .map_err(|e| format!("Failed launching '{prog}': {e}"))?;
        launched += 1;
    }
    Ok(launched)
}

pub(crate) fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub(crate) fn format_utc_datetime(unix_secs: i64) -> String {
    let secs = unix_secs.max(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    // Howard Hinnant civil-from-days algorithm in UTC.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02} UTC")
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

    #[test]
    fn expands_quoted_command_tokens_without_splitting_spaced_paths() {
        let track = sample_track(
            1,
            "01",
            "Artist Name",
            "Song Title",
            "E:/My Music/01 - Song Title.flac",
        );
        let args = split_and_expand_command(
            r#""C:/Program Files/Audacity/audacity.exe" "%path%" "%artist%""#,
            &track,
        )
        .unwrap();
        assert_eq!(
            args,
            vec![
                "C:/Program Files/Audacity/audacity.exe",
                "E:/My Music/01 - Song Title.flac",
                "Artist Name",
            ]
        );
    }
}

