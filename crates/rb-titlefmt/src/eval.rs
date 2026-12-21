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

