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
    Empty,
    Literal(Value),
    Field { base: u32, name: TextId },
    Index { base: u32, index: u32 },
    Slice { base: u32, start: u32, end: u32 },
    Iterate { base: u32 },
    Comma { left: u32, right: u32 },
    Pipe { left: u32, right: u32 },
    /// A builder; `NONE` is the empty array.
    Array { inner: u32 },
    /// A builder over the `len` entries from `first` of `Program::entries` (§5.4).
    Object { first: u32, len: u32 },
    /// Every result of `inner` concatenated with no separator (`\(…)`).
    Join { inner: u32 },
    /// Two single-result concatenands in order.
    Cat { left: u32, right: u32 },
    /// A sign before a term (§5.4).
    Neg { base: u32 },
    /// Two operand streams, one value per pair (§5.3).
    Binary { op: Op, left: u32, right: u32 },
    Group(u32),
    Update { op: Update, left: u32, right: u32 },
    Call { name: TextId, args: Option<Args> },
    Def { name: TextId, params: Args, body: u32, rest: u32 },
    /// `not`, the negation of the truth of its input: a bare term that takes no argument (§5.4).
    Not,
    Label { name: TextId, body: u32 },
    Break(TextId),
    Variable(TextId),
    Pattern { object: bool, first: u32 },
    Choice { left: u32, right: u32 },
    Capture { name: TextId, nested: u32 },
    Bind { source: u32, pattern: u32, body: u32, fold: Option<Fold> },
    /// One branch per condition result; `NONE` as `alt` answers the input itself (§5.4).
    If { cond: u32, then: u32, alt: u32 },
    /// A body and the handler its failure runs; `NONE` as `handler` swallows the failure (§5.5).
    Try { body: u32, handler: u32 },
    /// One `then` or `elif` section while its `if` is still open; the parser folds the chain (§5.4).
    Branch { cond: u32, then: u32, prior: u32 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Update {
    Assign,
    Modify,
    Compound(Op),
}

/// A fold runs the binding body on its accumulator. A missing extract
/// emits that accumulator for foreach and only the final value for reduce.
#[derive(Clone, Copy)]
pub(crate) struct Fold {
    pub init: u32,
    pub each: bool,
    pub extract: u32,
}

/// The binary operators of the ladder (§5.3): `//` binds loosest, then `or`, then `and`, then one
/// comparison, then `+` and `-`, then `*`, `/` and `%`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Alt,
    And,
    Or,
}

impl Op {
    /// Whether this is one of the six comparisons, which the grammar allows once per level (§5.3).
    fn comparison(self) -> bool {
        matches!(self, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge)
    }

    /// The binding power of the operator, tighter as the number grows (§5.3).
    fn bp(self) -> u8 {
        if self.comparison() {
            return 4;
        }
        match self {
            Op::Alt => 1,
            Op::Or => 2,
            Op::And => 3,
            Op::Add | Op::Sub => 5,
            _ => 6,
        }
    }
}

/// One object entry: the filter that gives its key and the one that gives its value (§5.4).
#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub(crate) key: u32,
    pub(crate) value: u32,
    /// Previous builder entry or next pattern slot, NONE at the end of the chain.
    pub(crate) link: u32,
}

/// Indices into the entry arena. Actual arguments run forwards in source order.
#[derive(Clone, Copy)]
pub(crate) struct Args {
    pub first: u32,
    pub len: u32,
}

pub(crate) const NO_ARGS: Args = Args { first: NONE, len: 0 };

/// A parsed filter: the node arena, the object entries and the root, node 0 being the implicit input.
pub(crate) struct Program {
    pub(crate) nodes: KVec<Node>,
    pub(crate) entries: KVec<Entry>,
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
    Brace,
    BraceEnd,
    Colon,
    Comma,
    Pipe,
    Number,
    Text,
    Ident,
    Neg,
    Plus,
    Star,
    Slash,
    Percent,
    /// One of the six comparisons of the single comparison level (§5.3).
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// `//`, the alternative operator (§5.4).
    Alt,
    Op,
    /// The keyword operators of the boolean policy, folded by the lexer (§5.4).
    And,
    Or,
    Not,
    /// The conditional keywords, which open and close the one group of §5.4.
    If,
    Then,
    Elif,
    Else,
    End,
    /// `try` and `catch`, and the postfix `?` that keeps the body alone (§5.5).
    Try,
    Catch,
    Question,
    /// The frame an interpolation opens; never a token of the source.
    Interp,
    Label,
    Break,
    As,
    PatternAlt,
    Semi,
    Def,
    Reduce,
    Foreach,
    Assign,
    UpdatePipe,
    UpdateAdd,
    UpdateSub,
    UpdateMul,
    UpdateDiv,
    UpdateMod,
    UpdateAlt,
}

impl Tok {
    fn update(self) -> Option<Update> {
        Some(match self {
            Tok::Assign => Update::Assign,
            Tok::UpdatePipe => Update::Modify,
            Tok::UpdateAdd => Update::Compound(Op::Add),
            Tok::UpdateSub => Update::Compound(Op::Sub),
            Tok::UpdateMul => Update::Compound(Op::Mul),
            Tok::UpdateDiv => Update::Compound(Op::Div),
            Tok::UpdateMod => Update::Compound(Op::Rem),
            Tok::UpdateAlt => Update::Compound(Op::Alt),
            _ => return None,
        })
    }

    fn name(self) -> &'static [u8] {
        const NAMES: [&[u8]; 56] = [
            b"EOF", b"DOT", b"RECURSE", b"LPAREN", b"RPAREN", b"LBRACKET", b"RBRACKET", b"LBRACE",
            b"RBRACE", b"COLON", b"COMMA", b"PIPE", b"NUMBER", b"STRING", b"IDENT", b"MINUS", b"PLUS",
            b"STAR", b"SLASH", b"PERCENT", b"EQ", b"NE", b"LT", b"LE", b"GT", b"GE", b"ALT", b"OP",
            b"AND", b"OR", b"NOT", b"IF", b"THEN", b"ELIF", b"ELSE", b"END",
            b"TRY", b"CATCH", b"QUESTION", b"INTERP", b"LABEL", b"BREAK", b"AS", b"DESTRUCT_ALT", b"SEMICOLON", b"DEF",
            b"REDUCE", b"FOREACH",
            b"ASSIGN", b"UPDATE_PIPE", b"UPDATE_ADD", b"UPDATE_SUB",
            b"UPDATE_MUL", b"UPDATE_DIV", b"UPDATE_MOD", b"UPDATE_ALT",
        ];
        NAMES.get(self as usize).copied().unwrap_or(b"EOF")
    }

    /// Whether the token starts a term (§5.3).
    fn starts_term(self) -> bool {
        matches!(
            self,
            Tok::Dot | Tok::Recurse | Tok::Open | Tok::Bracket | Tok::Brace | Tok::Number | Tok::Text
                | Tok::Ident | Tok::Neg | Tok::Not | Tok::Try | Tok::If | Tok::Label | Tok::Break | Tok::Def | Tok::Reduce | Tok::Foreach
        )
    }

    /// The closer a group opened with this token needs.
    fn closer(self) -> &'static [u8] {
        match self {
            Tok::Open | Tok::Interp => b")",
            Tok::Brace => b"}",
            Tok::If => b"end",
            _ => b"]",
        }
    }
}

/// The tokens that still extend the term a `try` body or handler holds: the selectors and `?` bind
/// tighter than the group, so every other token ends it (§5.3, §5.5).
fn extends_term(kind: Tok) -> bool {
    matches!(kind, Tok::Dot | Tok::Bracket | Tok::Question)
}

/// The kind a bare word spells: one of the keywords of the boolean policy (§5.4), or an identifier.
fn keyword(name: &[u8]) -> Tok {
    match name {
        b"and" => Tok::And,
        b"or" => Tok::Or,
        b"not" => Tok::Not,
        b"if" => Tok::If,
        b"then" => Tok::Then,
        b"elif" => Tok::Elif,
        b"else" => Tok::Else,
        b"end" => Tok::End,
        b"try" => Tok::Try,
        b"catch" => Tok::Catch,
        b"as" => Tok::As,
        b"def" => Tok::Def,
        b"reduce" => Tok::Reduce,
        b"foreach" => Tok::Foreach,
        b"label" => Tok::Label,
        b"break" => Tok::Break,
        _ => Tok::Ident,
    }
}

/// One lexed token: its kind, its start in UTF-16 units from the filter top or from the interpolation
/// content it sits in (§5.3), whether nothing separates it from the token before (which makes `.name` a
/// field and `. name` a call), whether an interpolation follows a string chunk, whether it is the `)`
/// that ends an interpolation, and its payload.
#[derive(Clone, Copy)]
struct Token {
    kind: Tok,
    at: usize,
    adjacent: bool,
    more: bool,
    end: bool,
    num: f64,
    text: TextId,
}

impl Token {
    fn eof() -> Token {
        Token { kind: Tok::Eof, at: 0, adjacent: false, more: false, end: false, num: 0.0, text: TextId(NONE) }
    }
}

