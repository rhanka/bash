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

