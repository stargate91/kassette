use crate::fields::resolve_field_into;
use crate::parser::Node;
use crate::{EvalValue, RGB_SENTINEL_RESET, RGB_SENTINEL_START, TitleFmtError};
use rb_core::Track;

const KNOWN_FUNCS: &[&str] = &[
    "if",
    "if2",
    "if3",
    "and",
    "or",
    "not",
    "lower",
    "upper",
    "trim",
    "num",
    "rgb",
    "ifequal",
    "ifgreater",
    "iflonger",
    "pad",
    "pad_right",
    "left",
    "right",
    "len",
    "replace",
    "strcmp",
    "stricmp",
    "strstr",
    "add",
    "sub",
    "mul",
    "div",
    "meta",
    "meta_sep",
    "swapprefix",
];

pub(crate) fn validate_nodes(nodes: &[Node]) -> Result<(), TitleFmtError> {
    for node in nodes {
        match node {
            Node::Conditional(inner) => validate_nodes(inner)?,
            Node::Func { name, args } => {
                if !KNOWN_FUNCS.contains(&name.as_str()) {
                    return Err(TitleFmtError::UnknownFunction(name.clone()));
                }
                if name == "rgb" && !(args.is_empty() || args.len() == 3) {
                    return Err(TitleFmtError::InvalidFunctionArgs {
                        name: name.clone(),
                        reason: format!("expected 0 or 3 arguments, got {}", args.len()),
                    });
                }
                for arg in args {
                    validate_nodes(arg)?;
                }
            }
            Node::Literal(_) | Node::Field(_) => {}
        }
    }
    Ok(())
}

pub(crate) fn eval_nodes(nodes: &[Node], track: &Track) -> EvalValue {
    let mut out = String::new();
    let present = eval_nodes_into(nodes, track, &mut out);
    EvalValue { text: out, present }
}