/// The byte cursor of the filter source, with the UTF-16 position bookkeeping of §5.3: the `\(` pauses
/// of the open interpolations, the content start of each (positions inside are relative to it), the
/// parenthesis depth that closes them, and whether the next token resumes the paused string.
struct Lexer<'a> {
    src: &'a [u8],
    at: usize,
    unit: usize,
    gap: bool,
    depth: usize,
    pauses: KVec<usize>,
    starts: KVec<usize>,
    resume: bool,
    closed: bool,
    /// The next token sits where an object key or a field name is expected (§5.4).
    name: bool,
    /// The next token directly follows a `.`, where only an adjacent word is a field (§5.3).
    dot: bool,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a [u8], values: &Values) -> Lexer<'a> {
        Lexer {
            src,
            at: 0,
            unit: 0,
            gap: true,
            depth: 0,
            pauses: KVec::new_in(values.budget()),
            starts: KVec::new_in(values.budget()),
            resume: false,
            closed: false,
            name: false,
            dot: false,
        }
    }

    /// The UTF-16 position the tokens of the innermost interpolation count from, 0 at the filter top.
    fn base(&self) -> usize {
        self.starts.as_slice().last().copied().unwrap_or(0)
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.at).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<u8> {
        self.src.get(self.at.saturating_add(ahead)).copied()
    }

    /// The byte width of the scalar that starts with this lead byte.
    fn width(byte: u8) -> usize {
        match byte {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xFF => 4,
            _ => 1,
        }
    }

    /// Steps over one scalar, counting its UTF-16 units.
    fn step(&mut self) {
        let len = Self::width(self.peek().unwrap_or(0));
        self.at = self.at.saturating_add(len);
        self.unit = self.unit.saturating_add(if len == 4 { 2 } else { 1 });
    }

    /// Skips the spaces, tabs, newlines and `#` comments §5.3 ignores.
    fn skip(&mut self) {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\n' | b'\r') => self.step(),
                Some(b'#') => while !matches!(self.peek(), None | Some(b'\n')) { self.step(); },
                _ => return,
            }
            self.gap = true;
        }
    }


    /// One punctuation token, or the kind the byte spells. Parentheses are counted here, because the `)`
    /// that returns to a paused string is the one that closes its interpolation (§5.3).
    fn punct(&mut self, b: u8) -> Option<Tok> {
        if b == b'.' && self.peek_at(1) == Some(b'.') {
            self.step();
            self.step();
            return Some(Tok::Recurse);
        }
        let kind = match b {
            b'.' => Tok::Dot,
            b'(' => {
                self.depth = self.depth.saturating_add(1);
                Tok::Open
            }
            b')' => {
                // The ( of an interpolation was never counted, so its ) counts nothing either.
                if self.pauses.as_slice().last() == Some(&self.depth) {
                    self.pauses.pop();
                    self.starts.pop();
                    self.closed = true;
                    self.resume = true;
                } else {
                    self.depth = self.depth.saturating_sub(1);
                }
                Tok::Close
            }
            b'[' => Tok::Bracket,
            b']' => Tok::BracketEnd,
            b'{' => Tok::Brace,
            b'}' => Tok::BraceEnd,
            b':' => Tok::Colon,
            b';' => Tok::Semi,
            b',' => Tok::Comma,
            b'|' => Tok::Pipe,
            b'-' => Tok::Neg,
            b'+' => Tok::Plus,
            b'*' => Tok::Star,
            // `//` is the alternative operator, so the second byte decides (§5.4).
            b'/' if self.peek_at(1) == Some(b'/') => {
                self.step();
                Tok::Alt
            }
            b'/' => Tok::Slash,
            b'%' => Tok::Percent,
            // The six comparisons spell one or two bytes, and so do the leftovers of later slices.
            b'=' | b'!' | b'<' | b'>' => {
                let pair = self.peek_at(1) == Some(b'=');
                if pair {
                    self.step();
                }
                match (b, pair) {
                    (b'=', true) => Tok::Eq,
                    (b'!', true) => Tok::Ne,
                    (b'<', true) => Tok::Le,
                    (b'>', true) => Tok::Ge,
                    (b'<', false) => Tok::Lt,
                    (b'>', false) => Tok::Gt,
                    (b'=', false) => Tok::Assign,
                    _ => Tok::Op,
                }
            }
            b'?' if self.peek_at(1) == Some(b'/') && self.peek_at(2) == Some(b'/') => {
                self.step();
                self.step();
                Tok::PatternAlt
            }
            b'?' => Tok::Question,
            b'&' => Tok::Op,
            _ => return None,
        };
        self.step();
        if self.peek_at(0) == Some(b'=') {
            let update = match kind {
                Tok::Pipe => Tok::UpdatePipe,
                Tok::Plus => Tok::UpdateAdd,
                Tok::Neg => Tok::UpdateSub,
                Tok::Star => Tok::UpdateMul,
                Tok::Slash => Tok::UpdateDiv,
                Tok::Percent => Tok::UpdateMod,
                Tok::Alt => Tok::UpdateAlt,
                _ => return Some(kind),
            };
            self.step();
            return Some(update);
        }
        Some(kind)
    }

    /// A bare name, interned as the text a literal or a call would carry. A leading `$` belongs to the
    /// name (§5.3), which is what makes `{$x}` a literal key.
    fn ident(&mut self, values: &mut Values, meter: &mut Meter) -> Result<TextId, QueryFail> {
        let start = self.at;
        let mut units = 0;
        if matches!(self.peek(), Some(b'$' | b'@')) {
            self.step();
            units += 1;
        }
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
            self.step();
            units += 1;
        }
        meter.string(u64::from(units))?;
        meter.charge(u64::from(units))?;
        Ok(values.try_text(self.src.get(start..self.at).unwrap_or(&[]), units)?)
    }

    /// The digits §5.3 accepts: leading zeroes, a trailing dot and a malformed exponent tail, which the
    /// strict parser reads as no number and so renders `null`.
    fn number(&mut self) -> f64 {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) { self.step(); }
        if self.peek() == Some(b'.') {
            self.step();
            while matches!(self.peek(), Some(b'0'..=b'9')) { self.step(); }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.step();
            if matches!(self.peek(), Some(b'+' | b'-')) { self.step() }
            while matches!(self.peek(), Some(b'0'..=b'9')) { self.step(); }
        }
        crate::num::parse_f64_strict(self.src.get(start..self.at).unwrap_or(&[])).unwrap_or(f64::NAN)
    }

    /// One chunk of a string literal: §5.3 keeps literal controls, drops the backslash of an
    /// escape it does not spell, and lets EOF end the payload. A \( in a value string pauses the
    /// payload and reports that an interpolation follows; a quoted key keeps it as literal text.
    fn string(&mut self, values: &mut Values, meter: &mut Meter, key: bool) -> Result<(TextId, bool), QueryFail> {
        let mut payload = KVec::new_in(values.budget());
        let mut units = 0u32;
        loop {
            let Some(b) = self.peek() else { break };
            if b == b'"' {
                self.step();
                break;
            }
            if b == b'\\' {
                // A quoted key keeps both bytes of a real \\(; a value string pauses on it.
                if self.peek_at(1) == Some(b'(') && key {
                    self.step();
                    self.step();
                    payload.try_extend_from_slice(b"\\(")?;
                    units = units.saturating_add(2);
                    continue;
                }
                if self.peek_at(1) == Some(b'(') {
                    self.step();
                    self.step();
                    self.pauses.try_push(self.depth)?;
                    self.starts.try_push(self.unit)?;
                    meter.string(u64::from(units))?;
                    return Ok((values.try_text(payload.as_slice(), units)?, true));
                }
                self.step();
                let start = self.at;
                if self.peek().is_none() { break }
                self.step();
                let bytes = self.src.get(start..self.at).unwrap_or(&[]);
                match bytes {
                    [b'n'] => payload.try_push(b'\n')?,
                    [b'r'] => payload.try_push(b'\r')?,
                    [b't'] => payload.try_push(b'\t')?,
                    _ => payload.try_extend_from_slice(bytes)?,
                }
                units = units.saturating_add(if self.at.saturating_sub(start) == 4 { 2 } else { 1 });
                continue;
            }
            let start = self.at;
            self.step();
            payload.try_extend_from_slice(self.src.get(start..self.at).unwrap_or(&[]))?;
            units = units.saturating_add(if self.at.saturating_sub(start) == 4 { 2 } else { 1 });
        }
        meter.string(u64::from(units))?;
        Ok((values.try_text(payload.as_slice(), units)?, false))
    }

    /// `Unexpected character '<unit>' at position P`.
    fn bad_char(&self, values: &Values) -> QueryFail {
        let (at, unit) = (self.at, self.unit.saturating_sub(self.base()));
        let len = Self::width(self.peek().unwrap_or(0));
        let budget = values.budget().clone();
        build(&budget, |p| {
            p.bytes(b"Unexpected character '")?;
            p.bytes(self.src.get(at..at.saturating_add(len)).unwrap_or(&[]))?;
            p.bytes(b"' at position ")?;
            p.number(unit as u64)
        })
    }
    /// The next token, charging the token meter before it is emitted (§7). A paused string continues
    /// where its interpolation stopped, and a `$` starts a name.
    fn next(&mut self, values: &mut Values, meter: &mut Meter) -> Result<Token, QueryFail> {
        let key = core::mem::take(&mut self.name);
        let dot = core::mem::take(&mut self.dot);
        let mut token = Token { at: self.unit.saturating_sub(self.base()), adjacent: !self.gap, ..Token::eof() };
        if self.resume {
            self.resume = false;
            self.gap = false;
            meter.token()?;
            let (text, more) = self.string(values, meter, false)?;
            return Ok(Token { kind: Tok::Text, text, more, ..token });
        }
        self.skip();
        token.at = self.unit.saturating_sub(self.base());
        token.adjacent = !self.gap;
        self.gap = false;
        meter.token()?;
        let Some(b) = self.peek() else { return Ok(token) };
        token.kind = match b {
            b'"' => {
                self.step();
                let (text, more) = self.string(values, meter, key)?;
                token.text = text;
                token.more = more;
                Tok::Text
            }
            b'0'..=b'9' => {
                token.num = self.number();
                Tok::Number
            }
            _ if b.is_ascii_alphabetic() || matches!(b, b'_' | b'$' | b'@') => {
                token.text = self.ident(values, meter)?;
                // A keyword is a keyword unless the word is a bare key or the field an adjacent word
                // spells after a `.` (§5.3).
                if if dot { token.adjacent } else { key } { Tok::Ident } else { keyword(values.text(token.text)) }
            }
            _ => match self.punct(b) {
                Some(kind) => kind,
                None => return Err(self.bad_char(values)),
            },
        };
        token.end = core::mem::take(&mut self.closed);
        Ok(token)
    }
}

