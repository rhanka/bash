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

/// One substitution: pattern index, replacement range and flags.
#[derive(Clone, Copy)]
pub(crate) struct Sub {
    pub(crate) re: u32,
    /// Half-open range of the replacement text in `Program::reps`.
    pub(crate) rep: (u32, u32),
    pub(crate) global: bool,
    pub(crate) nth: Option<u64>,
    pub(crate) print: bool,
}

/// What a command does once its address matched.
#[derive(Clone, Copy)]
pub(crate) enum Op {
    Sub(Sub),
    Print,
    Delete,
    Quit { silent: bool },
    /// Index of the command after the matching `}`.
    Group { end: usize },
    Exchange,
}

#[derive(Clone, Copy)]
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
    /// The replacement text of every `s` command, appended in parse order.
    pub(crate) reps: KBytes,
    pub(crate) icase: KVec<bool>,
    pub(crate) slots: usize,
    /// Some address or `s` uses the empty regex.
    pub(crate) needs_empty: bool,
    pub(crate) quiet: bool,
}

impl Program {
    /// An empty program, replaced by the parser before the first cycle.
    pub(crate) fn empty(b: &Budget) -> Self {
        Self {
            cmds: KVec::new_in(b), pats: KVec::new_in(b), reps: KBytes::new_in(b),
            icase: KVec::new_in(b), slots: 0, needs_empty: false, quiet: false,
        }
    }

    /// The replacement bytes of `range`, empty when the range is outside the arena.
    pub(crate) fn rep(&self, range: (u32, u32)) -> &[u8] {
        let start = range.0 as usize;
        self.reps.get(start..start.saturating_add(range.1 as usize)).unwrap_or(b"")
    }

    /// Gives every owned buffer back (rule R10: the frame releases its state by hand).
    pub(crate) fn release(&mut self) {
        self.cmds.clear();
        self.cmds.shrink_to_fit();
        self.pats.clear();
        self.pats.shrink_to_fit();
        self.reps.clear();
        self.reps.shrink_to_fit();
        self.icase.clear();
        self.icase.shrink_to_fit();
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
