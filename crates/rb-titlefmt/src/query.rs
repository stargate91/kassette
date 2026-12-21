use crate::{EvalValue, TitleFmtError, resolve_field};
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
        match self {
            QueryExpr::And(a, b) => a.matches(track) && b.matches(track),
            QueryExpr::Or(a, b) => a.matches(track) || b.matches(track),
            QueryExpr::Not(a) => !a.matches(track),
            QueryExpr::FreeText(q) => {
                let q = q.to_lowercase();
                let haystacks = [
                    resolve_field("artist", track).text,
                    resolve_field("album", track).text,
                    resolve_field("title", track).text,
                    resolve_field("genre", track).text,
                    track.path.to_string_lossy().into_owned(),
                ];
                haystacks.iter().any(|h| h.to_lowercase().contains(&q))
            }
            QueryExpr::Has { field, value } => {
                let v = eval_query_field(field, track);
                v.present && v.text.to_lowercase().contains(&value.to_lowercase())
            }
            QueryExpr::Is { field, value } => {
                let v = eval_query_field(field, track);
                v.present && v.text.eq_ignore_ascii_case(value)
            }
            QueryExpr::Greater { field, value } => {
                let v = eval_query_field(field, track);
                v.present && v.text.trim().parse::<i64>().is_ok_and(|n| n > *value)
            }
            QueryExpr::Less { field, value } => {
                let v = eval_query_field(field, track);
                v.present && v.text.trim().parse::<i64>().is_ok_and(|n| n < *value)
            }
            QueryExpr::Equal { field, value } => {
                let v = eval_query_field(field, track);
                v.present && v.text.trim().parse::<i64>().is_ok_and(|n| n == *value)
            }
            QueryExpr::Present { field } => eval_query_field(field, track).present,
            QueryExpr::Missing { field } => !eval_query_field(field, track).present,
        }
    }
}

fn eval_query_field(field: &str, track: &Track) -> EvalValue {
    let trimmed = field.trim();
    if trimmed.starts_with('%') && trimmed.ends_with('%') && trimmed.len() >= 2 {
        resolve_field(&trimmed[1..trimmed.len() - 1], track)
    } else {
        resolve_field(trimmed, track)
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

    let field = tok.clone();
    *idx += 1;

    if let Some(op) = tokens.get(*idx).map(String::as_str) {
        match op {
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
                    .ok_or_else(|| TitleFmtError::InvalidQuery(format!("missing operand for {op}")))?
                    .clone();
                *idx += 1;
                return match op {
                    "IS" => Ok(QueryExpr::Is { field, value: val }),
                    "HAS" => Ok(QueryExpr::Has { field, value: val }),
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
    }

    Ok(QueryExpr::FreeText(field))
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