/// One binary operator of a level waiting for its right operand: the left one is already in the arena.
#[derive(Clone, Copy)]
struct Pending {
    op: Op,
    left: u32,
}

// Parser phases shared by the binding header and nested pattern frames.
const PATTERN: u8 = 10;
const COMPUTED: u8 = 11;
const FIELD: u8 = 12;

/// One open group of the parser: the value the enclosing level had accumulated (its comma chain, its
/// pipe chain and the string it is building), and, for an index, the base node, the start bound a `:`
/// introduced, and whether it did; for an object, the entry it is collecting; for any of them, the
/// signs its level had read and the floor its operators stay above.
#[derive(Clone, Copy)]
struct Frame {
    open: Tok,
    base: u32,
    start: u32,
    left: u32,
    pipe: u32,
    acc: u32,
    colon: bool,
    signs: u32,
    floor: u32,
    /// The section of an `if` group being parsed: 0 its condition, 1 its `then`, 2 its `else`, and
    /// `elif` tells the condition an `elif` opened, whose missing keyword is worded differently (§5.4).
    phase: u8,
    elif: bool,
    args: Args,
    init: u32,
    update: u32,
}

/// The parser state: one token of lookahead, the arena, the frame stack, the pending operators of the
/// levels and the signs of the level.
pub(crate) struct Parser<'a> {
    paused: Option<(u32, u32, u32, u32)>,
    lex: Lexer<'a>,
    cur: Token,
    nodes: KVec<Node>,
    entries: KVec<Entry>,
    frames: KVec<Frame>,
    ops: KVec<Pending>,
    floor: usize,
    signs: u32,
}

