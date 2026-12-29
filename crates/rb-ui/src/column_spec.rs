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
        ("YouTube URL", "%youtube_url%", 260.0),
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

#[cfg(test)]
mod tests {
    use super::*;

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