pub(crate) fn eval_nodes_into(nodes: &[Node], track: &Track, out: &mut String) -> bool {
    let mut any_present = false;

    for node in nodes {
        match node {
            Node::Literal(s) => out.push_str(s),
            Node::Field(name) => {
                let start = out.len();
                let present = resolve_field_into(name, track, out);
                if out[start..].contains(RGB_SENTINEL_START) {
                    let sanitized = out[start..].replace('\x1b', "");
                    out.truncate(start);
                    out.push_str(&sanitized);
                }
                any_present |= present;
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

fn eval_func_into(name: &str, args: &[Vec<Node>], track: &Track, out: &mut String) -> bool {
    match name {
        "if" => {
            let start = out.len();
            let cond = args
                .first()
                .is_some_and(|n| eval_nodes_into(n, track, out));
            out.truncate(start);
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
            let start = out.len();
            for arg_nodes in args {
                out.truncate(start);
                if !eval_nodes_into(arg_nodes, track, out) {
                    out.truncate(start);
                    return false;
                }
            }
            out.truncate(start);
            true
        }
        "or" => {
            let start = out.len();
            for arg_nodes in args {
                out.truncate(start);
                if eval_nodes_into(arg_nodes, track, out) {
                    out.truncate(start);
                    return true;
                }
            }
            out.truncate(start);
            false
        }
        "not" => {
            let start = out.len();
            let res = !args
                .first()
                .is_some_and(|n| eval_nodes_into(n, track, out));
            out.truncate(start);
            res
        }
        "lower" | "upper" => {
            let start = out.len();
            if let Some(arg0) = args.first() {
                eval_nodes_into(arg0, track, out);
            }
            let slice = &mut out[start..];
            if slice.is_ascii() {
                if name == "lower" {
                    slice.make_ascii_lowercase();
                } else {
                    slice.make_ascii_uppercase();
                }
            } else {
                let converted = if name == "lower" {
                    slice.to_lowercase()
                } else {
                    slice.to_uppercase()
                };
                out.truncate(start);
                out.push_str(&converted);
            }
            true
        }
        "trim" => {
            let start = out.len();
            if let Some(arg0) = args.first() {
                eval_nodes_into(arg0, track, out);
            }
            let trimmed_len = {
                let s = &out[start..];
                let trimmed = s.trim();
                let lead = trimmed.as_ptr() as usize - s.as_ptr() as usize;
                let len = trimmed.len();
                (lead, len)
            };
            if trimmed_len.0 > 0 {
                out.drain(start..start + trimmed_len.0);
            }
            out.truncate(start + trimmed_len.1);
            true
        }
        "num" => {
            use std::fmt::Write;
            let start = out.len();
            let Some(arg0) = args.first() else {
                return false;
            };
            let arg_present = eval_nodes_into(arg0, track, out);
            let trimmed = out[start..].trim();
            let Ok(n) = trimmed.parse::<i64>() else {
                if !trimmed.is_empty() {
                    tracing::debug!("$num() received non-integer value {trimmed:?}");
                }
                out.truncate(start);
                return false;
            };
            out.truncate(start);
            let width = if let Some(arg1) = args.get(1) {
                eval_nodes_into(arg1, track, out);
                let w_trimmed = out[start..].trim();
                let Ok(w) = w_trimmed.parse::<usize>() else {
                    tracing::debug!("$num() received invalid width {w_trimmed:?}");
                    out.truncate(start);
                    return false;
                };
                w.min(32)
            } else {
                1
            };
            out.truncate(start);
            let _ = write!(out, "{n:0width$}");
            arg_present
        }
        "rgb" => {
            use std::fmt::Write;
            if args.len() == 3 {
                let start = out.len();
                let mut parsed = [0_u8; 3];
                for (idx, dst) in parsed.iter_mut().enumerate() {
                    out.truncate(start);
                    eval_nodes_into(&args[idx], track, out);
                    let raw = out[start..].trim();
                    let Ok(val) = raw.parse::<u8>() else {
                        tracing::debug!("$rgb() received invalid channel #{idx} value {raw:?}; ignoring");
                        out.truncate(start);
                        return false;
                    };
                    *dst = val;
                }
                out.truncate(start);
                let _ = write!(out, "{RGB_SENTINEL_START}{},{},{}]", parsed[0], parsed[1], parsed[2]);
            } else if args.is_empty() {
                out.push_str(RGB_SENTINEL_RESET);
            }
            false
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
        "ifequal" => {
            let a = arg(0).text.trim().parse::<i64>().ok();
            let b = arg(1).text.trim().parse::<i64>().ok();
            if a.is_some() && a == b { arg(2) } else { arg(3) }
        }
        "ifgreater" => {
            let a = arg(0).text.trim().parse::<i64>().ok();
            let b = arg(1).text.trim().parse::<i64>().ok();
            match (a, b) {
                (Some(a), Some(b)) if a > b => arg(2),
                (Some(_), Some(_)) => arg(3),
                _ => EvalValue::empty(),
            }
        }
        "iflonger" => {
            let s = arg(0).text;
            let Ok(len) = arg(1).text.trim().parse::<usize>() else {
                return EvalValue::empty();
            };
            if s.chars().count() > len { arg(2) } else { arg(3) }
        }
        "pad" | "pad_right" => {
            let s = arg(0).text;
            let Ok(width) = arg(1).text.trim().parse::<usize>() else {
                return EvalValue::empty();
            };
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
            let Ok(n) = arg(1).text.trim().parse::<usize>() else {
                return EvalValue::empty();
            };
            EvalValue::present(s.chars().take(n).collect::<String>())
        }
        "right" => {
            let s = arg(0).text;
            let Ok(n) = arg(1).text.trim().parse::<usize>() else {
                return EvalValue::empty();
            };
            let chars: Vec<char> = s.chars().collect();
            let start = chars.len().saturating_sub(n);
            EvalValue::present(chars[start..].iter().collect::<String>())
        }
        "len" => EvalValue::present(arg(0).text.chars().count().to_string()),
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
            if args.is_empty() {
                return EvalValue::empty();
            }
            let mut sum = 0_i64;
            for i in 0..args.len() {
                let Ok(v) = arg(i).text.trim().parse::<i64>() else {
                    return EvalValue::empty();
                };
                sum = sum.saturating_add(v);
            }
            EvalValue::present(sum.to_string())
        }
        "sub" => {
            let Ok(a) = arg(0).text.trim().parse::<i64>() else {
                return EvalValue::empty();
            };
            let Ok(b) = arg(1).text.trim().parse::<i64>() else {
                return EvalValue::empty();
            };
            EvalValue::present(a.saturating_sub(b).to_string())
        }
        "mul" => {
            if args.is_empty() {
                return EvalValue::empty();
            }
            let mut prod = 1_i64;
            for i in 0..args.len() {
                let Ok(v) = arg(i).text.trim().parse::<i64>() else {
                    return EvalValue::empty();
                };
                prod = prod.saturating_mul(v);
            }
            EvalValue::present(prod.to_string())
        }
        "div" => {
            let Ok(a) = arg(0).text.trim().parse::<i64>() else {
                return EvalValue::empty();
            };
            let Ok(b) = arg(1).text.trim().parse::<i64>() else {
                return EvalValue::empty();
            };
            match a.checked_div(b) {
                Some(q) => EvalValue::present(q.to_string()),
                None => EvalValue::empty(),
            }
        }
        "meta" => {
            let field = arg(0).text;
            let vals = track.tags.get_all(&field);
            if let Some(idx_node) = args.get(1) {
                let idx_str = eval_nodes(idx_node, track).text;
                let Ok(idx) = idx_str.trim().parse::<usize>() else {
                    return EvalValue::empty();
                };
                match vals.get(idx) {
                    Some(v) => EvalValue::present(v.as_str()),
                    None => EvalValue::empty(),
                }
            } else if vals.is_empty() {
                EvalValue::empty()
            } else {
                EvalValue::present(rb_core::TagMap::join_values(vals, ", "))
            }
        }
        "meta_sep" => {
            let field = arg(0).text;
            let sep = if args.len() > 1 { arg(1).text } else { ", ".into() };
            let vals = track.tags.get_all(&field);
            if vals.is_empty() {
                EvalValue::empty()
            } else {
                EvalValue::present(rb_core::TagMap::join_values(vals, &sep))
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
        unknown => {
            tracing::warn!("Unknown titlefmt function '${unknown}(...)'");
            EvalValue::empty()
        }
    }
}

