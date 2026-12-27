use crate::fields::resolve_field_into;
use crate::parser::Node;
use crate::{EvalValue, RGB_SENTINEL_RESET, RGB_SENTINEL_START};
use rb_core::Track;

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
            let (n, valid_num) = if let Some(arg0) = args.first() {
                let arg_present = eval_nodes_into(arg0, track, out);
                let trimmed = out[start..].trim();
                match trimmed.parse::<i64>() {
                    Ok(v) => (v, arg_present),
                    Err(_) => {
                        if !trimmed.is_empty() {
                            tracing::debug!("$num() received non-integer value {trimmed:?}, coercing to 0");
                        }
                        (0, false)
                    }
                }
            } else {
                (0, false)
            };
            out.truncate(start);
            let width = if let Some(arg1) = args.get(1) {
                eval_nodes_into(arg1, track, out);
                let trimmed = out[start..].trim();
                match trimmed.parse::<usize>() {
                    Ok(w) => w.min(32),
                    Err(_) => {
                        if !trimmed.is_empty() {
                            tracing::debug!("$num() received invalid width {trimmed:?}, defaulting to 1");
                        }
                        1
                    }
                }
            } else {
                1
            };
            out.truncate(start);
            let _ = write!(out, "{n:0width$}");
            valid_num
        }
        "rgb" => {
            use std::fmt::Write;
            if args.len() >= 3 {
                let start = out.len();
                let mut parse_u8 = |idx: usize| -> u8 {
                    out.truncate(start);
                    eval_nodes_into(&args[idx], track, out);
                    out[start..].trim().parse::<u8>().unwrap_or(255)
                };
                let r = parse_u8(0);
                let g = parse_u8(1);
                let b = parse_u8(2);
                out.truncate(start);
                let _ = write!(out, "{RGB_SENTINEL_START}{r},{g},{b}]");
            } else {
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
            let a = arg(0).text.trim().parse::<i64>().unwrap_or(0);
            let b = arg(1).text.trim().parse::<i64>().unwrap_or(0);
            if a > b { arg(2) } else { arg(3) }
        }
        "iflonger" => {
            let s = arg(0).text;
            let len = arg(1).text.trim().parse::<usize>().unwrap_or(0);
            if s.chars().count() > len { arg(2) } else { arg(3) }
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
                .fold(0_i64, |acc, v| acc.saturating_add(v));
            EvalValue::present(sum.to_string())
        }
        "sub" => {
            let a = arg(0).text.trim().parse::<i64>().unwrap_or(0);
            let b = arg(1).text.trim().parse::<i64>().unwrap_or(0);
            EvalValue::present(a.saturating_sub(b).to_string())
        }
        "mul" => {
            let prod: i64 = (0..args.len())
                .filter_map(|i| arg(i).text.trim().parse::<i64>().ok())
                .fold(1_i64, |acc, v| acc.saturating_mul(v));
            EvalValue::present(prod.to_string())
        }
        "div" => {
            let a = arg(0).text.trim().parse::<i64>().unwrap_or(0);
            match arg(1).text.trim().parse::<i64>() {
                Ok(b) if b != 0 => EvalValue::present((a / b).to_string()),
                _ => EvalValue::empty(),
            }
        }
        "meta" => {
            let field = arg(0).text;
            let vals = track.tags.get_all(&field);
            if let Some(idx_str) = args.get(1).map(|n| eval_nodes(n, track).text) {
                let idx = idx_str.trim().parse::<usize>().unwrap_or(0);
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

