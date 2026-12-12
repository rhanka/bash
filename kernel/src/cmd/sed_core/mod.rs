//! `sed` program types (spec L13 §4.2): one flat command vector over the pattern space.
use crate::mem::{Budget, KBytes, KVec};

/// One address point. `Plus` is only a range end and `None` only an absent address.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Point {
    None,
    Line(u64),
    Last,
    Step(u64, u64),
    Plus(u64),
    /// Index in the compiled table, `u32::MAX` for the empty regex (last one used).
    Re(u32),
}

/// A command address: a second point makes it a range.
#[derive(Clone, Copy)]
pub(crate) struct Addr {
    pub(crate) first: Point,
    pub(crate) second: Point,
}

/// One substitution: pattern index, replacement bytes and flags.
pub(crate) struct Sub {
    pub(crate) re: u32,
    pub(crate) rep: KBytes,
    pub(crate) global: bool,
    pub(crate) nth: Option<u64>,
    pub(crate) print: bool,
}

/// What a command does once its address matched.
pub(crate) enum Op {
    Sub(Sub),
    Print,
    Delete,
    Quit { silent: bool },
    /// Index of the command after the matching `}`.
    Group { end: usize },
    Exchange,
}

pub(crate) struct Cmd {
    pub(crate) addr: Addr,
    pub(crate) negate: bool,
    /// Range slot, `u32::MAX` when the address keeps no state.
    pub(crate) slot: u32,
    pub(crate) op: Op,
}

pub(crate) struct Program {
    pub(crate) cmds: KVec<Cmd>,
    /// Pattern texts in compilation order, with their ignore-case flag.
    pub(crate) pats: KVec<KBytes>,
    pub(crate) icase: KVec<bool>,
    pub(crate) slots: usize,
    /// Some address or `s` uses the empty regex.
    pub(crate) needs_empty: bool,
    pub(crate) quiet: bool,
}

impl Program {
    /// An empty program, replaced by the parser before the first cycle.
    pub(crate) fn empty(b: &Budget) -> Self {
        Self { cmds: KVec::new_in(b), pats: KVec::new_in(b), icase: KVec::new_in(b), slots: 0, needs_empty: false, quiet: false }
    }
}

/// Endpoint state of a stateful range (§5.3).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RangeState {
    Inactive,
    /// A fixed numeric end, closed on that exact line.
    Line(u64),
    /// `+N`, closed when the line number reaches the opening line plus `N`.
    Plus(u64),
    /// `$`, closed on the last line.
    Last,
    /// A regex end, first eligible on a later line; `once` exhausts after the first match.
    Re { started_at: u64, once: bool },
    Exhausted,
}

pub(crate) mod exec;
pub(crate) mod parse;
