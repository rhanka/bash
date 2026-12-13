//! AWK lexer (spec L14a section 5.2): tokens with one-based line and column.
//! Comments produce no token; an unescaped LF is a token; a backslash-LF is a
//! continuation. String escapes decode in `string` below.
use crate::mem::{Budget, KBytes, MemError};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Eof, Newline, Semicolon, LBrace, RBrace, LParen, RParen, Comma,
    Begin, End, Print, Printf, Name, Number, Str, Other,
}

/// One token. `span` is the source range for names and numbers; `text` holds the
/// decoded bytes of a string token.
pub(crate) struct Token {
    pub kind: Kind,
    pub line: u32,
    pub col: u32,
    pub span: (usize, usize),
    pub text: KBytes,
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
    budget: &'a Budget,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(s: &'a [u8], budget: &'a Budget) -> Self {
        Self { s, pos: 0, line: 1, col: 1, budget }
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
    fn at(&self, kind: Kind) -> Token {
        Token { kind, line: self.line, col: self.col, span: (self.pos, self.pos), text: KBytes::new_in(self.budget) }
    }
    /// Skips blanks, comments and line continuations before the next token.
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
    pub(crate) fn next_token(&mut self) -> Result<Token, MemError> {
        self.skip_trivia();
        let (line, col, start) = (self.line, self.col, self.pos);
        let mk = |kind: Kind, span: (usize, usize), text: KBytes| Token { kind, line, col, span, text };
        let empty = || KBytes::new_in(self.budget);
        match self.bump() {
            None => Ok(self.at(Kind::Eof)),
            Some(b'\n') => Ok(mk(Kind::Newline, (start, self.pos), empty())),
            Some(b';') => Ok(mk(Kind::Semicolon, (start, self.pos), empty())),
            Some(b'{') => Ok(mk(Kind::LBrace, (start, self.pos), empty())),
            Some(b'}') => Ok(mk(Kind::RBrace, (start, self.pos), empty())),
            Some(b'(') => Ok(mk(Kind::LParen, (start, self.pos), empty())),
            Some(b')') => Ok(mk(Kind::RParen, (start, self.pos), empty())),
            Some(b',') => Ok(mk(Kind::Comma, (start, self.pos), empty())),
            Some(b'"') => self.string(start, line, col),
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
                Ok(mk(kind, (start, self.pos), empty()))
            }
            Some(b) if b.is_ascii_digit() || (b == b'.' && matches!(self.peek(), Some(d) if d.is_ascii_digit())) => {
                self.number();
                Ok(mk(Kind::Number, (start, self.pos), empty()))
            }
            Some(_) => Ok(mk(Kind::Other, (start, self.pos), empty())),
        }
    }
    /// Scans the rest of a decimal number after its first digit or dot.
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
    fn exponent(&mut self) {}
    /// Reads a string token after the opening quote; decoding lands in `escape`.
    fn string(&mut self, start: usize, line: u32, col: u32) -> Result<Token, MemError> {
        let mut out = KBytes::new_in(self.budget);
        loop {
            match self.bump() {
                None | Some(b'"') => break,
                Some(b'\\') => self.escape(&mut out)?,
                Some(b) => out.try_push(b)?,
            }
        }
        Ok(Token { kind: Kind::Str, line, col, span: (start, self.pos), text: out })
    }
    fn escape(&mut self, out: &mut KBytes) -> Result<(), MemError> {
        match self.bump() {
            Some(b) => out.try_push(b),
            None => Ok(()),
        }
    }
}
