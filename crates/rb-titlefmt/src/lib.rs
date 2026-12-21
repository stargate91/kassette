mod query;

pub use query::QueryExpr;

use rb_core::{Track, format_duration_ms_into};
use std::fmt::Write;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TitleFmtError {
    #[error("unterminated conditional '[' at byte {0}")]
    UnterminatedConditional(usize),
    #[error("unexpected ']' at byte {0}")]
    UnexpectedClosingBracket(usize),
    #[error("unterminated field '%' at byte {0}")]
    UnterminatedField(usize),
    #[error("unterminated function call '${0}' at byte {1}")]
    UnterminatedFunction(String, usize),
    #[error("invalid query syntax: {0}")]
    InvalidQuery(String),
}

/// A styled text segment produced by `$rgb(r,g,b)` markers in a Title Formatting pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledSpan {
    pub text: String,
    pub color: Option<[u8; 3]>,
}

const RGB_SENTINEL_START: &str = "\x1b[RGB:";
const RGB_SENTINEL_RESET: &str = "\x1b[RGB:RESET]";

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Literal(String),
    Field(String),
    Conditional(Vec<Node>),
    Func { name: String, args: Vec<Vec<Node>> },
}

/// Evaluation result with foobar2000-style truthiness (`present`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalValue {
    pub text: String,
    pub present: bool,
}

impl EvalValue {
    fn empty() -> Self {
        Self {
            text: String::new(),
            present: false,
        }
    }

    fn present(s: impl Into<String>) -> Self {
        Self {
            text: s.into(),
            present: true,
        }
    }
}

