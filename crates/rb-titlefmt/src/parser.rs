use crate::TitleFmtError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    Literal(String),
    Field(String),
    Conditional(Vec<Node>),
    Func { name: String, args: Vec<Vec<Node>> },
}

pub(crate) fn parse_pattern(input: &str) -> Result<Vec<Node>, TitleFmtError> {
    let mut p = Parser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    p.parse_sequence(StopAt::Eof)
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
                    let quote_start = self.pos;
                    self.pos += 1;
                    if self.peek() == Some(b'\'') {
                        // '' escapes a literal single quote
                        self.pos += 1;
                        lit.push('\'');
                    } else {
                        let mut closed = false;
                        while let Some(c) = self.peek_char() {
                            if c == '\'' {
                                self.pos += 1;
                                closed = true;
                                break;
                            }
                            lit.push(c);
                            self.pos += c.len_utf8();
                        }
                        if !closed {
                            return Err(TitleFmtError::UnterminatedQuote(quote_start));
                        }
                    }
                }
                b'[' => {
                    let start = self.pos;
                    self.pos += 1;
                    flush_lit(&mut lit, &mut nodes);
                    let inner = self.parse_sequence(StopAt::Bracket).map_err(|e| match e {
                        TitleFmtError::UnterminatedConditional(_) => {
                            TitleFmtError::UnterminatedConditional(start)
                        }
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
                            let arg = self.parse_sequence(StopAt::FuncArg).map_err(|e| match e {
                                TitleFmtError::UnterminatedFunction(ref inner, _)
                                    if inner.is_empty() =>
                                {
                                    TitleFmtError::UnterminatedFunction(name.clone(), start)
                                }
                                other => other,
                            })?;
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

