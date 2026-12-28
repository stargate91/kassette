use crate::{TitleFmtError, resolve_field_into};
use rb_core::Track;

/// Library / Autoplaylist query engine supporting foobar2000 query syntax.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryExpr {
    And(Box<QueryExpr>, Box<QueryExpr>),
    Or(Box<QueryExpr>, Box<QueryExpr>),
    Not(Box<QueryExpr>),
    FreeText(String),
    Has { field: String, value: String },
    Is { field: String, value: String },
    Greater { field: String, value: i64 },
    Less { field: String, value: i64 },
    Equal { field: String, value: i64 },
    Present { field: String },
    Missing { field: String },
}

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        return h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    haystack.to_lowercase().contains(needle_lower)
}

impl QueryExpr {
    pub fn parse(input: &str) -> Result<Option<Self>, TitleFmtError> {
        let tokens = tokenize_query(input)?;
        if tokens.is_empty() {
            return Ok(None);
        }
        let mut idx = 0;
        let expr = parse_or(&tokens, &mut idx)?;
        if idx < tokens.len() {
            return Err(TitleFmtError::InvalidQuery(format!(
                "unexpected token '{}'",
                tokens[idx]
            )));
        }
        Ok(Some(expr))
    }

    pub fn matches(&self, track: &Track) -> bool {
        let mut scratch = String::new();
        self.matches_with_scratch(track, &mut scratch)
    }

    pub fn matches_with_scratch(&self, track: &Track, buf: &mut String) -> bool {
        match self {
            QueryExpr::And(a, b) => {
                a.matches_with_scratch(track, buf) && b.matches_with_scratch(track, buf)
            }
            QueryExpr::Or(a, b) => {
                a.matches_with_scratch(track, buf) || b.matches_with_scratch(track, buf)
            }
            QueryExpr::Not(a) => !a.matches_with_scratch(track, buf),
            QueryExpr::FreeText(q) => {
                for field in ["artist", "album", "title", "genre"] {
                    buf.clear();
                    resolve_field_into(field, track, buf);
                    if contains_ignore_case(buf, q) {
                        return true;
                    }
                }
                contains_ignore_case(&track.path.to_string_lossy(), q)
            }
            QueryExpr::Has { field, value } => {
                let present = eval_query_field_into(field, track, buf);
                present && contains_ignore_case(buf, value)
            }
            QueryExpr::Is { field, value } => {
                let present = eval_query_field_into(field, track, buf);
                present && buf.eq_ignore_ascii_case(value)
            }
            QueryExpr::Greater { field, value } => {
                let present = eval_query_field_into(field, track, buf);
                present && buf.trim().parse::<i64>().is_ok_and(|n| n > *value)
            }
            QueryExpr::Less { field, value } => {
                let present = eval_query_field_into(field, track, buf);
                present && buf.trim().parse::<i64>().is_ok_and(|n| n < *value)
            }
            QueryExpr::Equal { field, value } => {
                let present = eval_query_field_into(field, track, buf);
                present && buf.trim().parse::<i64>().is_ok_and(|n| n == *value)
            }
            QueryExpr::Present { field } => eval_query_field_into(field, track, buf),
            QueryExpr::Missing { field } => !eval_query_field_into(field, track, buf),
        }
    }
}

fn eval_query_field_into(field: &str, track: &Track, buf: &mut String) -> bool {
    buf.clear();
    let trimmed = field.trim();
    if trimmed.starts_with('%') && trimmed.ends_with('%') && trimmed.len() >= 2 {
        resolve_field_into(&trimmed[1..trimmed.len() - 1], track, buf)
    } else {
        resolve_field_into(trimmed, track, buf)
    }
}

fn tokenize_query(input: &str) -> Result<Vec<String>, TitleFmtError> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '(' || c == ')' {
            tokens.push(c.to_string());
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut s = String::new();
            let mut closed = false;
            for ch in chars.by_ref() {
                if ch == '"' {
                    closed = true;
                    break;
                }
                s.push(ch);
            }
            if !closed {
                return Err(TitleFmtError::InvalidQuery("unterminated quote".into()));
            }
            tokens.push(s);
        } else {
            let mut s = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() || ch == '(' || ch == ')' {
                    break;
                }
                s.push(ch);
                chars.next();
            }
            tokens.push(s);
        }
    }
    Ok(tokens)
}

fn parse_or(tokens: &[String], idx: &mut usize) -> Result<QueryExpr, TitleFmtError> {
    let mut lhs = parse_and(tokens, idx)?;
    while tokens.get(*idx).is_some_and(|t| t == "OR") {
        *idx += 1;
        let rhs = parse_and(tokens, idx)?;
        lhs = QueryExpr::Or(Box::new(lhs), Box::new(rhs));
    }
    Ok(lhs)
}

