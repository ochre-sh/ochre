use crate::token::{Comment, StrPart, Token, TokenKind};
use ochre_diagnostics::{Diagnostic, Span};

pub struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    base_offset: usize,
    file_id: u32,
    comments: Vec<Comment>,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str) -> Self {
        Self::with_file(src, 0)
    }

    pub fn with_file(src: &'a str, file_id: u32) -> Self {
        Self::with_offset_and_file(src, 0, file_id)
    }

    pub fn with_offset(src: &'a str, base_offset: usize) -> Self {
        Self::with_offset_and_file(src, base_offset, 0)
    }

    pub fn with_offset_and_file(src: &'a str, base_offset: usize, file_id: u32) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            base_offset,
            file_id,
            comments: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    pub fn tokenize(self) -> (Vec<Token>, Vec<Diagnostic>) {
        let (tokens, _comments, diags) = self.tokenize_with_comments();
        (tokens, diags)
    }

    pub fn tokenize_with_comments(mut self) -> (Vec<Token>, Vec<Comment>, Vec<Diagnostic>) {
        let mut tokens = Vec::new();
        loop {
            let preceded_by_newline = self.skip_whitespace_and_comments();
            let start = self.pos;
            let Some(b) = self.peek() else {
                tokens.push(Token::new(
                    TokenKind::Eof,
                    self.span(start, start),
                    preceded_by_newline,
                ));
                break;
            };

            let kind = match b {
                b'(' => {
                    self.advance();
                    TokenKind::LParen
                }
                b')' => {
                    self.advance();
                    TokenKind::RParen
                }
                b'{' => {
                    self.advance();
                    TokenKind::LBrace
                }
                b'}' => {
                    self.advance();
                    TokenKind::RBrace
                }
                b'[' => {
                    self.advance();
                    TokenKind::LBracket
                }
                b']' => {
                    self.advance();
                    TokenKind::RBracket
                }
                b'#' if self.peek_at(1) == Some(b'{') => {
                    self.advance();
                    self.advance();
                    TokenKind::HashBrace
                }
                b',' => {
                    self.advance();
                    TokenKind::Comma
                }
                b':' => {
                    self.advance();
                    TokenKind::Colon
                }
                b';' => {
                    self.advance();
                    TokenKind::Semi
                }
                b'.' => {
                    self.advance();
                    if self.peek() == Some(b'.') {
                        self.advance();
                        TokenKind::DotDot
                    } else {
                        TokenKind::Dot
                    }
                }
                b'?' => {
                    self.advance();
                    if self.peek() == Some(b'?') {
                        self.advance();
                        TokenKind::QuestionQuestion
                    } else {
                        TokenKind::Question
                    }
                }
                b'+' => {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        TokenKind::PlusEq
                    } else {
                        TokenKind::Plus
                    }
                }
                b'-' => {
                    self.advance();
                    if self.peek() == Some(b'>') {
                        self.advance();
                        TokenKind::Arrow
                    } else if self.peek() == Some(b'=') {
                        self.advance();
                        TokenKind::MinusEq
                    } else {
                        TokenKind::Minus
                    }
                }
                b'*' => {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        TokenKind::StarEq
                    } else {
                        TokenKind::Star
                    }
                }
                b'/' => {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        TokenKind::SlashEq
                    } else {
                        TokenKind::Slash
                    }
                }
                b'%' => {
                    self.advance();
                    TokenKind::Percent
                }
                b'!' => {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        TokenKind::BangEq
                    } else {
                        TokenKind::Bang
                    }
                }
                b'=' => {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        TokenKind::EqEq
                    } else if self.peek() == Some(b'>') {
                        self.advance();
                        TokenKind::FatArrow
                    } else {
                        TokenKind::Eq
                    }
                }
                b'<' => {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        TokenKind::LtEq
                    } else {
                        TokenKind::Lt
                    }
                }
                b'>' => {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        TokenKind::GtEq
                    } else {
                        TokenKind::Gt
                    }
                }
                b'&' if self.peek_at(1) == Some(b'&') => {
                    self.advance();
                    self.advance();
                    TokenKind::AmpAmp
                }
                b'|' if self.peek_at(1) == Some(b'|') => {
                    self.advance();
                    self.advance();
                    TokenKind::PipePipe
                }
                b'"' => self.lex_string(start),
                b'\'' => self.lex_raw_string(start),
                b'0'..=b'9' => self.lex_number(start),
                b if is_ident_start(b) => self.lex_ident(start),
                _ => {
                    let ch = self.src[self.pos..].chars().next().unwrap();
                    self.pos += ch.len_utf8();
                    self.diagnostics.push(
                        Diagnostic::error(
                            format!("unexpected character `{ch}`"),
                            self.span(start, self.pos),
                        )
                        .with_label("not valid Ochre syntax"),
                    );
                    continue;
                }
            };

            let end = self.pos;
            tokens.push(Token::new(kind, self.span(start, end), preceded_by_newline));
        }

        (tokens, self.comments, self.diagnostics)
    }

    fn span(&self, start: usize, end: usize) -> Span {
        Span::with_file(self.base_offset + start, self.base_offset + end, self.file_id)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn advance(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_whitespace_and_comments(&mut self) -> bool {
        let mut saw_newline = false;
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r') => {
                    self.advance();
                }
                Some(b'\n') => {
                    saw_newline = true;
                    self.advance();
                }
                Some(b'/') if self.peek_at(1) == Some(b'/') => {
                    let start = self.pos;
                    self.advance();
                    self.advance();
                    while let Some(b) = self.peek() {
                        if b == b'\n' {
                            break;
                        }
                        self.advance();
                    }
                    let text = self.src[start..self.pos].trim_end_matches('\r').to_string();
                    self.comments.push(Comment {
                        text,
                        span: self.span(start, self.pos),
                        is_line: true,
                    });
                }
                Some(b'/') if self.peek_at(1) == Some(b'*') => {
                    let start = self.pos;
                    self.advance();
                    self.advance();
                    let mut depth = 1;
                    while depth > 0 {
                        match (self.peek(), self.peek_at(1)) {
                            (Some(b'/'), Some(b'*')) => {
                                self.advance();
                                self.advance();
                                depth += 1;
                            }
                            (Some(b'*'), Some(b'/')) => {
                                self.advance();
                                self.advance();
                                depth -= 1;
                            }
                            (Some(b'\n'), _) => {
                                saw_newline = true;
                                self.advance();
                            }
                            (Some(_), _) => {
                                self.advance();
                            }
                            (None, _) => {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        "unterminated block comment",
                                        self.span(start, self.pos),
                                    )
                                    .with_help("add a closing `*/`"),
                                );
                                break;
                            }
                        }
                    }
                    self.comments.push(Comment {
                        text: self.src[start..self.pos].to_string(),
                        span: self.span(start, self.pos),
                        is_line: false,
                    });
                }
                _ => break,
            }
        }
        saw_newline
    }

    fn lex_number(&mut self, start: usize) -> TokenKind {
        let mut is_float = false;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || b == b'_' {
                self.advance();
            } else {
                break;
            }
        }
        if self.peek() == Some(b'.') && self.peek_at(1).is_some_and(|b| b.is_ascii_digit()) {
            is_float = true;
            self.advance();
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        let raw: String = self.src[start..self.pos]
            .chars()
            .filter(|&c| c != '_')
            .collect();
        if is_float {
            match raw.parse::<f64>() {
                Ok(v) => TokenKind::Float(v),
                Err(_) => {
                    self.diagnostics.push(Diagnostic::error(
                        format!("invalid float literal `{raw}`"),
                        self.span(start, self.pos),
                    ));
                    TokenKind::Float(0.0)
                }
            }
        } else {
            const I64_MIN_MAGNITUDE: u64 = (i64::MAX as u64) + 1;
            match raw.parse::<u64>() {
                Ok(v) if v <= I64_MIN_MAGNITUDE => TokenKind::Int(v),
                _ => {
                    self.diagnostics.push(Diagnostic::error(
                        format!("invalid integer literal `{raw}`"),
                        self.span(start, self.pos),
                    ));
                    TokenKind::Int(0)
                }
            }
        }
    }

    fn lex_ident(&mut self, start: usize) -> TokenKind {
        while let Some(b) = self.peek() {
            if is_ident_continue(b) {
                self.advance();
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        match text {
            "fn" => TokenKind::Fn,
            "let" => TokenKind::Let,
            "var" => TokenKind::Var,
            "struct" => TokenKind::Struct,
            "enum" => TokenKind::Enum,
            "match" => TokenKind::Match,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "while" => TokenKind::While,
            "for" => TokenKind::For,
            "in" => TokenKind::In,
            "return" => TokenKind::Return,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "Ok" => TokenKind::Ok,
            "Err" => TokenKind::Err,
            "Some" => TokenKind::Some,
            "None" => TokenKind::None,
            "spawn" => TokenKind::Spawn,
            "import" => TokenKind::Import,
            "impl" => TokenKind::Impl,
            _ => TokenKind::Ident(text.to_string()),
        }
    }

    fn lex_string(&mut self, start: usize) -> TokenKind {
        self.advance(); // opening '"'
        let mut parts: Vec<StrPart> = Vec::new();
        let mut current = String::new();
        let mut has_interpolation = false;

        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    self.advance();
                    if has_interpolation {
                        if !current.is_empty() {
                            parts.push(StrPart::Literal(current));
                        }
                        return TokenKind::InterpolatedStr(parts);
                    } else {
                        return TokenKind::Str(current);
                    }
                }
                b'\\' => {
                    self.advance();
                    match self.advance() {
                        Some(b'n') => current.push('\n'),
                        Some(b'r') => current.push('\r'),
                        Some(b't') => current.push('\t'),
                        Some(b'\\') => current.push('\\'),
                        Some(b'"') => current.push('"'),
                        Some(b'{') => current.push('{'),
                        Some(b'}') => current.push('}'),
                        Some(other) => {
                            let ch = other as char;
                            self.diagnostics.push(Diagnostic::error(
                                format!("unknown escape sequence `\\{ch}`"),
                                self.span(self.pos - 2, self.pos),
                            ));
                        }
                        None => break,
                    }
                }
                b'{' => {
                    has_interpolation = true;
                    if !current.is_empty() {
                        parts.push(StrPart::Literal(std::mem::take(&mut current)));
                    }
                    self.advance(); // consume '{'
                    let expr_start = self.pos;
                    let mut brace_depth = 1usize;
                    let mut in_str = false;
                    while let Some(c) = self.peek() {
                        if in_str {
                            if c == b'\\' {
                                self.advance();
                                self.advance();
                                continue;
                            }
                            if c == b'"' {
                                in_str = false;
                            }
                            self.advance();
                            continue;
                        }
                        match c {
                            b'"' => {
                                in_str = true;
                                self.advance();
                            }
                            b'{' => {
                                brace_depth += 1;
                                self.advance();
                            }
                            b'}' => {
                                brace_depth -= 1;
                                if brace_depth == 0 {
                                    let expr_end = self.pos;
                                    self.advance(); // consume '}'
                                    parts.push(StrPart::Expr {
                                        source: self.src[expr_start..expr_end].to_string(),
                                        offset: self.base_offset + expr_start,
                                    });
                                    break;
                                }
                                self.advance();
                            }
                            _ => {
                                self.advance();
                            }
                        }
                    }
                    if brace_depth > 0 {
                        self.diagnostics.push(
                            Diagnostic::error(
                                "unterminated string interpolation",
                                self.span(expr_start - 1, self.pos),
                            )
                            .with_help("close the interpolation with `}`"),
                        );
                        return TokenKind::InterpolatedStr(parts);
                    }
                }
                _ => {
                    let ch = self.src[self.pos..].chars().next().unwrap();
                    current.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }

        self.diagnostics.push(
            Diagnostic::error("unterminated string literal", self.span(start, self.pos))
                .with_help("add a closing `\"`"),
        );
        TokenKind::Str(current)
    }

    fn lex_raw_string(&mut self, start: usize) -> TokenKind {
        self.advance(); // opening '\''
        let content_start = self.pos;
        while let Some(b) = self.peek() {
            if b == b'\'' {
                let s = self.src[content_start..self.pos].to_string();
                self.advance();
                return TokenKind::RawStr(s);
            }
            self.advance();
        }
        self.diagnostics.push(
            Diagnostic::error("unterminated raw string literal", self.span(start, self.pos))
                .with_help("add a closing `'`"),
        );
        TokenKind::RawStr(self.src[content_start..self.pos].to_string())
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
