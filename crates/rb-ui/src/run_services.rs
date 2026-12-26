use rb_core::Track;
use rb_titlefmt::{TitleFormat, strip_style_sentinels};
use serde::{Deserialize, Serialize};
use std::process::Command;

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

/// Launches external OS commands for the selected tracks according to `entry`.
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

#[cfg(test)]
mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};
    use std::path::PathBuf;

    #[test]
    fn expands_quoted_command_tokens_without_splitting_spaced_paths() {
        let mut tags = TagMap::new();
        tags.set_single("TRACKNUMBER", "01");
        tags.set_single("ARTIST", "Artist Name");
        tags.set_single("ALBUM ARTIST", "Artist Name");
        tags.set_single("ALBUM", "Midnight Album");
        tags.set_single("TITLE", "Song Title");
        let track = Track {
            id: TrackId(1),
            path: PathBuf::from("E:/My Music/01 - Song Title.flac"),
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
        };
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

