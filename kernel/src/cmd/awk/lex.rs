//! AWK lexer (spec L14a section 5.2): tokens with one-based line and column.
//! Comments produce no token; an unescaped LF is a token; a backslash-LF is a
//! continuation. String escapes decode in `string` below.
use super::super::support::push_cp_utf8;
use crate::mem::{KBytes, MemError};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Kind {
    Eof = 0, RParen, RBracket, Begin, End, Name, Number, Str, Regex, Other, Inc, Dec,
    Newline, Semicolon, LBrace, RBrace, LParen, LBracket, Comma, Print, Printf,
    If, Else, While, Do, For, In, Break, Continue, Next, Nextfile, Exit, Return, Delete,
    Dollar, Question, Colon, Not,
    Assign, PlusEq, MinusEq, StarEq, SlashEq, PercentEq, CaretEq,
    Caret, StarStar, Star, Slash, Percent, Plus, Minus, Lt, Le, Eq, Ne, Ge, Gt, Match, NotMatch, And, Or,
    Pipe, Function, Append, Getline,
}

const KINDS: [Kind; 62] = [
    Kind::Eof, Kind::RParen, Kind::RBracket, Kind::Begin, Kind::End, Kind::Name, Kind::Number, Kind::Str, Kind::Regex, Kind::Other, Kind::Inc, Kind::Dec,
    Kind::Newline, Kind::Semicolon, Kind::LBrace, Kind::RBrace, Kind::LParen, Kind::LBracket, Kind::Comma, Kind::Print, Kind::Printf,
    Kind::If, Kind::Else, Kind::While, Kind::Do, Kind::For, Kind::In, Kind::Break, Kind::Continue, Kind::Next, Kind::Nextfile, Kind::Exit, Kind::Return, Kind::Delete,
    Kind::Dollar, Kind::Question, Kind::Colon, Kind::Not,
    Kind::Assign, Kind::PlusEq, Kind::MinusEq, Kind::StarEq, Kind::SlashEq, Kind::PercentEq, Kind::CaretEq,
    Kind::Caret, Kind::StarStar, Kind::Star, Kind::Slash, Kind::Percent, Kind::Plus, Kind::Minus, Kind::Lt, Kind::Le, Kind::Eq, Kind::Ne, Kind::Ge, Kind::Gt, Kind::Match, Kind::NotMatch, Kind::And, Kind::Or,
];

const TAG_TWO: u8 = 70;
const TAG_STR: u8 = 82;
const TAG_IDENT: u8 = 83;
const TAG_DIGIT: u8 = 84;
const TAG_DOT: u8 = 85;

const ASCII_TOK: [u8; 96] = {
    let mut t = [Kind::Other as u8; 96];
    let pairs: &[(u8, u8)] = &[
        (b'!', TAG_TWO + 7), (b'"', TAG_STR), (b'$', Kind::Dollar as u8),
        (b'%', TAG_TWO + 4), (b'&', TAG_TWO + 10), (b'(', Kind::LParen as u8),
        (b')', Kind::RParen as u8), (b'*', TAG_TWO + 2), (b'+', TAG_TWO),
        (b',', Kind::Comma as u8), (b'-', TAG_TWO + 1), (b'.', TAG_DOT),
        (b'/', TAG_TWO + 3), (b':', Kind::Colon as u8), (b';', Kind::Semicolon as u8),
        (b'<', TAG_TWO + 8), (b'=', TAG_TWO + 6), (b'>', TAG_TWO + 9),
        (b'?', Kind::Question as u8), (b'[', Kind::LBracket as u8),
        (b']', Kind::RBracket as u8), (b'^', TAG_TWO + 5), (b'_', TAG_IDENT),
        (b'{', Kind::LBrace as u8), (b'|', TAG_TWO + 11), (b'}', Kind::RBrace as u8),
        (b'~', Kind::Match as u8),
    ];
    let mut i = 0;
    while i < pairs.len() { t[(pairs[i].0 - 0x20) as usize] = pairs[i].1; i += 1; }
    let mut c = b'0';
    while c <= b'9' { t[(c - 0x20) as usize] = TAG_DIGIT; c += 1; }
    let mut c = b'A';
    while c <= b'Z' { t[(c - 0x20) as usize] = TAG_IDENT; c += 1; }
    let mut c = b'a';
    while c <= b'z' { t[(c - 0x20) as usize] = TAG_IDENT; c += 1; }
    t
};

