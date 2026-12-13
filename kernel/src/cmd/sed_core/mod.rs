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
    /// Index in the file table of the `w` flag destination (`u32::MAX` when absent).
    pub(crate) write: u32,
}

/// The two sets of a `y` command, as ranges in the program arena (§5.2).
#[derive(Clone, Copy)]
pub(crate) struct Translit {
    pub(crate) from: (u32, u32),
    pub(crate) to: (u32, u32),
}

/// What a command does once its address matched.
#[derive(Clone, Copy)]
pub(crate) enum Op {
    Sub(Sub),
    Print,
    /// `P`: the pattern space up to its first newline.
    PrintFirst,
    Delete,
    /// `D`: as `d` without a newline, else drop the first line and restart without reading.
    DeleteFirst,
    Quit { silent: bool },
    /// Index of the command after the matching `}`.
    Group { end: usize },
    Exchange,
    HoldSet,
    HoldAppend,
    GetSet,
    GetAppend,
    Next,
    NextAppend,
    /// Branch targets are command indices; `b` with no label targets the end of the script.
    Branch { target: usize },
    BranchSubst { target: usize },
    BranchNoSubst { target: usize },
    Label,
    Zap,
    /// `a`, `i` and `c` text: a range in the program arena, written where §5.4 says.
    Append((u32, u32)),
    Insert((u32, u32)),
    Change((u32, u32)),
    Translit(Translit),
    Number,
    List,
    /// `r` (the whole file) or `R` (one line per execution) of a file table entry.
    ReadFile { file: u32, all: bool },
    /// `w` (the pattern space) or `W` (its first line) to a file table entry.
    WriteFile { file: u32, first: bool },
    /// `F`: the operand as typed, `-` for standard input.
    PrintFile,
    /// `v`: accepted, does nothing.
    Version,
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
    /// The bytes a command keeps outside its text: the replacement of every `s` command, the
    /// text of `a`, `i` and `c`, the two sets of `y` and the label names, appended in parse
    /// order. Commands hold ranges into it, so `Op` stays a plain `Copy` value.
    pub(crate) text: KBytes,
    pub(crate) icase: KVec<bool>,
    /// The `r`, `R`, `w`, `W` and `s///w` names, deduplicated in parse order (§4.2).
    pub(crate) files: KVec<KBytes>,
    pub(crate) slots: usize,
    /// Some address or `s` uses the empty regex.
    pub(crate) needs_empty: bool,
    pub(crate) quiet: bool,
}

impl Program {
    /// An empty program, replaced by the parser before the first cycle.
    pub(crate) fn empty(b: &Budget) -> Self {
        Self {
            cmds: KVec::new_in(b), pats: KVec::new_in(b), text: KBytes::new_in(b),
            icase: KVec::new_in(b), files: KVec::new_in(b), slots: 0, needs_empty: false,
            quiet: false,
        }
    }

    /// The bytes of `range` in the arena, empty when the range is outside it.
    pub(crate) fn slice(&self, range: (u32, u32)) -> &[u8] {
        let start = range.0 as usize;
        self.text.get(start..start.saturating_add(range.1 as usize)).unwrap_or(b"")
    }

    /// Gives every owned buffer back (rule R10: the frame releases its state by hand).
    pub(crate) fn release(&mut self) {
        self.cmds.clear();
        self.cmds.shrink_to_fit();
        self.pats.clear();
        self.pats.shrink_to_fit();
        self.text.clear();
        self.text.shrink_to_fit();
        self.icase.clear();
        self.icase.shrink_to_fit();
        for name in self.files.iter_mut() {
            name.clear();
            name.shrink_to_fit();
        }
        self.files.clear();
        self.files.shrink_to_fit();
    }
}

/// The line a pending read must provide, and how the pattern space continues (§5.4).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadNext {
    /// A fresh cycle: replace the pattern, PC 0, `substituted` and the counters cleared.
    Cycle,
    /// `n`: replace the pattern, resume at the successor PC, `substituted` cleared.
    Replace,
    /// `N`: append a newline and the line, resume at the successor PC.
    Append,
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