impl TitleFormat {
    /// Compiles a foobar2000 title formatting pattern into an AST.
    pub fn compile(input: &str) -> Result<Self, TitleFmtError> {
        let mut p = Parser {
            bytes: input.as_bytes(),
            pos: 0,
        };
        let nodes = p.parse_sequence(StopAt::Eof)?;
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopAt {
    Eof,
    Bracket,
    FuncArg,
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_sequence(&mut self, stop: StopAt) -> Result<Vec<Node>, TitleFmtError> {
        let mut nodes = Vec::new();
        let mut lit = String::new();

        while let Some(b) = self.peek() {
            match b {
                b']' if stop == StopAt::Bracket => {
                    self.pos += 1;
                    flush_lit(&mut lit, &mut nodes);
                    return Ok(nodes);
                }
                b']' if stop == StopAt::Eof => {
                    return Err(TitleFmtError::UnexpectedClosingBracket(self.pos));
                }
                b',' | b')' if stop == StopAt::FuncArg => {
                    flush_lit(&mut lit, &mut nodes);
                    return Ok(nodes);
                }
                b'\'' => {
                    self.pos += 1;
                    if self.peek() == Some(b'\'') {
                        // '' escapes a literal single quote
                        self.pos += 1;
                        lit.push('\'');
                    } else {
                        while let Some(c) = self.peek_char() {
                            if c == '\'' {
                                self.pos += 1;
                                break;
                            }
                            lit.push(c);
                            self.pos += c.len_utf8();
                        }
                    }
                }
                b'[' => {
                    let start = self.pos;
                    self.pos += 1;
                    flush_lit(&mut lit, &mut nodes);
                    let inner = self.parse_sequence(StopAt::Bracket).map_err(|e| match e {
                        TitleFmtError::UnterminatedConditional(_) => TitleFmtError::UnterminatedConditional(start),
                        other => other,
                    })?;
                    nodes.push(Node::Conditional(inner));
                }
                b'%' => {
                    let start = self.pos;
                    self.pos += 1;
                    if self.peek() == Some(b'%') {
                        self.pos += 1;
                        lit.push('%');
                        continue;
                    }
                    flush_lit(&mut lit, &mut nodes);
                    let mut name = String::new();
                    let mut closed = false;
                    while let Some(c) = self.peek_char() {
                        self.pos += c.len_utf8();
                        if c == '%' {
                            closed = true;
                            break;
                        }
                        name.push(c);
                    }
                    if !closed {
                        return Err(TitleFmtError::UnterminatedField(start));
                    }
                    nodes.push(Node::Field(name));
                }
                b'$' => {
                    let start = self.pos;
                    self.pos += 1;
                    if self.peek() == Some(b'$') {
                        self.pos += 1;
                        lit.push('$');
                        continue;
                    }
                    let mut name = String::new();
                    while let Some(c) = self.peek_char() {
                        if c == '(' || !is_ident_char(c) {
                            break;
                        }
                        name.push(c);
                        self.pos += c.len_utf8();
                    }
                    if name.is_empty() || self.peek() != Some(b'(') {
                        lit.push('$');
                        lit.push_str(&name);
                        continue;
                    }
                    flush_lit(&mut lit, &mut nodes);
                    self.pos += 1; // consume '('
                    let mut args = Vec::new();
                    if self.peek() == Some(b')') {
                        self.pos += 1;
                    } else {
                        loop {
                            let arg = self.parse_sequence(StopAt::FuncArg)?;
                            args.push(arg);
                            match self.peek() {
                                Some(b',') => {
                                    self.pos += 1;
                                }
                                Some(b')') => {
                                    self.pos += 1;
                                    break;
                                }
                                _ => {
                                    return Err(TitleFmtError::UnterminatedFunction(name, start));
                                }
                            }
                        }
                    }
                    nodes.push(Node::Func {
                        name: name.to_ascii_lowercase(),
                        args,
                    });
                }
                _ => {
                    let c = self.peek_char().expect("valid utf8");
                    lit.push(c);
                    self.pos += c.len_utf8();
                }
            }
        }

        match stop {
            StopAt::Bracket => Err(TitleFmtError::UnterminatedConditional(self.pos)),
            StopAt::FuncArg => Err(TitleFmtError::UnterminatedFunction(String::new(), self.pos)),
            StopAt::Eof => {
                flush_lit(&mut lit, &mut nodes);
                Ok(nodes)
            }
        }
    }

    fn peek_char(&self) -> Option<char> {
        let rest = std::str::from_utf8(&self.bytes[self.pos..]).ok()?;
        rest.chars().next()
    }
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn flush_lit(lit: &mut String, nodes: &mut Vec<Node>) {
    if !lit.is_empty() {
        nodes.push(Node::Literal(std::mem::take(lit)));
    }
}

fn eval_nodes(nodes: &[Node], track: &Track) -> EvalValue {
    let mut out = String::new();
    let present = eval_nodes_into(nodes, track, &mut out);
    EvalValue { text: out, present }
}

fn eval_nodes_into(nodes: &[Node], track: &Track, out: &mut String) -> bool {
    let mut any_present = false;

    for node in nodes {
        match node {
            Node::Literal(s) => out.push_str(s),
            Node::Field(name) => {
                any_present |= resolve_field_into(name, track, out);
            }
            Node::Conditional(inner) => {
                let start_len = out.len();
                if eval_nodes_into(inner, track, out) {
                    any_present = true;
                } else {
                    out.truncate(start_len);
                }
            }
            Node::Func { name, args } => {
                any_present |= eval_func_into(name, args, track, out);
            }
        }
    }

    any_present
}

fn push_joined(vals: &[String], sep: &str, out: &mut String) {
    for (i, v) in vals.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        out.push_str(v);
    }
}

/// Resolves a foobar2000 `%field%` reference into `out` and returns its truthiness.
pub fn resolve_field_into(name: &str, track: &Track, out: &mut String) -> bool {
    let trimmed = name.trim();
    let mut stack_buf = [0_u8; 64];
    if trimmed.is_ascii() && trimmed.len() <= stack_buf.len() {
        for (dst, &b) in stack_buf.iter_mut().zip(trimmed.as_bytes()) {
            *dst = b.to_ascii_lowercase();
        }
        let key = std::str::from_utf8(&stack_buf[..trimmed.len()]).expect("ascii");
        resolve_field_normalized_into(key, track, out)
    } else {
        let owned = trimmed.to_ascii_lowercase();
        resolve_field_normalized_into(&owned, track, out)
    }
}

/// Resolves a foobar2000 `%field%` reference against `Track`.
pub fn resolve_field(name: &str, track: &Track) -> EvalValue {
    let mut text = String::new();
    let present = resolve_field_into(name, track, &mut text);
    EvalValue { text, present }
}

fn resolve_field_normalized_into(key: &str, track: &Track, out: &mut String) -> bool {
    match key {
        "title" => {
            if let Some(v) = track.tags.get_first("TITLE") {
                out.push_str(v);
                true
            } else {
                let fname = track
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Unknown");
                out.push_str(fname);
                false
            }
        }
        "artist" => {
            for tag_key in ["ARTIST", "ALBUM ARTIST", "ALBUMARTIST", "COMPOSER", "PERFORMER"] {
                let vals = track.tags.get_all(tag_key);
                if !vals.is_empty() {
                    push_joined(vals, ", ", out);
                    return true;
                }
            }
            out.push('?');
            false
        }
        "album artist" | "albumartist" => {
            for tag_key in ["ALBUM ARTIST", "ALBUMARTIST", "ARTIST"] {
                let vals = track.tags.get_all(tag_key);
                if !vals.is_empty() {
                    push_joined(vals, ", ", out);
                    return true;
                }
            }
            out.push('?');
            false
        }
        "track artist" => {
            let album_artist = track
                .tags
                .joined_cow("ALBUM ARTIST", ", ")
                .or_else(|| track.tags.joined_cow("ALBUMARTIST", ", "));
            let artist = track.tags.joined_cow("ARTIST", ", ");
            match (album_artist, artist) {
                (Some(aa), Some(a)) if !aa.eq_ignore_ascii_case(&a) => {
                    out.push_str(&a);
                    true
                }
                _ => false,
            }
        }
        "album" => match track.tags.get_first("ALBUM") {
            Some(v) => {
                out.push_str(v);
                true
            }
            None => false,
        },
        "date" | "year" => match track.tags.get_first("DATE").or_else(|| track.tags.get_first("YEAR")) {
            Some(v) => {
                out.push_str(v);
                true
            }
            None => false,
        },
        "tracknumber" | "track" => match track.tags.get_first("TRACKNUMBER") {
            Some(v) => {
                let base = v.split('/').next().unwrap_or(v).trim();
                if let Ok(n) = base.parse::<u32>() {
                    let _ = write!(out, "{n:02}");
                } else {
                    out.push_str(base);
                }
                true
            }
            None => false,
        },
        "discnumber" | "disc" => match track.tags.get_first("DISCNUMBER") {
            Some(v) => {
                out.push_str(v.split('/').next().unwrap_or(v).trim());
                true
            }
            None => false,
        },
        "length" => {
            format_duration_ms_into(track.effective_duration_ms(), out);
            true
        }
        "length_seconds" => {
            let _ = write!(out, "{}", track.effective_duration_ms() / 1000);
            true
        }
        "codec" => {
            if track.audio.codec.is_empty() {
                false
            } else {
                out.push_str(&track.audio.codec);
                true
            }
        }
        "bitrate" => match track.audio.bitrate_kbps {
            Some(b) => {
                let _ = write!(out, "{b}");
                true
            }
            None => false,
        },
        "samplerate" => {
            if track.audio.sample_rate > 0 {
                let _ = write!(out, "{}", track.audio.sample_rate);
                true
            } else {
                false
            }
        }
        "channels" => match track.audio.channels {
            1 => {
                out.push_str("mono");
                true
            }
            2 => {
                out.push_str("stereo");
                true
            }
            n if n > 0 => {
                let _ = write!(out, "{n}ch");
                true
            }
            _ => false,
        },
        "filename" => {
            out.push_str(
                track
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(""),
            );
            true
        }
        "filename_ext" => {
            out.push_str(
                track
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(""),
            );
            true
        }
        "directoryname" => {
            out.push_str(
                track
                    .path
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|s| s.to_str())
                    .unwrap_or(""),
            );
            true
        }
        "path" => {
            out.push_str(&track.path.to_string_lossy());
            true
        }
        "filesize" => {
            let _ = write!(out, "{}", track.file_size);
            true
        }
        "rating" => match track.rating {
            Some(r) => {
                let _ = write!(out, "{r}");
                true
            }
            None => false,
        },
        "play_count" => {
            let _ = write!(out, "{}", track.play_count);
            true
        }
        "added" => {
            if track.added_unix_secs > 0 {
                let _ = write!(out, "{}", track.added_unix_secs);
                true
            } else {
                false
            }
        }
        "last_played" => match track.last_played_unix_secs {
            Some(ts) if ts > 0 => {
                let _ = write!(out, "{ts}");
                true
            }
            _ => false,
        },
        "replaygain_track_gain" => match track.replay_gain.track_gain_db {
            Some(g) => {
                let _ = write!(out, "{g:+.2} dB");
                true
            }
            None => false,
        },
        "replaygain_album_gain" => match track.replay_gain.album_gain_db {
            Some(g) => {
                let _ = write!(out, "{g:+.2} dB");
                true
            }
            None => false,
        },
        _ => {
            let vals = track.tags.get_all(key);
            if vals.is_empty() {
                false
            } else {
                push_joined(vals, ", ", out);
                true
            }
        }
    }
}

fn eval_func_into(name: &str, args: &[Vec<Node>], track: &Track, out: &mut String) -> bool {
    match name {
        "if" => {
            let mut cond_buf = String::new();
            let cond = args
                .first()
                .is_some_and(|n| eval_nodes_into(n, track, &mut cond_buf));
            let branch = if cond { args.get(1) } else { args.get(2) };
            branch.is_some_and(|n| eval_nodes_into(n, track, out))
        }
        "if2" => {
            let start = out.len();
            if args.first().is_some_and(|n| eval_nodes_into(n, track, out)) {
                return true;
            }
            out.truncate(start);
            args.get(1).is_some_and(|n| eval_nodes_into(n, track, out))
        }
        "if3" => {
            for arg_nodes in args {
                let start = out.len();
                if eval_nodes_into(arg_nodes, track, out) {
                    return true;
                }
                out.truncate(start);
            }
            false
        }
        "and" => {
            if args.is_empty() {
                return false;
            }
            let mut tmp = String::new();
            for arg_nodes in args {
                tmp.clear();
                if !eval_nodes_into(arg_nodes, track, &mut tmp) {
                    return false;
                }
            }
            true
        }
        "or" => {
            let mut tmp = String::new();
            for arg_nodes in args {
                tmp.clear();
                if eval_nodes_into(arg_nodes, track, &mut tmp) {
                    return true;
                }
            }
            false
        }
        "not" => {
            let mut tmp = String::new();
            !args
                .first()
                .is_some_and(|n| eval_nodes_into(n, track, &mut tmp))
        }
        _ => {
            let v = eval_func(name, args, track);
            out.push_str(&v.text);
            v.present
        }
    }
}

fn eval_func(name: &str, args: &[Vec<Node>], track: &Track) -> EvalValue {
    let arg = |i: usize| -> EvalValue {
        args.get(i)
            .map(|n| eval_nodes(n, track))
            .unwrap_or_else(EvalValue::empty)
    };

    match name {
        "if" => {
            let cond = arg(0);
            if cond.present { arg(1) } else { arg(2) }
        }
        "if2" => {
            let first = arg(0);
            if first.present { first } else { arg(1) }
        }
        "if3" => {
            for i in 0..args.len() {
                let v = arg(i);
                if v.present {
                    return v;
                }
            }
            EvalValue::empty()
        }
        "ifequal" => {
            let a = arg(0).text.trim().parse::<i64>().ok();
            let b = arg(1).text.trim().parse::<i64>().ok();
            if a.is_some() && a == b { arg(2) } else { arg(3) }
        }
        "ifgreater" => {
            let a = arg(0).text.trim().parse::<i64>().unwrap_or(0);
            let b = arg(1).text.trim().parse::<i64>().unwrap_or(0);
            if a > b { arg(2) } else { arg(3) }
        }
        "iflonger" => {
            let s = arg(0).text;
            let len = arg(1).text.trim().parse::<usize>().unwrap_or(0);
            if s.chars().count() > len { arg(2) } else { arg(3) }
        }
        "and" => {
            let all = !args.is_empty() && (0..args.len()).all(|i| arg(i).present);
            EvalValue {
                text: String::new(),
                present: all,
            }
        }
        "or" => {
            let any = (0..args.len()).any(|i| arg(i).present);
            EvalValue {
                text: String::new(),
                present: any,
            }
        }
        "not" => EvalValue {
            text: String::new(),
            present: !arg(0).present,
        },
        "num" => {
            let n = arg(0).text.trim().parse::<i64>().unwrap_or(0);
            let width = arg(1).text.trim().parse::<usize>().unwrap_or(1);
            EvalValue::present(format!("{n:0width$}"))
        }
        "pad" | "pad_right" => {
            let s = arg(0).text;
            let width = arg(1).text.trim().parse::<usize>().unwrap_or(0);
            let pad_ch = arg(2).text.chars().next().unwrap_or(' ');
            let count = s.chars().count();
            if count >= width {
                EvalValue::present(s)
            } else {
                let padding: String = std::iter::repeat_n(pad_ch, width - count).collect();
                if name == "pad" {
                    EvalValue::present(format!("{padding}{s}"))
                } else {
                    EvalValue::present(format!("{s}{padding}"))
                }
            }
        }
        "left" => {
            let s = arg(0).text;
            let n = arg(1).text.trim().parse::<usize>().unwrap_or(0);
            EvalValue::present(s.chars().take(n).collect::<String>())
        }
        "right" => {
            let s = arg(0).text;
            let n = arg(1).text.trim().parse::<usize>().unwrap_or(0);
            let chars: Vec<char> = s.chars().collect();
            let start = chars.len().saturating_sub(n);
            EvalValue::present(chars[start..].iter().collect::<String>())
        }
        "len" => EvalValue::present(arg(0).text.chars().count().to_string()),
        "lower" => EvalValue::present(arg(0).text.to_lowercase()),
        "upper" => EvalValue::present(arg(0).text.to_uppercase()),
        "trim" => EvalValue::present(arg(0).text.trim().to_string()),
        "replace" => {
            let s = arg(0).text;
            let from = arg(1).text;
            let to = arg(2).text;
            if from.is_empty() {
                EvalValue::present(s)
            } else {
                EvalValue::present(s.replace(&from, &to))
            }
        }
        "strcmp" => {
            let eq = arg(0).text == arg(1).text;
            EvalValue {
                text: if eq { "1".into() } else { String::new() },
                present: eq,
            }
        }
        "stricmp" => {
            let eq = arg(0).text.eq_ignore_ascii_case(&arg(1).text);
            EvalValue {
                text: if eq { "1".into() } else { String::new() },
                present: eq,
            }
        }
        "strstr" => {
            let hay = arg(0).text;
            let needle = arg(1).text;
            match hay.find(&needle) {
                Some(idx) => EvalValue::present((idx + 1).to_string()),
                None => EvalValue::empty(),
            }
        }
        "add" => {
            let sum: i64 = (0..args.len())
                .filter_map(|i| arg(i).text.trim().parse::<i64>().ok())
                .sum();
            EvalValue::present(sum.to_string())
        }
        "sub" => {
            let a = arg(0).text.trim().parse::<i64>().unwrap_or(0);
            let b = arg(1).text.trim().parse::<i64>().unwrap_or(0);
            EvalValue::present((a - b).to_string())
        }
        "mul" => {
            let prod: i64 = (0..args.len())
                .filter_map(|i| arg(i).text.trim().parse::<i64>().ok())
                .product();
            EvalValue::present(prod.to_string())
        }
        "div" => {
            let a = arg(0).text.trim().parse::<i64>().unwrap_or(0);
            let b = arg(1).text.trim().parse::<i64>().unwrap_or(1);
            if b == 0 {
                EvalValue::empty()
            } else {
                EvalValue::present((a / b).to_string())
            }
        }
        "meta" => {
            let field = arg(0).text;
            let vals = track.tags.get_all(&field);
            if let Some(idx_str) = args.get(1).map(|n| eval_nodes(n, track).text) {
                let idx = idx_str.trim().parse::<usize>().unwrap_or(0);
                match vals.get(idx) {
                    Some(v) => EvalValue::present(v),
                    None => EvalValue::empty(),
                }
            } else if vals.is_empty() {
                EvalValue::empty()
            } else {
                EvalValue::present(vals.join(", "))
            }
        }
        "meta_sep" => {
            let field = arg(0).text;
            let sep = if args.len() > 1 { arg(1).text } else { ", ".into() };
            let vals = track.tags.get_all(&field);
            if vals.is_empty() {
                EvalValue::empty()
            } else {
                EvalValue::present(vals.join(&sep))
            }
        }
        "swapprefix" => {
            let s = arg(0).text;
            let prefixes: Vec<String> = if args.len() > 1 {
                (1..args.len()).map(|i| arg(i).text).collect()
            } else {
                vec!["A".into(), "The".into()]
            };
            for pref in prefixes {
                let needle = format!("{pref} ");
                if s.len() > needle.len() && s[..needle.len()].eq_ignore_ascii_case(&needle) {
                    let rest = &s[needle.len()..];
                    let orig_pref = &s[..pref.len()];
                    return EvalValue::present(format!("{rest}, {orig_pref}"));
                }
            }
            EvalValue::present(s)
        }
        "rgb" => {
            if args.len() >= 3 {
                let r = arg(0).text.trim().parse::<u8>().unwrap_or(255);
                let g = arg(1).text.trim().parse::<u8>().unwrap_or(255);
                let b = arg(2).text.trim().parse::<u8>().unwrap_or(255);
                EvalValue {
                    text: format!("{RGB_SENTINEL_START}{r},{g},{b}]"),
                    present: false,
                }
            } else {
                EvalValue {
                    text: RGB_SENTINEL_RESET.to_string(),
                    present: false,
                }
            }
        }
        _ => EvalValue::empty(),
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