fn parse_and(tokens: &[String], idx: &mut usize) -> Result<QueryExpr, TitleFmtError> {
    let mut lhs = parse_not(tokens, idx)?;
    while let Some(tok) = tokens.get(*idx) {
        if tok == "AND" {
            *idx += 1;
            let rhs = parse_not(tokens, idx)?;
            lhs = QueryExpr::And(Box::new(lhs), Box::new(rhs));
        } else if tok != "OR" && tok != ")" {
            // Implicit AND between adjacent terms
            let rhs = parse_not(tokens, idx)?;
            lhs = QueryExpr::And(Box::new(lhs), Box::new(rhs));
        } else {
            break;
        }
    }
    Ok(lhs)
}

fn parse_not(tokens: &[String], idx: &mut usize) -> Result<QueryExpr, TitleFmtError> {
    if tokens.get(*idx).is_some_and(|t| t == "NOT") {
        *idx += 1;
        let inner = parse_not(tokens, idx)?;
        return Ok(QueryExpr::Not(Box::new(inner)));
    }
    parse_primary(tokens, idx)
}

fn parse_primary(tokens: &[String], idx: &mut usize) -> Result<QueryExpr, TitleFmtError> {
    let tok = tokens
        .get(*idx)
        .ok_or_else(|| TitleFmtError::InvalidQuery("unexpected end of query".into()))?;
    if tok == "(" {
        *idx += 1;
        let expr = parse_or(tokens, idx)?;
        if tokens.get(*idx).map(String::as_str) != Some(")") {
            return Err(TitleFmtError::InvalidQuery("expected ')'".into()));
        }
        *idx += 1;
        return Ok(expr);
    }
    if matches!(tok.as_str(), ")" | "AND" | "OR") {
        return Err(TitleFmtError::InvalidQuery(format!(
            "unexpected query token '{tok}'"
        )));
    }

    let field = tok.clone();
    *idx += 1;
    let is_field_token =
        field.starts_with('%') && field.ends_with('%') && field.len() >= 2;

    if let Some(op) = tokens.get(*idx).map(String::as_str) {
        let matched_op = if is_field_token {
            match op.to_ascii_uppercase().as_str() {
                "PRESENT" => Some("PRESENT"),
                "MISSING" => Some("MISSING"),
                "IS" => Some("IS"),
                "HAS" => Some("HAS"),
                "GREATER" => Some("GREATER"),
                "LESS" => Some("LESS"),
                "EQUAL" => Some("EQUAL"),
                _ => None,
            }
        } else {
            match op {
                "PRESENT" | "MISSING" | "IS" | "HAS" | "GREATER" | "LESS" | "EQUAL" => Some(op),
                _ => None,
            }
        };
        if let Some(canon_op) = matched_op {
            match canon_op {
                "PRESENT" => {
                    *idx += 1;
                    return Ok(QueryExpr::Present { field });
                }
                "MISSING" => {
                    *idx += 1;
                    return Ok(QueryExpr::Missing { field });
                }
                "IS" | "HAS" | "GREATER" | "LESS" | "EQUAL" => {
                    *idx += 1;
                    let val = tokens
                        .get(*idx)
                        .ok_or_else(|| {
                            TitleFmtError::InvalidQuery(format!("missing operand for {canon_op}"))
                        })?
                        .clone();
                    *idx += 1;
                    return match canon_op {
                        "IS" => Ok(QueryExpr::Is { field, value: val }),
                        "HAS" => Ok(QueryExpr::Has {
                            field,
                            value: val.to_lowercase(),
                        }),
                        "GREATER" => Ok(QueryExpr::Greater {
                            field,
                            value: val
                                .parse()
                                .map_err(|_| TitleFmtError::InvalidQuery("expected integer".into()))?,
                        }),
                        "LESS" => Ok(QueryExpr::Less {
                            field,
                            value: val
                                .parse()
                                .map_err(|_| TitleFmtError::InvalidQuery("expected integer".into()))?,
                        }),
                        "EQUAL" => Ok(QueryExpr::Equal {
                            field,
                            value: val
                                .parse()
                                .map_err(|_| TitleFmtError::InvalidQuery("expected integer".into()))?,
                        }),
                        _ => unreachable!(),
                    };
                }
                _ => {}
            }
        } else if is_field_token {
            return Err(TitleFmtError::InvalidQuery(format!(
                "unknown or invalid query operator '{op}' after {field}; expected PRESENT, MISSING, IS, HAS, GREATER, LESS, or EQUAL"
            )));
        }
    } else if is_field_token {
        return Err(TitleFmtError::InvalidQuery(format!(
            "missing query operator after field {field}"
        )));
    }

    Ok(QueryExpr::FreeText(field.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::sample_track;

    #[test]
    fn query_engine_filters_tracks() {
        let track = sample_track();
        let q1 = QueryExpr::parse("%genre% HAS Rock AND %rating% GREATER 3").unwrap().unwrap();
        assert!(q1.matches(&track));

        let q2 = QueryExpr::parse("NOT %codec% IS MP3 AND (%date% IS 1975 OR %date% IS 1973)").unwrap().unwrap();
        assert!(q2.matches(&track));

        let q3 = QueryExpr::parse("%rating% LESS 4").unwrap().unwrap();
        assert!(!q3.matches(&track));
    }
}

