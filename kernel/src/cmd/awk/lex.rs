//! AWK lexer (spec L14a section 5.2): tokens with one-based line and column.
//! Comments produce no token; an unescaped LF is a token; a backslash-LF is a
//! continuation. String escapes decode in `string` below.
use crate::mem::{Budget, KBytes, MemError};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Eof, Newline, Semicolon, LBrace, RBrace, LParen, RParen, LBracket, RBracket, Comma,
    Begin, End, Print, Printf, Name, Number, Str, Regex, Other,
    Dollar, Match, NotMatch,
    Plus, Minus, Star, Slash, Percent, Caret, StarStar,
    Inc, Dec, Assign, PlusEq, MinusEq, StarEq, SlashEq, PercentEq, CaretEq,
    Lt, Le, Eq, Ne, Ge, Gt, And, Or, Not, Question, Colon,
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
    can_regex: bool,
    budget: &'a Budget,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(s: &'a [u8], budget: &'a Budget) -> Self {
        Self { s, pos: 0, line: 1, col: 1, can_regex: true, budget }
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
        let tok = self.raw_token()?;
        self.can_regex = matches!(
            tok.kind,
            Kind::Newline | Kind::Semicolon | Kind::LBrace | Kind::RBrace
                | Kind::LParen | Kind::LBracket | Kind::Comma
                | Kind::Print | Kind::Printf | Kind::Dollar | Kind::Question | Kind::Colon
                | Kind::Plus | Kind::Minus | Kind::Star | Kind::Slash | Kind::Percent
                | Kind::Caret | Kind::StarStar | Kind::Assign | Kind::PlusEq | Kind::MinusEq
                | Kind::StarEq | Kind::SlashEq | Kind::PercentEq | Kind::CaretEq
                | Kind::Lt | Kind::Le | Kind::Eq | Kind::Ne | Kind::Ge | Kind::Gt
                | Kind::And | Kind::Or | Kind::Not | Kind::Match | Kind::NotMatch
        );
        Ok(tok)
    }
    fn raw_token(&mut self) -> Result<Token, MemError> {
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
            Some(b'[') => Ok(mk(Kind::LBracket, (start, self.pos), empty())),
            Some(b']') => Ok(mk(Kind::RBracket, (start, self.pos), empty())),
            Some(b',') => Ok(mk(Kind::Comma, (start, self.pos), empty())),
            Some(b'?') => Ok(mk(Kind::Question, (start, self.pos), empty())),
            Some(b':') => Ok(mk(Kind::Colon, (start, self.pos), empty())),
            Some(b'$') => Ok(mk(Kind::Dollar, (start, self.pos), empty())),
            Some(b'~') => Ok(mk(Kind::Match, (start, self.pos), empty())),
            Some(b'+') => Ok(mk(if self.eat(b'+') { Kind::Inc } else if self.eat(b'=') { Kind::PlusEq } else { Kind::Plus }, (start, self.pos), empty())),
            Some(b'-') => Ok(mk(if self.eat(b'-') { Kind::Dec } else if self.eat(b'=') { Kind::MinusEq } else { Kind::Minus }, (start, self.pos), empty())),
            Some(b'*') => Ok(mk(if self.eat(b'*') { Kind::StarStar } else if self.eat(b'=') { Kind::StarEq } else { Kind::Star }, (start, self.pos), empty())),
            Some(b'/') if self.can_regex => self.regex(start, line, col),
            Some(b'/') => Ok(mk(if self.eat(b'=') { Kind::SlashEq } else { Kind::Slash }, (start, self.pos), empty())),
            Some(b'%') => Ok(mk(if self.eat(b'=') { Kind::PercentEq } else { Kind::Percent }, (start, self.pos), empty())),
            Some(b'^') => Ok(mk(if self.eat(b'=') { Kind::CaretEq } else { Kind::Caret }, (start, self.pos), empty())),
            Some(b'=') => Ok(mk(if self.eat(b'=') { Kind::Eq } else { Kind::Assign }, (start, self.pos), empty())),
            Some(b'!') => Ok(mk(if self.eat(b'=') { Kind::Ne } else if self.eat(b'~') { Kind::NotMatch } else { Kind::Not }, (start, self.pos), empty())),
            Some(b'<') => Ok(mk(if self.eat(b'=') { Kind::Le } else { Kind::Lt }, (start, self.pos), empty())),
            Some(b'>') => Ok(mk(if self.eat(b'=') { Kind::Ge } else { Kind::Gt }, (start, self.pos), empty())),
            Some(b'&') => Ok(mk(if self.eat(b'&') { Kind::And } else { Kind::Other }, (start, self.pos), empty())),
            Some(b'|') => Ok(mk(if self.eat(b'|') { Kind::Or } else { Kind::Other }, (start, self.pos), empty())),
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
    fn regex(&mut self, start: usize, line: u32, col: u32) -> Result<Token, MemError> {
        let mut out = KBytes::new_in(self.budget);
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
        Ok(Token { kind: Kind::Regex, line, col, span: (start, self.pos), text: out })
    }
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
    /// Decodes one escape after the backslash (section 5.2): named controls,
    /// up to three octal digits, up to two hex digits; an unknown escape drops
    /// the backslash. Values are Unicode scalars encoded as UTF-8.
    fn escape(&mut self, out: &mut KBytes) -> Result<(), MemError> {
        let Some(b) = self.bump() else { return Ok(()) };
        let simple = match b {
            b'a' => Some(7u32), b'b' => Some(8), b'f' => Some(12), b'n' => Some(10),
            b'r' => Some(13), b't' => Some(9), b'v' => Some(11), b'\\' => Some(92), b'"' => Some(34),
            _ => None,
        };
        if let Some(v) = simple {
            return push_cp(out, v);
        }
        if b == b'x' {
            return self.hex_escape(out);
        }
        if (b'0'..=b'7').contains(&b) {
            let mut v = u32::from(b - b'0');
            for _ in 0..2 {
                match self.peek() {
                    Some(d @ b'0'..=b'7') => {
                        self.bump();
                        v = v * 8 + u32::from(d - b'0');
                    }
                    _ => break,
                }
            }
            return push_cp(out, v);
        }
        out.try_push(b)
    }
    fn hex_escape(&mut self, out: &mut KBytes) -> Result<(), MemError> {
        // One or two hex digits; with none the backslash drops and `x` stays literal.
        let mut v: u32 = 0;
        let mut n = 0;
        while n < 2 {
            let d = match self.peek() {
                Some(b'0'..=b'9') => u32::from(self.bump().unwrap_or(b'0') - b'0'),
                Some(b'a'..=b'f') => u32::from(self.bump().unwrap_or(b'a') - b'a' + 10),
                Some(b'A'..=b'F') => u32::from(self.bump().unwrap_or(b'A') - b'A' + 10),
                _ => break,
            };
            v = v * 16 + d;
            n += 1;
        }
        if n == 0 {
            out.try_push(b'x')
        } else {
            push_cp(out, v)
        }
    }
}

fn push_cp(out: &mut KBytes, v: u32) -> Result<(), MemError> {
    let mut buf = [0u8; 4];
    let ch = char::from_u32(v).unwrap_or('\u{fffd}');
    out.try_extend_from_slice(ch.encode_utf8(&mut buf).as_bytes())
}
