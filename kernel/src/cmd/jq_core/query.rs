//! Query lexing and parsing (L15a-1 §5.3): a byte lexer with UTF-16 positions and a flat node arena
//! parsed through an explicit stack, so no filter depth reaches the Rust stack.
use super::json::build;
use super::value::{TextId, Value, Values};
use super::{Meter, QueryFail};
use crate::mem::KVec;

/// A node of the flat arena (§4.2); a selector carries its own base, so one source node is one entry.
#[derive(Clone, Copy)]
pub(crate) enum Node {
    Identity,
    Recurse,
    Literal(Value),
    Field { base: u32, name: TextId },
    Iterate { base: u32 },
}

/// A parsed filter: the arena and its root, node 0 being the implicit input (`.`).
pub(crate) struct Program {
    pub(crate) nodes: KVec<Node>,
    pub(crate) root: u32,
}

/// No node and no bound; `u32::MAX` is past the arena the meter already bounds.
pub(crate) const NONE: u32 = u32::MAX;

/// The token kinds, in the order `Tok::name` spells them for the diagnostics.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tok {
    Eof,
    Dot,
    Recurse,
    Open,
    Close,
    Bracket,
    BracketEnd,
    Colon,
    Comma,
    Pipe,
    Number,
    Text,
    Ident,
    Op,
}

impl Tok {
    fn name(self) -> &'static [u8] {
        const NAMES: [&[u8]; 14] = [
            b"EOF", b"DOT", b"RECURSE", b"LPAREN", b"RPAREN", b"LBRACKET", b"RBRACKET", b"COLON",
            b"COMMA", b"PIPE", b"NUMBER", b"STRING", b"IDENT", b"OP",
        ];
        NAMES.get(self as usize).copied().unwrap_or(b"EOF")
    }

    /// Whether the token starts a term (§5.3).
    fn starts_term(self) -> bool {
        matches!(self, Tok::Dot | Tok::Recurse | Tok::Open | Tok::Number | Tok::Text | Tok::Ident)
    }

    /// The closer a group opened with this token needs.
    fn closer(self) -> &'static [u8] {
        if self == Tok::Open { b")" } else { b"]" }
    }
}

/// One lexed token: its kind, its start in UTF-16 units, whether nothing separates it from the token
/// before (which makes `.name` a field and `. name` a call), and its payload.
#[derive(Clone, Copy)]
struct Token {
    kind: Tok,
    at: usize,
    adjacent: bool,
    num: f64,
    text: TextId,
}

impl Token {
    fn eof() -> Token {
        Token { kind: Tok::Eof, at: 0, adjacent: false, num: 0.0, text: TextId(NONE) }
    }
}

/// The byte cursor of the filter source, with the UTF-16 position bookkeeping of §5.3.
struct Lexer<'a> {
    src: &'a [u8],
    at: usize,
    unit: usize,
    gap: bool,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a [u8]) -> Lexer<'a> {
        Lexer { src, at: 0, unit: 0, gap: true }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.at).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<u8> {
        self.src.get(self.at.saturating_add(ahead)).copied()
    }

    /// Steps over one scalar, counting its UTF-16 units.
    fn step(&mut self) {
        let len = match self.peek() {
            Some(0xC0..=0xDF) => 2,
            Some(0xE0..=0xEF) => 3,
            Some(0xF0..=0xF7) => 4,
            _ => 1,
        };
        self.at = self.at.saturating_add(len);
        self.unit = self.unit.saturating_add(if len == 4 { 2 } else { 1 });
    }

    /// Skips the spaces, tabs, newlines and `#` comments §5.3 ignores.
    fn skip(&mut self) {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\n' | b'\r') => {
                    self.gap = true;
                    self.step();
                }
                Some(b'#') => {
                    self.gap = true;
                    while !matches!(self.peek(), None | Some(b'\n')) {
                        self.step();
                    }
                }
                _ => return,
            }
        }
    }

    /// One punctuation token, or the kind the byte spells.
    fn punct(&mut self, b: u8) -> Option<Tok> {
        let kind = match b {
            b'.' if self.peek_at(1) == Some(b'.') => {
                self.step();
                self.step();
                return Some(Tok::Recurse);
            }
            b'.' => Tok::Dot,
            b'(' => Tok::Open,
            b')' => Tok::Close,
            b'[' => Tok::Bracket,
            b']' => Tok::BracketEnd,
            b':' => Tok::Colon,
            b',' => Tok::Comma,
            b'|' => Tok::Pipe,
            _ if b"+-*/%=<>!&".contains(&b) => Tok::Op,
            _ => return None,
        };
        self.step();
        Some(kind)
    }

    /// A bare name, interned as the text a literal or a call would carry.
    fn ident(&mut self, values: &mut Values) -> Result<TextId, QueryFail> {
        let start = self.at;
        let mut units = 0;
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
            self.step();
            units += 1;
        }
        Ok(values.try_text(self.src.get(start..self.at).unwrap_or(&[]), units)?)
    }

    /// The digits §5.3 accepts: leading zeroes, a trailing dot and a malformed exponent tail, which the
    /// strict parser reads as no number and so renders `null`.
    fn number(&mut self) -> f64 {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.step();
        }
        if self.peek() == Some(b'.') {
            self.step();
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.step();
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.step();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.step();
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.step();
            }
        }
        crate::num::parse_f64_strict(self.src.get(start..self.at).unwrap_or(&[])).unwrap_or(f64::NAN)
    }
}