const TWO_OPS: [(u8, Kind, u8, Kind, Kind); 12] = [
    (b'+', Kind::Inc, b'=', Kind::PlusEq, Kind::Plus),
    (b'-', Kind::Dec, b'=', Kind::MinusEq, Kind::Minus),
    (b'*', Kind::StarStar, b'=', Kind::StarEq, Kind::Star),
    (b'=', Kind::SlashEq, 0, Kind::Slash, Kind::Slash),
    (b'=', Kind::PercentEq, 0, Kind::Percent, Kind::Percent),
    (b'=', Kind::CaretEq, 0, Kind::Caret, Kind::Caret),
    (b'=', Kind::Eq, 0, Kind::Assign, Kind::Assign),
    (b'=', Kind::Ne, b'~', Kind::NotMatch, Kind::Not),
    (b'=', Kind::Le, 0, Kind::Lt, Kind::Lt),
    (b'=', Kind::Ge, b'>', Kind::Append, Kind::Gt),
    (b'&', Kind::And, 0, Kind::Other, Kind::Other),
    (b'|', Kind::Or, 0, Kind::Other, Kind::Pipe),
];

/// One token. `span` is the source range for names and numbers; string and regex
/// bytes are written into the caller's reusable `text` buffer.
#[derive(Clone, Copy)]
pub(crate) struct Token {
    pub kind: Kind,
    pub line: u32,
    pub col: u32,
    pub span: (usize, usize),
}

impl Token {
    pub(crate) fn is(&self, kind: Kind) -> bool {
        self.kind == kind
    }
}

