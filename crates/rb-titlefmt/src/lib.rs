mod eval;
mod fields;
mod parser;
mod query;

pub use fields::{resolve_field, resolve_field_into};
pub use query::QueryExpr;

use eval::{eval_nodes, eval_nodes_into};
use parser::{Node, parse_pattern};
use rb_core::Track;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TitleFmtError {
    #[error("unterminated conditional '[' at byte {0}")]
    UnterminatedConditional(usize),
    #[error("unexpected ']' at byte {0}")]
    UnexpectedClosingBracket(usize),
    #[error("unterminated field '%' at byte {0}")]
    UnterminatedField(usize),
    #[error("unterminated quote '\'' at byte {0}")]
    UnterminatedQuote(usize),
    #[error("unterminated function call '${0}' at byte {1}")]
    UnterminatedFunction(String, usize),
    #[error("unknown titlefmt function '${0}'")]
    UnknownFunction(String),
    #[error("invalid arguments for '${name}': {reason}")]
    InvalidFunctionArgs { name: String, reason: String },
    #[error("invalid query syntax: {0}")]
    InvalidQuery(String),
}

/// A styled text segment produced by `$rgb(r,g,b)` markers in a Title Formatting pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledSpan {
    pub text: String,
    pub color: Option<[u8; 3]>,
}

pub(crate) const RGB_SENTINEL_START: &str = "\x1b[RGB:";
pub(crate) const RGB_SENTINEL_RESET: &str = "\x1b[RGB:RESET]";

/// Splits a formatted string containing internal `$rgb(...)` sentinels into `StyledSpan`s.
pub fn parse_styled_spans(raw: &str) -> Vec<StyledSpan> {
    let mut spans = Vec::new();
    let mut cur_color: Option<[u8; 3]> = None;
    let mut rest = raw;

    while !rest.is_empty() {
        if let Some(pos) = rest.find(RGB_SENTINEL_START) {
            if pos > 0 {
                spans.push(StyledSpan {
                    text: rest[..pos].to_string(),
                    color: cur_color,
                });
            }
            let after = &rest[pos..];
            if let Some(stripped) = after.strip_prefix(RGB_SENTINEL_RESET) {
                cur_color = None;
                rest = stripped;
            } else if let Some(end_bracket) = after.find(']') {
                let payload = &after[RGB_SENTINEL_START.len()..end_bracket];
                let mut parts = payload.split(',');
                if let (Some(r), Some(g), Some(b)) = (
                    parts.next().and_then(|s| s.parse::<u8>().ok()),
                    parts.next().and_then(|s| s.parse::<u8>().ok()),
                    parts.next().and_then(|s| s.parse::<u8>().ok()),
                ) {
                    cur_color = Some([r, g, b]);
                }
                rest = &after[end_bracket + 1..];
            } else {
                spans.push(StyledSpan {
                    text: after.to_string(),
                    color: cur_color,
                });
                break;
            }
        } else {
            spans.push(StyledSpan {
                text: rest.to_string(),
                color: cur_color,
            });
            break;
        }
    }
    spans
}

pub fn strip_style_sentinels(raw: &str) -> String {
    if !raw.contains(RGB_SENTINEL_START) {
        return raw.to_string();
    }
    parse_styled_spans(raw)
        .into_iter()
        .map(|s| s.text)
        .collect()
}

/// Compiled Title Formatting abstract syntax tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleFormat {
    nodes: Vec<Node>,
}

/// Evaluation result with foobar2000-style truthiness (`present`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalValue {
    pub text: String,
    pub present: bool,
}

impl EvalValue {
    pub(crate) fn empty() -> Self {
        Self {
            text: String::new(),
            present: false,
        }
    }

    pub(crate) fn present(s: impl Into<String>) -> Self {
        Self {
            text: s.into(),
            present: true,
        }
    }
}

impl TitleFormat {
    /// Compiles a foobar2000 title formatting pattern into an AST.
    pub fn compile(input: &str) -> Result<Self, TitleFmtError> {
        let nodes = parse_pattern(input)?;
        eval::validate_nodes(&nodes)?;
        Ok(Self { nodes })
    }

    /// Evaluates the compiled pattern into `out` (stripping any `$rgb(...)` markers), reusing `out`'s allocation.
    pub fn evaluate_into(&self, track: &Track, out: &mut String) {
        out.clear();
        eval_nodes_into(&self.nodes, track, out);
        if out.contains(RGB_SENTINEL_START) {
            let stripped = strip_style_sentinels(out);
            out.clear();
            out.push_str(&stripped);
        }
    }