impl<'a> Parser<'a> {
    pub(crate) fn new(src: &'a [u8], values: &Values) -> Result<Parser<'a>, QueryFail> {
        let (mut nodes, frames) = (KVec::new_in(values.budget()), KVec::new_in(values.budget()));
        nodes.try_push(Node::Identity)?;
        let entries = KVec::new_in(values.budget());
        let ops = KVec::new_in(values.budget());
        Ok(Parser { paused: None, lex: Lexer::new(src, values), cur: Token::eof(), nodes, entries, frames, ops, floor: 0, signs: 0 })
    }

    fn node(&mut self, node: Node) -> Result<u32, QueryFail> {
        let id = u32::try_from(self.nodes.len()).unwrap_or(NONE);
        self.nodes.try_push(node)?;
        Ok(id)
    }

    /// A number node, created on demand for an omitted slice bound.
    fn literal(&mut self, num: f64) -> Result<u32, QueryFail> {
        self.node(Node::Literal(Value::Num(num)))
    }

    /// Folds a parsed expression with the comma chain its level accumulated.
    fn comma(&mut self, left: u32, right: u32) -> Result<u32, QueryFail> {
        match left {
            NONE => Ok(right),
            prev => self.node(Node::Comma { left: prev, right }),
        }
    }

    /// Folds a level: its comma chain, then the pipe chain that chain closes (§5.4, pipe weakest).
    fn fold(&mut self, pipe: u32, left: u32, cur: u32) -> Result<u32, QueryFail> {
        let chain = self.comma(left, cur)?;
        match pipe {
            NONE => Ok(chain),
            prev => self.node(Node::Pipe { left: prev, right: chain }),
        }
    }

    fn advance(&mut self, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        self.cur = self.lex.next(values, meter)?;
        Ok(())
    }

    /// The next token, scanned as a quoted key or field name: its `\(` stays literal text (§5.3).
    fn advance_name(&mut self, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        self.lex.name = true;
        self.advance(values, meter)
    }

    /// The next token after a `.`: only an adjacent word names the field, so `. and` still reads the
    /// keyword while `.and` reads a field (§5.3).
    fn advance_field(&mut self, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        self.lex.dot = true;
        self.advance_name(values, meter)
    }

    fn top(&self) -> Option<Frame> {
        self.frames.as_slice().last().copied()
    }

    /// The innermost group when it is an index, which is what makes `]` and `:` its punctuation.
    fn index_top(&self) -> Option<Frame> {
        self.top().filter(|f| f.open == Tok::Bracket && f.base != NONE)
    }

    /// Opens the stop bound of the innermost index with the start node parsed so far.
    fn open_colon(&mut self, start: u32) {
        if let Some(frame) = self.frames.as_mut_slice().last_mut() {
            frame.start = start;
            frame.colon = true;
        }
    }

    /// The innermost group when it is a `try`, which no closing keyword ever ends (§5.5).
    fn try_top(&self) -> Option<Frame> {
        self.top().filter(|f| f.open == Tok::Try)
    }

    /// The innermost group when it is an `if`, whose keywords close one section at a time (§5.4).
    fn if_top(&self) -> Option<Frame> {
        self.top().filter(|f| f.open == Tok::If)
    }

    /// The value one `if` section produced: its level folds its operators, then its comma and pipe
    /// chains, and a keyword that arrives before any value refuses the section (§5.4).
    fn section(
        &mut self,
        ready: bool,
        pipe: u32,
        left: u32,
        cur: u32,
        token: Token,
        values: &Values,
    ) -> Result<u32, QueryFail> {
        if !ready {
            return Err(self.error(token, values));
        }
        let folded = self.reduce(0, cur)?;
        self.fold(pipe, left, folded)
    }

    /// Fills in the `then` of the branch the open `if` frame is collecting (§5.4).
    fn patch(&mut self, done: u32) {
        let Some(frame) = self.top() else { return };
        let Some(node) = self.nodes.as_mut_slice().get_mut(frame.base as usize) else { return };
        if let Node::Branch { then, .. } = node {
            *then = done;
        }
    }

    /// The nested `if` nodes of one group: the newest section is the innermost alternative, and a
    /// group without an `else` keeps `NONE` so a falsey condition answers the input itself (§5.4).
    #[inline(never)]
    fn conditionals(&mut self, mut at: u32, mut alt: u32) -> Result<u32, QueryFail> {
        while at != NONE {
            let Some(Node::Branch { cond, then, prior }) = self.nodes.as_slice().get(at as usize).copied() else {
                break;
            };
            alt = self.node(Node::If { cond, then, alt })?;
            at = prior;
        }
        Ok(alt)
    }

    /// Opens a group: the signs the interrupted level read wait in the frame until it closes, and its
    /// pending operators stay below the floor the group parses at.
    fn push(&mut self, mut frame: Frame, meter: &mut Meter) -> Result<(), QueryFail> {
        meter.parse_depth(self.frames.len() as u64 + 1)?;
        frame.signs = core::mem::take(&mut self.signs);
        frame.floor = u32::try_from(self.floor).unwrap_or(0);
        self.floor = self.ops.len();
        self.frames.try_push(frame)?;
        Ok(())
    }

    fn call_waiting(&self, cur: u32) -> bool {
        matches!(self.nodes.as_slice().get(cur as usize), Some(Node::Call { args: None, .. }))
    }

    // Keep the tail in the open frame so a nested call can interleave its own entries.
    #[inline(never)]
    fn argument(&mut self, mut f: Frame, arg: u32, meter: &mut Meter) -> Result<(), QueryFail> {
        meter.charge(1)?;
        f.args.len = f.args.len.saturating_add(1);
        meter.over(f.args.len.into(), meter.caps.elements, b"query result element", false, "maxQueryElements")?;
        let index = self.entry(NONE, arg, NONE)?;
        if let Some(tail) = self.entries.as_mut_slice().get_mut(f.start as usize) {
            tail.link = index;
        } else {
            f.args.first = index;
        }
        f.start = index;
        if let Some(slot) = self.frames.as_mut_slice().last_mut() { *slot = f }
        Ok(())
    }

    /// The node an index frame closes with: iteration, one index, or a slice whose omitted bound is a
    /// literal (0 for a start, an unbounded stop).
    #[inline(never)]
    fn close_index(&mut self, frame: Frame, end: u32) -> Result<u32, QueryFail> {
        if !frame.colon {
            return match end {
                NONE => self.node(Node::Iterate { base: frame.base }),
                index => self.node(Node::Index { base: frame.base, index }),
            };
        }
        let start = if frame.start == NONE { self.literal(0.0)? } else { frame.start };
        let end = if end == NONE { self.literal(f64::INFINITY)? } else { end };
        self.node(Node::Slice { base: frame.base, start, end })
    }

    /// The name a token spells after a `.`: only an adjacent name or string is a field (§5.3).
    fn name_after(&self, token: Token) -> Option<TextId> {
        match token.kind {
            Tok::Ident | Tok::Text if token.adjacent => Some(token.text),
            _ => None,
        }
    }

    /// `true`, `false` and `null` are the literals; every other bare name is a call (§5.5).
    fn ident_word(&self, values: &Values) -> Option<Value> {
        match values.text(self.cur.text) {
            b"true" => Some(Value::Bool(true)),
            b"false" => Some(Value::Bool(false)),
            b"null" => Some(Value::Null),
            _ => None,
        }
    }

    /// Closes the innermost group: its level folds its operators first, then the frame hands the level
    /// it interrupted back, with the operand stack it had.
    fn pop(&mut self, values: &Values, cur: u32) -> Result<(Frame, u32), QueryFail> {
        let Some(frame) = self.frames.pop() else { return Err(self.error(self.cur, values)) };
        let cur = self.reduce(0, cur)?;
        self.floor = frame.floor as usize;
        self.signs = frame.signs;
        Ok((frame, cur))
    }

    /// Folds the pending operators of the level down to `min`, rightmost pair first (§5.3), so
    /// `1 + 2 * 3` multiplies before it adds and `1 - 2 - 3` subtracts from the left.
    fn reduce(&mut self, min: u8, mut cur: u32) -> Result<u32, QueryFail> {
        while self.ops.len() > self.floor {
            let Some(pending) = self.ops.as_slice().last().copied() else { break };
            if pending.op.bp() < min {
                break;
            }
            self.ops.pop();
            cur = self.node(Node::Binary { op: pending.op, left: pending.left, right: cur })?;
        }
        Ok(cur)
    }

    /// The operator a token spells after a complete term: `-` subtracts there, it does not negate.
    fn op_of(kind: Tok) -> Option<Op> {
        match kind {
            Tok::Plus => Some(Op::Add),
            Tok::Neg => Some(Op::Sub),
            Tok::Star => Some(Op::Mul),
            Tok::Slash => Some(Op::Div),
            Tok::Percent => Some(Op::Rem),
            Tok::Eq => Some(Op::Eq),
            Tok::Ne => Some(Op::Ne),
            Tok::Lt => Some(Op::Lt),
            Tok::Le => Some(Op::Le),
            Tok::Gt => Some(Op::Gt),
            Tok::Ge => Some(Op::Ge),
            Tok::Alt => Some(Op::Alt),
            Tok::And => Some(Op::And),
            Tok::Or => Some(Op::Or),
            _ => None,
        }
    }

    /// Whether the level being parsed already holds a comparison, which the grammar allows once (§5.3).
    fn compared(&self) -> bool {
        self.ops.as_slice().get(self.floor..).is_some_and(|ops| ops.iter().any(|p| p.op.comparison()))
    }

    /// `Unexpected token KIND at position P`.
    fn error(&self, token: Token, values: &Values) -> QueryFail {
        let budget = values.budget().clone();
        build(&budget, |p| {
            p.bytes(b"Unexpected token ")?;
            p.bytes(token.kind.name())?;
            p.bytes(b" at position ")?;
            p.number(token.at as u64)
        })
    }

    /// `Expected '<symbol>' at position P, got KIND`, or the plain unexpected form at the filter top
    /// and inside an interpolation, whose `)` is an EOF rather than a closer (§5.3). An `if` group
    /// wants the keyword of its section: `then` while a condition is open, and `end` in a branch (§5.4).
    fn expected(&self, token: Token, values: &Values) -> QueryFail {
        let Some(frame) = self.top().filter(|frame| frame.open != Tok::Interp) else {
            return self.error(token, values);
        };
        if frame.open == Tok::Def {
            return if frame.phase == 3 {
                self.diagnostic(values, b"Expected ';' after function body", true)
            } else {
                self.error(token, values)
            };
        }
        if frame.open == Tok::Open && frame.phase == 1 {
            return self.diagnostic(values, b"Expected ')' after computed key", true);
        }
        let (symbol, note): (&[u8], &[u8]) = if frame.open == Tok::If && frame.phase == 0 {
            (b"then", if frame.elif { b" after elif" } else { b"" })
        } else {
            (frame.open.closer(), b"")
        };
        let budget = values.budget().clone();
        build(&budget, |p| {
            p.bytes(b"Expected '")?;
            p.bytes(symbol)?;
            p.bytes(b"'")?;
            p.bytes(note)?;
            p.bytes(b" at position ")?;
            p.number(token.at as u64)?;
            p.bytes(b", got ")?;
            p.bytes(token.kind.name())
        })
    }
    /// One group frame: the level it interrupts is saved to be restored on close (§5.3).
    #[inline(never)]
    fn frame(open: Tok, base: u32, start: u32, level: (u32, u32, u32)) -> Frame {
        let (left, pipe, acc) = level;
        Frame { open, base, start, left, pipe, acc, colon: false, signs: 0, floor: 0, phase: 0, elif: false, args: NO_ARGS, init: NONE, update: NONE }
    }

    /// Whether the innermost frame is an object entry that still wants its key (§5.4).
    fn key_state(&self) -> bool {
        self.top().is_some_and(|f| f.open == Tok::Brace && !f.colon)
    }

    /// Records one object entry and returns its index; the frame links the entries of one object.
    fn entry(&mut self, key: u32, value: u32, prior: u32) -> Result<u32, QueryFail> {
        let at = u32::try_from(self.entries.len()).unwrap_or(NONE);
        self.entries.try_push(Entry { key, value, link: prior })?;
        Ok(at)
    }

    /// The entries of one builder as a contiguous block in source order (§5.4): the frame links them
    /// backwards, so the block the node names is appended and reversed here.
    fn block(&mut self, last: u32) -> Result<(u32, u32), QueryFail> {
        let first = u32::try_from(self.entries.len()).unwrap_or(NONE);
        let mut at = last;
        while at != NONE {
            let Some(entry) = self.entries.as_slice().get(at as usize).copied() else { break };
            self.entries.try_push(entry)?;
            at = entry.link;
        }
        let len = u32::try_from(self.entries.len()).unwrap_or(NONE).saturating_sub(first);
        let block = self.entries.as_mut_slice().get_mut(first as usize..).unwrap_or_default();
        block.reverse();
        Ok((first, len))
    }

    /// Appends a concatenand to an interpolation, left to right (§5.3).
    fn cat(&mut self, left: u32, right: u32) -> Result<u32, QueryFail> {
        match left {
            NONE => Ok(right),
            prev => self.node(Node::Cat { left: prev, right }),
        }
    }

    /// The concatenation of every result of the level an interpolation closes (§5.3).
    fn join(&mut self, pipe: u32, left: u32, cur: u32) -> Result<u32, QueryFail> {
        let inner = self.fold(pipe, left, cur)?;
        self.node(Node::Join { inner })
    }

    /// A bare name: the literal key of an object entry, a literal, or a call, which `empty` is too
    /// (§5.3, §5.5).
    #[inline(never)]
    fn name_term(&mut self, token: Token, values: &Values) -> Result<u32, QueryFail> {
        if self.key_state() {
            if let Some(frame) = self.frames.as_mut_slice().last_mut() {
                frame.base = token.text.0;
            }
            return self.node(Node::Literal(Value::Text(token.text)));
        }
        if values.text(token.text).starts_with(b"$") {
            return self.node(Node::Variable(token.text));
        }
        match self.ident_word(values) {
            Some(value) => self.node(Node::Literal(value)),
            // Any other word is a call: the library resolves it, or the evaluation reports the name.
            None => self.node(Node::Call { name: token.text, args: None }),
        }
    }

    /// Completes the entry an object frame collects: its key and value, or the field a shorthand
    /// entry reads from its bare key (§5.4). Returns the entry that ends the frame's chain.
    #[inline(never)]
    fn complete(&mut self, frame: Frame, level: (u32, u32, u32), values: &Values) -> Result<u32, QueryFail> {
        let (pipe, left, cur) = level;
        if frame.colon {
            let value = self.fold(pipe, left, cur)?;
            return self.entry(frame.base, value, frame.start);
        }
        let key = self.fold(pipe, left, cur)?;
        let value = self.shorthand(frame.base, values)?;
        self.entry(key, value, frame.start)
    }

    /// The value a shorthand entry reads: the field its bare key names (§5.4).
    fn shorthand(&mut self, name: u32, values: &Values) -> Result<u32, QueryFail> {
        match name {
            NONE => Err(self.expected_colon(self.cur, values)),
            name => self.node(Node::Field { base: 0, name: TextId(name) }),
        }
    }

    /// `Expected ':' at position P, got KIND`: a shorthand entry takes a bare name only (§5.4).
    fn expected_colon(&self, token: Token, values: &Values) -> QueryFail {
        let budget = values.budget().clone();
        build(&budget, |p| {
            p.bytes(b"Expected ':' at position ")?;
            p.number(token.at as u64)?;
            p.bytes(b", got ")?;
            p.bytes(token.kind.name())
        })
    }

    /// `Expected object key at position P` (§5.4).
    fn expected_key(&self, token: Token, values: &Values) -> QueryFail {
        let budget = values.budget().clone();
        build(&budget, |p| {
            p.bytes(b"Expected object key at position ")?;
            p.number(token.at as u64)
        })
    }

    fn diagnostic(&self, values: &Values, message: &[u8], got: bool) -> QueryFail {
        build(values.budget(), |p| {
            p.bytes(message)?;
            p.bytes(b" at position ")?;
            p.number(self.cur.at as u64)?;
            if got {
                p.bytes(b", got ")?;
                p.bytes(self.cur.kind.name())?;
            }
            Ok(())
        })
    }

    fn variable(&self, values: &Values, expected: &[u8], prefix: &[u8]) -> Result<TextId, QueryFail> {
        if self.cur.kind != Tok::Ident {
            return Err(self.diagnostic(values, expected, true));
        }
        if !values.text(self.cur.text).starts_with(b"$") {
            return Err(self.diagnostic(values, prefix, false));
        }
        Ok(self.cur.text)
    }

    // Read at most one parameter per parser turn. Link the most recent
    // parameter first so duplicate names resolve to the last argument.
    #[inline(never)]
    fn header(&mut self, mut f: Frame, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        meter.charge(1)?;
        if f.phase == 0 && self.cur.kind == Tok::Open {
            self.advance(values, meter)?;
            f.phase = 1;
        }
        if f.phase == 1 {
            if f.args.len != 0 || self.cur.kind != Tok::Close {
                if self.cur.kind != Tok::Ident {
                    return Err(self.diagnostic(values, b"Expected parameter name", true));
                }
                let n = f.args.len;
                meter.over(u64::from(n) + 1, meter.caps.elements, b"query result element", false, "maxQueryElements")?;
                f.args.first = self.entry(self.cur.text.0, n, f.args.first)?;
                f.args.len = n.saturating_add(1);
                self.advance(values, meter)?;
            }
            match self.cur.kind {
                Tok::Semi => {}
                Tok::Close => f.phase = 2,
                _ => return Err(self.diagnostic(values, b"Expected ')' after parameters", true)),
            }
        } else {
            if self.cur.kind != Tok::Colon {
                return Err(self.diagnostic(values, b"Expected ':' after function name", true));
            }
            f.phase = 3;
        }
        if let Some(slot) = self.frames.as_mut_slice().last_mut() { *slot = f }
        self.advance(values, meter)
    }

    // Advance one pattern frame. Containers share the object builder's entry arena.
    #[inline(never)]
    fn pattern(&mut self, mut f: Frame, mut cur: u32, values: &mut Values, meter: &mut Meter) -> Result<u32, QueryFail> {
        meter.charge(1)?;
        // A container uses left/start as first/last slot, pipe as count, base as key
        // and acc for a sigilled field's extra capture. An As frame saves the outer level.
        let object = f.open == Tok::Brace;
        let close = if object { Tok::BraceEnd } else { Tok::BracketEnd };
        if f.phase == COMPUTED {
            if self.cur.kind != Tok::Colon {
                return Err(self.diagnostic(values, b"Expected ':' after computed key", true));
            }
            (f.base, f.phase) = (cur, FIELD);
            self.advance(values, meter)?;
            cur = NONE;
        }
        if matches!(f.open, Tok::Reduce | Tok::Foreach) && cur != NONE {
            if self.cur.kind != Tok::Open {
                // Outside an alternative pattern the first token of ?// is a question mark.
                if self.cur.kind == Tok::PatternAlt { self.cur.kind = Tok::Question }
                return Err(self.diagnostic(values, b"Expected '(' after variable", true));
            }
            (f.start, f.phase) = (cur, 1);
            if let Some(slot) = self.frames.as_mut_slice().last_mut() { *slot = f }
            self.advance(values, meter)?;
            return Ok(NONE);
        }
        if f.open == Tok::As && cur != NONE {
            f.start = if f.start == NONE { cur } else { self.node(Node::Choice { left: f.start, right: cur })? };
            match self.cur.kind {
                Tok::PatternAlt => {}
                Tok::Pipe => f.phase = 0,
                _ => return Err(self.diagnostic(values, b"Expected '|' after variable binding", true)),
            }
            if let Some(slot) = self.frames.as_mut_slice().last_mut() { *slot = f }
            self.advance(values, meter)?;
            return Ok(NONE);
        }
        if cur != NONE {
            if f.acc != NONE {
                cur = self.node(Node::Capture { name: TextId(f.acc), nested: cur })?;
            }
            // Link slots forward as they arrive so closing a wide pattern costs one step.
            let count = u64::from(f.pipe) + 1;
            meter.over(count, meter.caps.elements, b"query result element", false, "maxQueryElements")?;
            meter.over(count, meter.caps.array, b"query array index", false, "maxArrayElements")?;
            let index = self.entry(f.base, cur, NONE)?;
            if let Some(tail) = self.entries.as_mut_slice().get_mut(f.start as usize) {
                tail.link = index;
            } else {
                f.left = index;
            }
            f.start = index;
            f.pipe = f.pipe.saturating_add(1);
            if self.cur.kind == Tok::Comma {
                (f.base, f.acc, f.phase) = (NONE, NONE, PATTERN);
                if let Some(slot) = self.frames.as_mut_slice().last_mut() { *slot = f }
                if object { self.advance_name(values, meter)? } else { self.advance(values, meter)? }
                return Ok(NONE);
            }
            if self.cur.kind != close {
                let msg: &[u8] = if object { b"Expected '}' after object pattern" } else { b"Expected ']' after array pattern" };
                return Err(self.diagnostic(values, msg, true));
            }
        }
        if matches!(f.open, Tok::Bracket | Tok::Brace) && self.cur.kind == close && (cur != NONE || f.phase == PATTERN) {
            self.frames.pop();
            self.floor = f.floor as usize;
            self.signs = f.signs;
            self.advance(values, meter)?;
            return self.node(Node::Pattern { object, first: f.left });
        }
        if object && f.phase == PATTERN {
            if self.cur.kind == Tok::Open {
                if let Some(slot) = self.frames.as_mut_slice().last_mut() { slot.phase = COMPUTED }
                let mut expr = Self::frame(Tok::Open, NONE, NONE, (NONE, NONE, NONE));
                expr.phase = 1;
                self.push(expr, meter)?;
                self.advance(values, meter)?;
                return Ok(NONE);
            }
            if self.cur.kind != Tok::Ident {
                return Err(self.diagnostic(values, b"Expected field name in object pattern", false));
            }
            let id = self.cur.text;
            let word = values.text(id);
            let sigil = word.starts_with(b"$");
            let mut other = KVec::new_in(values.budget());
            meter.charge(word.len() as u64)?;
            if !sigil { other.try_push(b'$')? }
            other.try_extend_from_slice(word.strip_prefix(b"$").unwrap_or(word))?;
            let units = u32::try_from(other.len()).unwrap_or(u32::MAX);
            meter.string(u64::from(units))?;
            let other = values.try_text(other.as_slice(), units)?;
            let (key, name) = if sigil { (other, id) } else { (id, other) };
            f.base = self.node(Node::Literal(Value::Text(key)))?;
            self.advance(values, meter)?;
            f.phase = FIELD;
            if self.cur.kind != Tok::Colon {
                if let Some(slot) = self.frames.as_mut_slice().last_mut() { *slot = f }
                return self.node(Node::Capture { name, nested: NONE });
            }
            // A sigilled field captures itself as well as the pattern following its colon.
            if sigil { f.acc = name.0 }
            self.advance(values, meter)?;
        }
        if let Some(slot) = self.frames.as_mut_slice().last_mut() { *slot = f }
        if matches!(self.cur.kind, Tok::Bracket | Tok::Brace) {
            let mut level = Self::frame(self.cur.kind, NONE, NONE, (NONE, 0, NONE));
            level.phase = PATTERN;
            self.push(level, meter)?;
            if level.open == Tok::Brace { self.advance_name(values, meter)? } else { self.advance(values, meter)? }
            return Ok(NONE);
        }
        let name = self.variable(values, b"Expected variable name in pattern", b"Variable name must start with $")?;
        self.advance(values, meter)?;
        self.node(Node::Capture { name, nested: NONE })
    }

    /// Parses the whole filter: one arena, one root, no Rust recursion on group depth.
    pub(crate) fn poll(&mut self, values: &mut Values, meter: &mut Meter,
        should_yield: &mut dyn FnMut() -> bool) -> Result<Option<Program>, QueryFail> {
        if self.paused.is_none() && should_yield() { return Ok(None) }
        let (mut cur, mut left, mut pipe, mut acc) = match self.paused.take() {
            Some(level) => level,
            None => {
                self.cur = self.lex.next(values, meter)?;
                (NONE, NONE, NONE, NONE)
            }
        };
        loop {
            if should_yield() {
                self.paused = Some((cur, left, pipe, acc));
                return Ok(None);
            }
            // The `)` that ends an interpolation reads as the EOF of its content (§5.3); `end` tells
            // that EOF from the real one, which resumes nothing.
            let end = self.cur.end;
            let token = if end { Token { kind: Tok::Eof, ..self.cur } } else { self.cur };
            if let Some(frame) = self.top().filter(|f| f.open == Tok::Def && f.phase < 3) {
                self.header(frame, values, meter)?;
                continue;
            }
            if let Some(frame) = self.top().filter(|f| f.phase >= PATTERN) {
                cur = self.pattern(frame, cur, values, meter)?;
                continue;
            }
            let ready = cur != NONE;
            // A `try` group has no closing keyword and takes one prefix term for its body and one for
            // its handler, so the level around it takes over at the first token that cannot extend
            // that term, and reads that token again (§5.5).
            if let Some(frame) = self.try_top() {
                let catches = frame.phase == 0 && token.kind == Tok::Catch;
                // A call keeps the argument list that follows its name, so `(` extends its term too.
                let extends = extends_term(token.kind) || (token.kind == Tok::Open && self.call_waiting(cur));
                if ready && !catches && !extends {
                    let (body, handler) = if frame.phase == 1 { (frame.base, cur) } else { (cur, NONE) };
                    self.frames.pop();
                    self.floor = frame.floor as usize;
                    self.signs = frame.signs;
                    cur = self.node(Node::Try { body, handler })?;
                    (left, pipe, acc) = (frame.left, frame.pipe, frame.acc);
                    continue;
                }
            }
            // A term is final once the token cannot extend it; the signs this level read wrap it here.
            if ready && self.signs > 0 && !matches!(token.kind, Tok::Dot | Tok::Bracket)
                && !(token.kind == Tok::Open && self.call_waiting(cur)) {
                for _ in 0..core::mem::take(&mut self.signs) {
                    cur = self.node(Node::Neg { base: cur })?;
                }
            }
            // Each assignment owns its RHS until comma, pipe or an enclosing delimiter.
            // Close one per turn so even a long right-associated chain can yield.
            if ready && matches!(token.kind, Tok::Comma | Tok::Pipe | Tok::Eof | Tok::Close
                | Tok::BracketEnd | Tok::BraceEnd | Tok::Semi | Tok::Colon | Tok::Then
                | Tok::Elif | Tok::Else | Tok::End | Tok::Catch) {
                if let Some(op) = self.top().and_then(|f| f.open.update()) {
                    let (frame, right) = self.pop(values, cur)?;
                    cur = self.node(Node::Update { op, left: frame.base, right })?;
                    (left, pipe, acc) = (frame.left, frame.pipe, frame.acc);
                    continue;
                }
            }
            if ready && token.kind.update().is_some() && !self.key_state() {
                let lhs = self.reduce(0, cur)?;
                self.push(Self::frame(token.kind, lhs, NONE, (left, pipe, acc)), meter)?;
                (cur, left, pipe, acc) = (NONE, NONE, NONE, NONE);
                self.advance(values, meter)?;
                continue;
            }
            if let Some(mut f) = self.top().filter(|f| ready && matches!(f.open, Tok::Reduce | Tok::Foreach)) {
                let each = f.open == Tok::Foreach;
                let boundary = matches!(token.kind, Tok::Semi | Tok::Close | Tok::Eof | Tok::BracketEnd | Tok::BraceEnd);
                let continues = Self::op_of(token.kind).is_some() || extends_term(token.kind)
                    || (token.kind == Tok::Open && self.call_waiting(cur));
                if f.phase == 0 && !continues {
                    if token.kind != Tok::As {
                        let message: &[u8] = if each { b"Expected 'as' after foreach expression" }
                            else { b"Expected 'as' after reduce expression" };
                        return Err(self.diagnostic(values, message, true));
                    }
                    f.base = self.reduce(0, cur)?;
                    f.phase = PATTERN;
                    if let Some(slot) = self.frames.as_mut_slice().last_mut() { *slot = f }
                    cur = NONE;
                    self.advance(values, meter)?;
                    continue;
                }
                if f.phase != 0 && boundary {
                    let done = self.reduce(0, cur)?;
                    let part = self.fold(pipe, left, done)?;
                    (cur, left, pipe, acc) = (NONE, NONE, NONE, NONE);
                    if f.phase == 1 || (each && f.phase == 2 && token.kind == Tok::Semi) {
                        if token.kind != Tok::Semi {
                            return Err(self.diagnostic(values, b"Expected ';' after init expression", true));
                        }
                        if f.phase == 1 { f.init = part } else { f.update = part }
                        f.phase += 1;
                        if let Some(slot) = self.frames.as_mut_slice().last_mut() { *slot = f }
                    } else {
                        if token.kind != Tok::Close {
                            let message: &[u8] = if each { b"Expected ')' after expressions" }
                                else { b"Expected ')' after update expression" };
                            return Err(self.diagnostic(values, message, true));
                        }
                        self.pop(values, part)?;
                        let (body, extract) = if f.phase == 2 { (part, NONE) } else { (f.update, part) };
                        let fold = Some(Fold { init: f.init, each, extract });
                        cur = self.node(Node::Bind { source: f.base, pattern: f.start, body, fold })?;
                        (left, pipe, acc) = (f.left, f.pipe, f.acc);
                    }
                    self.advance(values, meter)?;
                    continue;
                }
            }
            // Bindings and labels own a full expression up to the enclosing delimiter.
            if ready && self.top().is_some_and(|f| matches!(f.open, Tok::Label | Tok::As | Tok::Def))
                && matches!(token.kind, Tok::Eof | Tok::Close | Tok::BracketEnd | Tok::BraceEnd
                    | Tok::Semi | Tok::Colon | Tok::Then | Tok::Elif | Tok::Else | Tok::End | Tok::Catch)
            {
                if self.top().is_some_and(|f| f.open == Tok::Def && f.phase == 3) {
                    if token.kind != Tok::Semi {
                        return Err(self.diagnostic(values, b"Expected ';' after function body", true));
                    }
                    let done = self.reduce(0, cur)?;
                    let body = self.fold(pipe, left, done)?;
                    if let Some(f) = self.frames.as_mut_slice().last_mut() {
                        (f.start, f.phase) = (body, 4);
                    }
                    (cur, left, pipe, acc) = (NONE, NONE, NONE, NONE);
                    self.advance(values, meter)?;
                    continue;
                }
                let (frame, inner) = self.pop(values, cur)?;
                let body = self.fold(pipe, left, inner)?;
                cur = self.node(if frame.open == Tok::Def {
                    Node::Def { name: TextId(frame.base), params: frame.args, body: frame.start, rest: body }
                } else if frame.open == Tok::Label {
                    Node::Label { name: TextId(frame.base), body }
                } else {
                    Node::Bind { source: frame.base, pattern: frame.start, body, fold: None }
                })?;
                (left, pipe, acc) = (frame.left, frame.pipe, frame.acc);
                continue;
            }
            // An object entry starts with a bare name or a parenthesised key, and `{}` is the only
            // form without one (§5.4).
            if self.key_state() && !ready {
                let empty = self.top().is_some_and(|f| f.start == NONE);
                let named = matches!(token.kind, Tok::Ident | Tok::Text | Tok::Open);
                if !named && !(empty && token.kind == Tok::BraceEnd) {
                    return Err(self.expected_key(token, values));
                }
            }
            // A string stops where its interpolation stops: a real EOF ends it there, and an `)` ends
            // its content and resumes it (§5.3). A level with nothing to close leaves its level empty.
            if token.kind == Tok::Eof && self.top().is_some_and(|f| f.open == Tok::Interp) {
                if !ready {
                    if end { return Err(self.error(token, values)) }
                    if self.ops.len() > self.floor {
                        self.ops.truncate(self.floor);
                        cur = self.node(Node::Literal(Value::Null))?;
                    } else if left == NONE {
                        cur = self.node(Node::Empty)?;
                    }
                }
                let (frame, done) = self.pop(values, cur)?;
                let joined = self.join(pipe, left, done)?;
                if end {
                    acc = self.cat(frame.acc, joined)?;
                    cur = NONE;
                    (left, pipe) = (frame.left, frame.pipe);
                    self.advance(values, meter)?;
                } else {
                    cur = self.cat(frame.acc, joined)?;
                    (left, pipe, acc) = (frame.left, frame.pipe, NONE);
                }
                continue;
            }
            // `]` closes an index or a builder; a trailing comma or operator leaves no value to close on.
            if token.kind == Tok::BracketEnd && self.top().is_some_and(|f| f.open == Tok::Bracket) {
                if !ready && (left != NONE || pipe != NONE || self.ops.len() > self.floor) {
                    return Err(self.error(token, values));
                }
                let (frame, done) = self.pop(values, cur)?;
                let end = if ready { self.fold(pipe, left, done)? } else { NONE };
                cur = match frame.base {
                    NONE => self.node(Node::Array { inner: end })?,
                    _ => self.close_index(frame, end)?,
                };
                (left, pipe, acc) = (frame.left, frame.pipe, frame.acc);
                self.advance(values, meter)?;
                continue;
            }
            // `}` closes an object: its pending entry completes first, and `{a}` reads a field.
            if token.kind == Tok::BraceEnd && self.top().is_some_and(|f| f.open == Tok::Brace) {
                let (frame, done) = self.pop(values, cur)?;
                if frame.colon && !ready {
                    return Err(self.error(token, values));
                }
                let last = if frame.colon || ready {
                    self.complete(frame, (pipe, left, done), values)?
                } else {
                    frame.start
                };
                let (first, len) = self.block(last)?;
                cur = self.node(Node::Object { first, len })?;
                (left, pipe, acc) = (frame.left, frame.pipe, frame.acc);
                self.advance(values, meter)?;
                continue;
            }
            // A colon the index frame has not seen yet opens its stop bound, with or without a start
            // (§5.4); the omitted start then closes as the literal the index frame owns.
            if token.kind == Tok::Colon && self.index_top().is_some_and(|f| !f.colon) {
                let start = if ready {
                    let cur = self.reduce(0, cur)?;
                    self.fold(pipe, left, cur)?
                } else {
                    NONE
                };
                self.open_colon(start);
                (cur, left, pipe) = (NONE, NONE, NONE);
                self.advance(values, meter)?;
                continue;
            }
            if !ready {
                match token.kind {
                    Tok::Dot => {
                        self.advance_field(values, meter)?;
                        cur = match self.name_after(self.cur) {
                            Some(name) => {
                                self.advance(values, meter)?;
                                self.node(Node::Field { base: 0, name })?
                            }
                            None => 0,
                        };
                        continue;
                    }
                    Tok::Reduce | Tok::Foreach => {
                        self.push(Self::frame(token.kind, NONE, NONE, (left, pipe, acc)), meter)?;
                        (left, pipe, acc) = (NONE, NONE, NONE);
                    }
                    Tok::Def => {
                        self.advance(values, meter)?;
                        if self.cur.kind != Tok::Ident {
                            return Err(self.diagnostic(values, b"Expected function name after def", true));
                        }
                        self.push(Self::frame(Tok::Def, self.cur.text.0, NONE, (left, pipe, acc)), meter)?;
                        (left, pipe, acc) = (NONE, NONE, NONE);
                    }
                    Tok::Break => {
                        self.advance(values, meter)?;
                        let name = self.variable(values, b"Expected label name to break to", b"Break label must start with $")?;
                        cur = self.node(Node::Break(name))?;
                    }
                    Tok::Label => {
                        self.advance(values, meter)?;
                        let name = self.variable(values, b"Expected label name (e.g., $out)", b"Label name must start with $")?;
                        self.advance(values, meter)?;
                        if self.cur.kind != Tok::Pipe {
                            return Err(self.diagnostic(values, b"Expected '|' after label name", true));
                        }
                        self.push(Self::frame(Tok::Label, name.0, NONE, (left, pipe, acc)), meter)?;
                        (left, pipe, acc) = (NONE, NONE, NONE);
                    }
                    Tok::Recurse => cur = self.node(Node::Recurse)?,
                    Tok::Number => cur = self.literal(token.num)?,
                    Tok::Text => {
                        let chunk = self.node(Node::Literal(Value::Text(token.text)))?;
                        acc = self.cat(acc, chunk)?;
                        if token.more {
                            let frame = Self::frame(Tok::Interp, NONE, NONE, (left, pipe, acc));
                            self.push(frame, meter)?;
                            (left, pipe, acc) = (NONE, NONE, NONE);
                        } else {
                            cur = acc;
                            acc = NONE;
                        }
                        self.advance(values, meter)?;
                        continue;
                    }
                    Tok::Ident => cur = self.name_term(token, values)?,
                    // `not` is a bare term of the language, not a call: it takes no argument (§5.3).
                    Tok::Not => cur = self.node(Node::Not)?,
                    // `try` opens a group that only `catch` or the level around it ends (§5.5).
                    Tok::Try => {
                        self.push(Self::frame(Tok::Try, NONE, NONE, (left, pipe, acc)), meter)?;
                        (left, pipe, acc) = (NONE, NONE, NONE);
                        self.advance(values, meter)?;
                        continue;
                    }
                    // `if` opens the group its four keywords close (§5.4).
                    Tok::If => {
                        self.push(Self::frame(Tok::If, NONE, NONE, (left, pipe, acc)), meter)?;
                        (left, pipe, acc) = (NONE, NONE, NONE);
                        self.advance(values, meter)?;
                        continue;
                    }
                    Tok::Open => {
                        self.push(Self::frame(Tok::Open, NONE, NONE, (left, pipe, acc)), meter)?;
                        (left, pipe, acc) = (NONE, NONE, NONE);
                        self.advance(values, meter)?;
                        continue;
                    }
                    Tok::Bracket => {
                        self.push(Self::frame(Tok::Bracket, NONE, NONE, (left, pipe, acc)), meter)?;
                        (left, pipe, acc) = (NONE, NONE, NONE);
                        self.advance(values, meter)?;
                        continue;
                    }
                    Tok::Brace => {
                        self.push(Self::frame(Tok::Brace, NONE, NONE, (left, pipe, acc)), meter)?;
                        (left, pipe, acc) = (NONE, NONE, NONE);
                        self.advance_name(values, meter)?;
                        continue;
                    }
                    // `f()` is a call the argument list leaves empty, unlike the empty group `()` that
                    // a plain parenthesis opens (§5.5).
                    Tok::Close
                        if left == NONE
                            && pipe == NONE
                            && self.ops.len() == self.floor
                            && self.top().is_some_and(|f| f.open == Tok::Open && f.base != NONE && f.args.len == 0) =>
                    {
                        let Some(frame) = self.frames.pop() else { return Err(self.error(token, values)) };
                        self.floor = frame.floor as usize;
                        self.signs = frame.signs;
                        cur = frame.base;
                        (left, pipe, acc) = (frame.left, frame.pipe, frame.acc);
                        self.advance(values, meter)?;
                        continue;
                    }
                    // A sign belongs to the term that follows it, so it is read before that term (§5.4);
                    // the body and handler of a `try` start with a term, which a sign is not (§5.5).
                    Tok::Neg => {
                        if self.try_top().is_some() {
                            return Err(self.error(token, values));
                        }
                        self.advance(values, meter)?;
                        if !self.cur.kind.starts_term() { return Err(self.error(self.cur, values)) }
                        self.signs = self.signs.saturating_add(1);
                        continue;
                    }
                    _ if !token.kind.starts_term() => return Err(self.error(token, values)),
                    _ => {}
                }
                self.advance(values, meter)?;
                continue;
            }
            match token.kind {
                Tok::As => {
                    let source = self.reduce(0, cur)?;
                    let mut frame = Self::frame(Tok::As, source, NONE, (left, pipe, acc));
                    frame.phase = PATTERN;
                    self.push(frame, meter)?;
                    (cur, left, pipe, acc) = (NONE, NONE, NONE, NONE);
                    self.advance(values, meter)?;
                }
                Tok::Colon if self.key_state() => {
                    let key = self.reduce(0, cur)?;
                    let key = self.fold(pipe, left, key)?;
                    if let Some(frame) = self.frames.as_mut_slice().last_mut() {
                        frame.base = key;
                        frame.colon = true;
                    }
                    (cur, left, pipe) = (NONE, NONE, NONE);
                    self.advance(values, meter)?;
                }
                // Inside an object, a comma separates entries: an entry value is a pipe chain (§5.4).
                Tok::Comma if self.top().is_some_and(|f| f.open == Tok::Brace) => {
                    if let Some(frame) = self.top() {
                        let cur = self.reduce(0, cur)?;
                        let last = self.complete(frame, (pipe, left, cur), values)?;
                        if let Some(slot) = self.frames.as_mut_slice().last_mut() {
                            (slot.base, slot.colon, slot.start) = (NONE, false, last);
                        }
                    }
                    (cur, left, pipe) = (NONE, NONE, NONE);
                    self.advance_name(values, meter)?;
                }
                Tok::Comma => {
                    let folded = self.reduce(0, cur)?;
                    left = self.comma(left, folded)?;
                    cur = NONE;
                    self.advance(values, meter)?;
                }
                Tok::Pipe => {
                    let folded = self.reduce(0, cur)?;
                    pipe = self.fold(pipe, left, folded)?;
                    (cur, left) = (NONE, NONE);
                    self.advance(values, meter)?;
                }
                Tok::Dot => {
                    self.advance_field(values, meter)?;
                    let Some(name) = self.name_after(self.cur) else { return Err(self.error(token, values)) };
                    self.advance(values, meter)?;
                    cur = self.node(Node::Field { base: cur, name })?;
                }
                Tok::Bracket => {
                    self.push(Self::frame(Tok::Bracket, cur, NONE, (left, pipe, acc)), meter)?;
                    (cur, left, pipe) = (NONE, NONE, NONE);
                    self.advance(values, meter)?;
                }
                Tok::Semi if self.top().is_some_and(|f| f.open == Tok::Open && f.base != NONE) => {
                    if let Some(frame) = self.top() {
                        let done = self.reduce(0, cur)?;
                        let arg = self.fold(pipe, left, done)?;
                        self.argument(frame, arg, meter)?;
                    }
                    (cur, left, pipe) = (NONE, NONE, NONE);
                    self.advance(values, meter)?;
                }
                Tok::Open if self.call_waiting(cur) => {
                    if let Some(Node::Call { args, .. }) = self.nodes.as_mut_slice().get_mut(cur as usize) {
                        *args = Some(NO_ARGS);
                    }
                    self.push(Self::frame(Tok::Open, cur, NONE, (left, pipe, acc)), meter)?;
                    (cur, left, pipe) = (NONE, NONE, NONE);
                    self.advance(values, meter)?;
                }
                Tok::Close if self.top().is_some_and(|f| f.open == Tok::Open) => {
                    let done = self.reduce(0, cur)?;
                    let folded = self.fold(pipe, left, done)?;
                    if let Some(frame) = self.top().filter(|f| f.base != NONE) {
                        self.argument(frame, folded, meter)?;
                    }
                    let (frame, _) = self.pop(values, folded)?;
                    if let Some(Node::Call { args, .. }) = self.nodes.as_mut_slice().get_mut(frame.base as usize) {
                        *args = Some(frame.args);
                    }
                    cur = if frame.base != NONE {
                        frame.base
                    } else if matches!(self.nodes.as_slice().get(folded as usize),
                        Some(Node::Field { .. } | Node::Index { .. } | Node::Iterate { .. })) {
                        self.node(Node::Group(folded))?
                    } else {
                        folded
                    };
                    (left, pipe, acc) = (frame.left, frame.pipe, frame.acc);
                    self.advance(values, meter)?;
                }
                // `catch` keeps the prefix term the open `try` parsed as its body and opens its
                // handler (§5.5).
                Tok::Catch if self.try_top().is_some_and(|f| f.phase == 0) => {
                    if !ready {
                        return Err(self.error(token, values));
                    }
                    if let Some(slot) = self.frames.as_mut_slice().last_mut() {
                        (slot.base, slot.phase) = (cur, 1);
                    }
                    cur = NONE;
                    self.advance(values, meter)?;
                }
                // `?` is the `try` of one filter: it keeps the body alone (§5.5).
                Tok::Question => {
                    cur = self.node(Node::Try { body: cur, handler: NONE })?;
                    self.advance(values, meter)?;
                }
                // `then` closes the condition of the open `if` and opens its first branch (§5.4).
                Tok::Then if self.if_top().is_some_and(|f| f.phase == 0) => {
                    let cond = self.section(ready, pipe, left, cur, token, values)?;
                    let prior = self.if_top().map_or(NONE, |f| f.base);
                    let branch = self.node(Node::Branch { cond, then: NONE, prior })?;
                    if let Some(slot) = self.frames.as_mut_slice().last_mut() {
                        (slot.base, slot.phase) = (branch, 1);
                    }
                    (cur, left, pipe) = (NONE, NONE, NONE);
                    self.advance(values, meter)?;
                }
                // `elif` closes the branch it interrupts and reads one more condition (§5.4).
                Tok::Elif if self.if_top().is_some_and(|f| f.phase == 1) => {
                    let then = self.section(ready, pipe, left, cur, token, values)?;
                    self.patch(then);
                    if let Some(slot) = self.frames.as_mut_slice().last_mut() {
                        (slot.phase, slot.elif) = (0, true);
                    }
                    (cur, left, pipe) = (NONE, NONE, NONE);
                    self.advance(values, meter)?;
                }
                // `else` closes the branch it interrupts and keeps its own for `end` (§5.4).
                Tok::Else if self.if_top().is_some_and(|f| f.phase == 1) => {
                    let then = self.section(ready, pipe, left, cur, token, values)?;
                    self.patch(then);
                    if let Some(slot) = self.frames.as_mut_slice().last_mut() {
                        slot.phase = 2;
                    }
                    (cur, left, pipe) = (NONE, NONE, NONE);
                    self.advance(values, meter)?;
                }
                // `end` folds the sections the group collected into one nested `if` (§5.4).
                Tok::End if self.if_top().is_some_and(|f| f.phase >= 1) => {
                    let done = self.section(ready, pipe, left, cur, token, values)?;
                    let Some(frame) = self.if_top() else { return Err(self.error(token, values)) };
                    let alt = if frame.phase == 2 {
                        done
                    } else {
                        self.patch(done);
                        NONE
                    };
                    self.frames.pop();
                    self.floor = frame.floor as usize;
                    self.signs = frame.signs;
                    cur = self.conditionals(frame.base, alt)?;
                    (left, pipe, acc) = (frame.left, frame.pipe, frame.acc);
                    self.advance(values, meter)?;
                }
                // A lone `!` or `&` is an invalid operator (§5.7). Read
                // what follows so the diagnostic points where the reference points, then refuse it.
                Tok::Op => {
                    self.advance(values, meter)?;
                    if !self.cur.kind.starts_term() {
                        return Err(self.error(self.cur, values));
                    }
                    return Err(self.error(token, values));
                }
                // A binary operator after a complete term (§5.3): a looser one waits above a tighter
                // one, and `-` here subtracts where a term slot would negate.
                // A key is a bare name or one group: an operator or a pipe after it closes no entry (§5.4).
                Tok::Plus | Tok::Neg | Tok::Star | Tok::Slash | Tok::Percent | Tok::Eq | Tok::Ne
                | Tok::Lt | Tok::Le | Tok::Gt | Tok::Ge | Tok::Alt | Tok::And | Tok::Or
                    if self.key_state() =>
                {
                    let bare = self.top().is_some_and(|f| f.base != NONE);
                    return Err(if bare { self.expected(token, values) } else { self.expected_colon(token, values) });
                }
                Tok::Plus | Tok::Neg | Tok::Star | Tok::Slash | Tok::Percent | Tok::Eq | Tok::Ne | Tok::Lt
                | Tok::Le | Tok::Gt | Tok::Ge | Tok::Alt | Tok::And | Tok::Or => {
                    let Some(op) = Self::op_of(token.kind) else { return Err(self.error(token, values)) };
                    // One comparison per level: the reference reports the second one where the level
                    // wants its own closer (§5.3, case 16b).
                    if op.comparison() && self.compared() {
                        return Err(self.expected(token, values));
                    }
                    let left = self.reduce(op.bp(), cur)?;
                    self.ops.try_push(Pending { op, left })?;
                    cur = NONE;
                    self.advance(values, meter)?;
                }
                Tok::Eof if self.frames.as_slice().is_empty() => {
                    let cur = self.reduce(0, cur)?;
                    let root = self.fold(pipe, left, cur)?;
                    let nodes = core::mem::replace(&mut self.nodes, KVec::new_in(values.budget()));
                    let entries = core::mem::replace(&mut self.entries, KVec::new_in(values.budget()));
                    return Ok(Some(Program { nodes, entries, root }));
                }
                _ => return Err(self.expected(token, values)),
            }
        }
    }
}

/// Parses one filter source; the arena charges the budget and the meter the §7 parse bounds.
pub(crate) fn parse(src: &[u8], values: &mut Values, meter: &mut Meter) -> Result<Program, QueryFail> {
    let mut parser = Parser::new(src, values)?;
    loop {
        if let Some(program) = parser.poll(values, meter, &mut || false)? {
            return Ok(program);
        }
    }
}
