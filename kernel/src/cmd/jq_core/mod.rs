//! `jq` core (L15a-1 §4): the shared value model, the JSON decoder and the renderers. S1–S9 are
//! native test entries; `cmd/jq.rs` registers the command at S10.
pub(crate) mod emit;
pub(crate) mod json;
pub(crate) mod render;
pub(crate) mod text;
pub(crate) mod value;
pub(crate) mod walk;
#[cfg(test)]
mod tests;

pub(crate) use json::{JsonMode, Reader};
pub(crate) use render::{Style, Writer};
pub(crate) use value::{ArrayId, ObjectId, TextId, Value, Values};

use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::Resolved;
use crate::mem::{Budget, KBytes, MemError};

// `limits.rs` owns the rows; the indices stay local until S10 lands the command.
const I_CALLS: usize = 2;
const I_ITERATIONS: usize = 9;
const I_WORK: usize = 10;
const I_TOKENS: usize = 11;
const I_QUERY_DEPTH: usize = 12;
const I_QUERY_ELEMENTS: usize = 13;
const I_ARRAY_ELEMENTS: usize = 23;
const I_OUTPUT: usize = 29;
const I_STRING: usize = 30;

/// One item or the end of the source (§4.1).
pub(crate) enum Next<T> {
    Item(T),
    End,
}

/// `jq: parse error: <detail>`, or a terminal failure the command layer reports unchanged.
pub(crate) enum QueryFail {
    Parse(KBytes),
    /// A raised value: the text its diagnostic spells, and the value a `catch` receives (§5.5).
    Raise(KBytes, Value),
    Fail(Fail),
}

impl From<MemError> for QueryFail {
    #[inline(never)]
    fn from(e: MemError) -> Self {
        QueryFail::Fail(Fail::Mem(e))
    }
}

/// The limits of one invocation (§7).
#[derive(Clone, Copy)]
pub(crate) struct Caps {
    pub work: u64,
    pub elements: u64,
    pub array: u64,
    pub depth: u64,
    pub string: u64,
    pub output: u64,
    pub tokens: u64,
    pub calls: u64,
    pub iterations: u64,
}

impl Caps {
    pub(crate) fn of_limits(lim: &Resolved) -> Caps {
        let v = &lim.vals;
        Caps {
            work: v[I_WORK],
            elements: v[I_QUERY_ELEMENTS],
            array: v[I_ARRAY_ELEMENTS],
            depth: v[I_QUERY_DEPTH],
            string: v[I_STRING],
            output: v[I_OUTPUT],
            tokens: v[I_TOKENS],
            calls: v[I_CALLS],
            iterations: v[I_ITERATIONS],
        }
    }
}

/// Work and membership meter (§7): every charge is reserved before the growth it covers, so a
/// refused charge leaves no partial member behind.
pub(crate) struct Meter {
    caps: Caps,
    work: u64,
    elements: u64,
    tokens: u64,
    iterations: u64,
    budget: Budget,
}

impl Meter {
    pub(crate) fn new(caps: Caps, budget: &Budget) -> Meter {
        Meter { caps, work: 0, elements: 0, tokens: 0, iterations: 0, budget: budget.clone() }
    }

    /// Charges one filter token before it is emitted, EOF and interpolation included (§7).
    pub(crate) fn token(&mut self) -> Result<(), QueryFail> {
        self.tokens = self.tokens.saturating_add(1);
        self.over(self.tokens, self.caps.tokens, b"query token", false, "maxQueryTokens")
    }

    /// Charges one evaluator or traversal step, including the ones that produce nothing (§7).
    pub(crate) fn iteration(&mut self) -> Result<(), QueryFail> {
        self.iterations = self.iterations.saturating_add(1);
        self.over(self.iterations, self.caps.iterations, b"query iteration", false, "maxJqIterations")
    }

    /// Charges one language nesting level of the parser (§7).
    pub(crate) fn parse_depth(&self, levels: u64) -> Result<(), QueryFail> {
        self.over(levels, self.caps.depth, b"query parse depth", false, "maxQueryDepth")
    }

    /// Charges `n` bytes scanned or copied, in `BYTE_CHUNK` units.
    pub(crate) fn charge(&mut self, n: u64) -> Result<(), QueryFail> {
        if self.charge_step(n).is_err() {
            return self.over(self.work, self.caps.work, b"query work", false, "maxWorkUnits");
        }
        Ok(())
    }

    /// Non-allocating work charge for byte/regex callbacks; call `charge(0)?` on `Err(())`.
    pub(crate) fn charge_step(&mut self, n: u64) -> Result<(), ()> {
        let chunk = BYTE_CHUNK as u64;
        self.work = self.work.saturating_add(n / chunk + u64::from(n % chunk != 0));
        if self.work <= self.caps.work { Ok(()) } else { Err(()) }
    }

    /// Charges one decoded member: `maxQueryElements`, plus `maxArrayElements` for the array whose
    /// next index would be `len`.
    pub(crate) fn member(&mut self, array: bool, len: usize) -> Result<(), QueryFail> {
        self.charge(1)?;
        let next = self.elements.saturating_add(1);
        self.over(next, self.caps.elements, b"query input element", false, "maxQueryElements")?;
        if array {
            self.over(len as u64 + 1, self.caps.array, b"query array index", false, "maxArrayElements")?;
        }
        self.elements = next;
        Ok(())
    }

    /// Charges the comparisons of ordering `n` members — `n·⌈log2 n⌉` in the worst case — before the
    /// sort moves anything, so a crafted object is refused by `maxWorkUnits` instead of running
    /// invisibly (§7).
    pub(crate) fn sort(&mut self, n: usize) -> Result<(), QueryFail> {
        let n = n as u64;
        self.work = self.work.saturating_add(n.saturating_mul(u64::from(n.max(1).ilog2()) + 1));
        self.over(self.work, self.caps.work, b"query work", false, "maxWorkUnits")
    }

    pub(crate) fn depth(&self, levels: u64) -> Result<(), QueryFail> {
        self.over(levels, self.caps.depth, b"query depth", false, "maxQueryDepth")
    }

    pub(crate) fn string(&self, units: u64) -> Result<(), QueryFail> {
        self.over(units, self.caps.string, b"query string length", true, "maxStringLength")
    }

    /// Refuses staged output above the smaller of the two output rows (§7), as `support::check_out_cap`
    /// does for the command layer.
    pub(crate) fn output(&self, len: u64) -> Result<(), QueryFail> {
        let (cap, name) = if self.caps.output <= self.caps.string {
            (self.caps.output, "maxOutputSize")
        } else {
            (self.caps.string, "maxStringLength")
        };
        self.over(len, cap, b"output size", true, name)
    }

    fn over(&self, got: u64, cap: u64, what: &[u8], bytes: bool, limit: &'static str) -> Result<(), QueryFail> {
        if got <= cap {
            return Ok(());
        }
        let fail = crate::cmd::support::build_limit(&self.budget, b"jq", what, cap, bytes, limit, false);
        Err(QueryFail::Fail(fail))
    }
}

// S3 additions, declared here rather than above so `cmd/mod.rs`-level line tables of the shipped
// cores stay untouched (§9): the query lexer/parser and the evaluator, test-only until S10.

pub(crate) mod query;
pub(crate) mod eval;

pub(crate) use query::parse;
pub(crate) use eval::Eval;