    /// Evaluates the compiled pattern against a `Track` (stripping any `$rgb(...)` markers).
    pub fn evaluate(&self, track: &Track) -> String {
        let mut out = String::with_capacity(64);
        eval_nodes_into(&self.nodes, track, &mut out);
        if out.contains(RGB_SENTINEL_START) {
            strip_style_sentinels(&out)
        } else {
            out
        }
    }

    /// Evaluates the compiled pattern into styled spans honoring `$rgb(r,g,b)` / `$rgb()`.
    pub fn evaluate_styled(&self, track: &Track) -> Vec<StyledSpan> {
        let mut out = String::with_capacity(64);
        eval_nodes_into(&self.nodes, track, &mut out);
        parse_styled_spans(&out)
    }

    /// Evaluates and returns both text and truthiness.
    pub fn evaluate_with_truth(&self, track: &Track) -> EvalValue {
        eval_nodes(&self.nodes, track)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rb_core::{AudioProperties, ReplayGainInfo, TagMap, TrackId};
    use std::path::PathBuf;

    pub(crate) fn sample_track() -> Track {
        let mut tags = TagMap::new();
        tags.add("ARTIST", "Pink Floyd");
        tags.add("ALBUM", "Wish You Were Here");
        tags.add("DATE", "1975");
        tags.add("TRACKNUMBER", "1");
        tags.add("TITLE", "Shine On You Crazy Diamond");
        tags.add("GENRE", "Progressive Rock");

        Track {
            id: TrackId(1),
            path: PathBuf::from("/music/Pink Floyd/01 - Shine On.flac"),
            subsong_index: None,
            start_ms: None,
            end_ms: None,
            file_size: 42_000_000,
            modified_unix_secs: 0,
            audio: AudioProperties {
                sample_rate: 44100,
                channels: 2,
                bit_depth: Some(16),
                bitrate_kbps: Some(900),
                duration_ms: 811_000,
                codec: "FLAC".into(),
            },
            replay_gain: ReplayGainInfo::default(),
            tags,
            rating: Some(5),
            play_count: 12,
            added_unix_secs: 1700000000,
            last_played_unix_secs: Some(1700001000),
            in_library: true,
        }
    }

    #[test]
    fn rgb_function_produces_styled_spans_and_plain_text() {
        let track = sample_track();
        let tf = TitleFormat::compile("$rgb(120,130,140)%artist%$rgb() - %title%").unwrap();
        assert_eq!(tf.evaluate(&track), "Pink Floyd - Shine On You Crazy Diamond");
        let spans = tf.evaluate_styled(&track);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].text, "Pink Floyd");
        assert_eq!(spans[0].color, Some([120, 130, 140]));
        assert_eq!(spans[1].text, " - Shine On You Crazy Diamond");
        assert_eq!(spans[1].color, None);
    }

    #[test]
    fn evaluates_foobar_pattern_with_conditionals_and_quotes() {
        let track = sample_track();
        let tf = TitleFormat::compile("[%album artist% - ]['['%date%']' ]%album% / %tracknumber%. $if2(%title%,%filename%) '['%length%']'").unwrap();
        assert_eq!(
            tf.evaluate(&track),
            "Pink Floyd - [1975] Wish You Were Here / 01. Shine On You Crazy Diamond [13:31]"
        );
    }

    #[test]
    fn omits_conditional_when_tag_missing() {
        let mut track = sample_track();
        track.tags = TagMap::new();
        track.tags.add("ARTIST", "Boards of Canada");

        let tf = TitleFormat::compile("%artist% - ['['%date%']' ][%album% - ]$if2(%title%,%filename%)").unwrap();
        assert_eq!(
            tf.evaluate(&track),
            "Boards of Canada - 01 - Shine On"
        );
    }

    #[test]
    fn swapprefix_and_functions_work() {
        let mut track = sample_track();
        track.tags.set_single("ARTIST", "The Beatles");
        let tf = TitleFormat::compile("$swapprefix(%artist%) ($upper(%codec%))").unwrap();
        assert_eq!(tf.evaluate(&track), "Beatles, The (FLAC)");
    }

    #[test]
    fn multi_artist_tags_join_and_query_cleanly() {
        let mut track = sample_track();
        track.tags.set_multi("ARTIST", "Artist1; Artist2");
        assert_eq!(resolve_field("artist", &track).text, "Artist1, Artist2");
        assert_eq!(
            TitleFormat::compile("$meta(artist,1) | $meta_sep(artist, / )")
                .unwrap()
                .evaluate(&track),
            "Artist2 | Artist1 / Artist2"
        );
        let q = QueryExpr::parse("%artist% HAS Artist2").unwrap().unwrap();
        assert!(q.matches(&track));
    }
}