pub(crate) struct Lexer<'a> {
    s: &'a [u8],
    pos: usize,
    line: u32,
    col: u32,
    can_regex: bool,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(s: &'a [u8]) -> Self {
        Self { s, pos: 0, line: 1, col: 1, can_regex: true }
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }
    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(b)
    }
    fn eat(&mut self, want: u8) -> bool {
        if self.peek() == Some(want) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn at(&self, kind: Kind) -> Token {
        Token { kind, line: self.line, col: self.col, span: (self.pos, self.pos) }
    }
    /// Skips blanks, comments and line continuations before the next token.
    #[inline(never)]
    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | 0x0b | 0x0c) => {
                    self.bump();
                }
                Some(b'#') => {
                    while matches!(self.peek(), Some(b) if b != b'\n') {
                        self.bump();
                    }
                }
                Some(b'\\') if self.s.get(self.pos + 1) == Some(&b'\n') => {
                    self.bump();
                    self.bump();
                }
                _ => return,
            }
        }
    }
    pub(crate) fn next_token(&mut self, text: &mut KBytes) -> Result<Token, MemError> {
        let tok = self.raw_token(text)?;
        self.can_regex = (tok.kind as u8) >= Kind::Newline as u8;
        Ok(tok)
    }
    #[inline(never)]
    fn ident(&mut self, start: usize) -> Kind {
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
            self.bump();
        }
        let s = &self.s[start..self.pos];
        for &(kw, k) in &[
            (b"BEGIN".as_slice(), Kind::Begin), (b"END".as_slice(), Kind::End),
            (b"print", Kind::Print), (b"printf", Kind::Printf),
            (b"if", Kind::If), (b"else", Kind::Else), (b"while", Kind::While),
            (b"do", Kind::Do), (b"for", Kind::For), (b"in", Kind::In),
            (b"break", Kind::Break), (b"continue", Kind::Continue),
            (b"next", Kind::Next), (b"nextfile", Kind::Nextfile),
            (b"exit", Kind::Exit), (b"return", Kind::Return), (b"delete", Kind::Delete),
            (b"function", Kind::Function), (b"getline", Kind::Getline),
        ] {
            if s == kw { return k; }
        }
        Kind::Name
    }
    fn raw_token(&mut self, text: &mut KBytes) -> Result<Token, MemError> {
        self.skip_trivia();
        let (line, col, start) = (self.line, self.col, self.pos);
        let mk = |kind: Kind, end: usize| Token { kind, line, col, span: (start, end) };
        let Some(b) = self.bump() else { return Ok(self.at(Kind::Eof)); };
        if b == b'\n' { return Ok(mk(Kind::Newline, self.pos)); }
        if b < 0x20 || b >= 0x80 { return Ok(mk(Kind::Other, self.pos)); }
        let tag = ASCII_TOK[(b - 0x20) as usize];
        if tag < TAG_TWO { return Ok(mk(KINDS[tag as usize], self.pos)); }
        if tag < TAG_STR {
            if b == b'/' && self.can_regex { return self.regex(start, line, col, text); }
            let (c1, k1, c2, k2, def) = TWO_OPS[(tag - TAG_TWO) as usize];
            let k = if self.eat(c1) { k1 } else if c2 != 0 && self.eat(c2) { k2 } else { def };
            return Ok(mk(k, self.pos));
        }
        match tag {
            TAG_STR => self.string(start, line, col, text),
            TAG_IDENT => Ok(mk(self.ident(start), self.pos)),
            TAG_DIGIT => { self.number(); Ok(mk(Kind::Number, self.pos)) }
            TAG_DOT if matches!(self.peek(), Some(d) if d.is_ascii_digit()) => { self.number(); Ok(mk(Kind::Number, self.pos)) }
            _ => Ok(mk(Kind::Other, self.pos)),
        }
    }
    /// Scans the rest of a decimal number after its first digit or dot.
    #[inline(never)]
    fn number(&mut self) {
        while matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
            self.bump();
        }
        if self.peek() == Some(b'.') {
            self.bump();
            while matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
                self.bump();
            }
        }
        self.exponent();
    }
    /// Consumes an optional `e`/`E` exponent (including malformed `1e`, `1e+`, `1E-`).
    fn exponent(&mut self) {
        if !matches!(self.peek(), Some(b'e' | b'E')) {
            return;
        }
        self.bump();
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.bump();
        }
        while matches!(self.peek(), Some(b) if b.is_ascii_digit()) {
            self.bump();
        }
    }
    /// Reads a regex literal after the opening `/`, stopping at unescaped `/` or LF/EOF.
    #[inline(never)]
    fn regex(&mut self, start: usize, line: u32, col: u32, out: &mut KBytes) -> Result<Token, MemError> {
        out.clear();
        loop {
            match self.peek() {
                None | Some(b'\n') => break,
                Some(b'/') => { self.bump(); break; }
                Some(b'\\') => {
                    self.bump();
                    match self.peek() {
                        None | Some(b'\n') => { out.try_push(b'\\')?; break; }
                        Some(nb) => {
                            self.bump();
                            if nb == b'/' {
                                out.try_push(b'/')?;
                            } else {
                                out.try_push(b'\\')?;
                                out.try_push(nb)?;
                            }
                        }
                    }
                }
                Some(_) => {
                    if let Some(b) = self.bump() {
                        out.try_push(b)?;
                    }
                }
            }
        }
        Ok(Token { kind: Kind::Regex, line, col, span: (start, self.pos) })
    }
    /// Reads a string token after the opening quote; decoding lands in `escape`.
    #[inline(never)]
    fn string(&mut self, start: usize, line: u32, col: u32, out: &mut KBytes) -> Result<Token, MemError> {
        out.clear();
        loop {
            match self.bump() {
                None | Some(b'"') => break,
                Some(b'\\') => self.escape(out)?,
                Some(b) => out.try_push(b)?,
            }
        }
        Ok(Token { kind: Kind::Str, line, col, span: (start, self.pos) })
    }
    /// Decodes one escape after the backslash (section 5.2): named controls,
    /// up to three octal digits, up to two hex digits; an unknown escape drops
    /// the backslash. Values are Unicode scalars encoded as UTF-8.
    fn escape(&mut self, out: &mut KBytes) -> Result<(), MemError> {
        let Some(b) = self.bump() else { return Ok(()) };
        for pair in b"a\x07b\x08f\x0cn\nr\rt\tv\x0b\\\\\"\"".chunks_exact(2) {
            if pair[0] == b { return push_cp_utf8(out, u32::from(pair[1])); }
        }
        if b == b'x' {
            return self.hex_escape(out);
        }
        if (b'0'..=b'7').contains(&b) {
            let mut v = u32::from(b - b'0');
            for _ in 0..2 {
                let Some(d @ b'0'..=b'7') = self.peek() else { break };
                self.bump();
                v = v * 8 + u32::from(d - b'0');
            }
            return push_cp_utf8(out, v);
        }
        out.try_push(b)
    }
    fn hex_escape(&mut self, out: &mut KBytes) -> Result<(), MemError> {
        // One or two hex digits; with none the backslash drops and `x` stays literal.
        let (mut v, mut n) = (0u32, 0u8);
        while n < 2 {
            let d = match self.peek() {
                Some(b @ b'0'..=b'9') => b - b'0',
                Some(b @ b'a'..=b'f') => b - b'a' + 10,
                Some(b @ b'A'..=b'F') => b - b'A' + 10,
                _ => break,
            };
            self.bump();
            v = v * 16 + u32::from(d);
            n += 1;
        }
        if n == 0 { out.try_push(b'x') } else { push_cp_utf8(out, v) }
    }
}
