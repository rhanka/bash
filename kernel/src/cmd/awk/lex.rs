//! AWK lexer (spec L14a section 5.2): tokens with one-based line and column.
//! Comments produce no token; an unescaped LF is a token; a backslash-LF is a
//! continuation. String escapes decode in `string` below.
use super::super::support::push_cp_utf8;
use crate::mem::{KBytes, MemError};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Kind {
    Eof = 0, RParen, RBracket, Begin, End, Name, Number, Str, Regex, Other, Inc, Dec,
    Newline, Semicolon, LBrace, RBrace, LParen, LBracket, Comma, Print, Printf, Dollar, Question, Colon, Not,
    Assign, PlusEq, MinusEq, StarEq, SlashEq, PercentEq, CaretEq,
    Caret, StarStar, Star, Slash, Percent, Plus, Minus, Lt, Le, Eq, Ne, Ge, Gt, Match, NotMatch, And, Or,
}

const KINDS: [Kind; 49] = [
    Kind::Eof, Kind::RParen, Kind::RBracket, Kind::Begin, Kind::End, Kind::Name, Kind::Number, Kind::Str, Kind::Regex, Kind::Other, Kind::Inc, Kind::Dec,
    Kind::Newline, Kind::Semicolon, Kind::LBrace, Kind::RBrace, Kind::LParen, Kind::LBracket, Kind::Comma, Kind::Print, Kind::Printf, Kind::Dollar, Kind::Question, Kind::Colon, Kind::Not,
    Kind::Assign, Kind::PlusEq, Kind::MinusEq, Kind::StarEq, Kind::SlashEq, Kind::PercentEq, Kind::CaretEq,
    Kind::Caret, Kind::StarStar, Kind::Star, Kind::Slash, Kind::Percent, Kind::Plus, Kind::Minus, Kind::Lt, Kind::Le, Kind::Eq, Kind::Ne, Kind::Ge, Kind::Gt, Kind::Match, Kind::NotMatch, Kind::And, Kind::Or,
];

pub(crate) fn kind_from_u8(v: u8) -> Kind { KINDS[v as usize] }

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
    fn raw_token(&mut self, text: &mut KBytes) -> Result<Token, MemError> {
        self.skip_trivia();
        let (line, col, start) = (self.line, self.col, self.pos);
        let mk = |kind: Kind, span: (usize, usize)| Token { kind, line, col, span };
        match self.bump() {
            None => Ok(self.at(Kind::Eof)),
            Some(b'\n') => Ok(mk(Kind::Newline, (start, self.pos))),
            Some(b';') => Ok(mk(Kind::Semicolon, (start, self.pos))),
            Some(b'{') => Ok(mk(Kind::LBrace, (start, self.pos))),
            Some(b'}') => Ok(mk(Kind::RBrace, (start, self.pos))),
            Some(b'(') => Ok(mk(Kind::LParen, (start, self.pos))),
            Some(b')') => Ok(mk(Kind::RParen, (start, self.pos))),
            Some(b'[') => Ok(mk(Kind::LBracket, (start, self.pos))),
            Some(b']') => Ok(mk(Kind::RBracket, (start, self.pos))),
            Some(b',') => Ok(mk(Kind::Comma, (start, self.pos))),
            Some(b'?') => Ok(mk(Kind::Question, (start, self.pos))),
            Some(b':') => Ok(mk(Kind::Colon, (start, self.pos))),
            Some(b'$') => Ok(mk(Kind::Dollar, (start, self.pos))),
            Some(b'~') => Ok(mk(Kind::Match, (start, self.pos))),
            Some(b'+') => Ok(mk(if self.eat(b'+') { Kind::Inc } else if self.eat(b'=') { Kind::PlusEq } else { Kind::Plus }, (start, self.pos))),
            Some(b'-') => Ok(mk(if self.eat(b'-') { Kind::Dec } else if self.eat(b'=') { Kind::MinusEq } else { Kind::Minus }, (start, self.pos))),
            Some(b'*') => Ok(mk(if self.eat(b'*') { Kind::StarStar } else if self.eat(b'=') { Kind::StarEq } else { Kind::Star }, (start, self.pos))),
            Some(b'/') if self.can_regex => self.regex(start, line, col, text),
            Some(b'/') => Ok(mk(if self.eat(b'=') { Kind::SlashEq } else { Kind::Slash }, (start, self.pos))),
            Some(b'%') => Ok(mk(if self.eat(b'=') { Kind::PercentEq } else { Kind::Percent }, (start, self.pos))),
            Some(b'^') => Ok(mk(if self.eat(b'=') { Kind::CaretEq } else { Kind::Caret }, (start, self.pos))),
            Some(b'=') => Ok(mk(if self.eat(b'=') { Kind::Eq } else { Kind::Assign }, (start, self.pos))),
            Some(b'!') => Ok(mk(if self.eat(b'=') { Kind::Ne } else if self.eat(b'~') { Kind::NotMatch } else { Kind::Not }, (start, self.pos))),
            Some(b'<') => Ok(mk(if self.eat(b'=') { Kind::Le } else { Kind::Lt }, (start, self.pos))),
            Some(b'>') => Ok(mk(if self.eat(b'=') { Kind::Ge } else { Kind::Gt }, (start, self.pos))),
            Some(b'&') => Ok(mk(if self.eat(b'&') { Kind::And } else { Kind::Other }, (start, self.pos))),
            Some(b'|') => Ok(mk(if self.eat(b'|') { Kind::Or } else { Kind::Other }, (start, self.pos))),
            Some(b'"') => self.string(start, line, col, text),
            Some(b) if b.is_ascii_alphabetic() || b == b'_' => {
                while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
                    self.bump();
                }
                let kind = match &self.s[start..self.pos] {
                    b"BEGIN" => Kind::Begin,
                    b"END" => Kind::End,
                    b"print" => Kind::Print,
                    b"printf" => Kind::Printf,
                    _ => Kind::Name,
                };
                Ok(mk(kind, (start, self.pos)))
            }
            Some(b) if b.is_ascii_digit() || (b == b'.' && matches!(self.peek(), Some(d) if d.is_ascii_digit())) => {
                self.number();
                Ok(mk(Kind::Number, (start, self.pos)))
            }
            Some(_) => Ok(mk(Kind::Other, (start, self.pos))),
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
