use ochre_diagnostics::Span;

#[derive(Debug, Clone, PartialEq)]
pub enum StrPart {
    Literal(String),
    Expr { source: String, offset: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Comment {
    pub text: String,
    pub span: Span,
    pub is_line: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Literals
    Int(u64),
    Float(f64),
    Str(String),
    RawStr(String),
    InterpolatedStr(Vec<StrPart>),
    Ident(String),

    // Keywords
    Fn,
    Let,
    Var,
    Struct,
    Enum,
    Match,
    If,
    Else,
    While,
    For,
    In,
    Return,
    Break,
    Continue,
    True,
    False,
    Ok,
    Err,
    Some,
    None,
    Spawn,
    Import,
    Impl,

    // Delimiters
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    HashBrace, // #{ for map literals

    // Punctuation & Operators
    Comma,
    Colon,
    Semi,
    Dot,
    DotDot,     // ..
    Arrow,      // ->
    FatArrow,   // =>
    Question,   // ?
    QuestionQuestion, // ??
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    Eq,
    EqEq,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AmpAmp,
    PipePipe,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,

    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    pub preceded_by_newline: bool,
}

impl Token {
    pub fn new(kind: TokenKind, span: Span, preceded_by_newline: bool) -> Self {
        Self {
            kind,
            span,
            preceded_by_newline,
        }
    }
}
