//! L15b-1 S5. The caller decodes the document (including any slurp array)
//! and stages each returned root with its chosen writer before requesting more.
use super::y_format::Doc;
use crate::cmd::jq_core::query::{Parser, Program};
use crate::cmd::jq_core::{Caps, Eval, Next, QueryFail, Value};
use crate::cmd::support;
use crate::mem::KVec;

/// Bound continuation steps even when the caller has ample fuel.
fn ticks(mut should_yield: impl FnMut() -> bool) -> impl FnMut() -> bool {
    let mut left = 64;
    move || {
        if left == 0 || should_yield() { return true; }
        left -= 1;
        false
    }
}

/// Only compilation borrows argv. Keep the program, input and results in
/// the same Values arena so selectors can pass container IDs straight through.
pub(crate) struct Filter<'a>(Parser<'a>);

impl<'a> Filter<'a> {
    pub(crate) fn new(source: &'a [u8], doc: &mut Doc<'_>) -> Result<Self, QueryFail> {
        doc.meter.charge(source.len() as u64)?;
        Ok(Self(Parser::new(source, doc.values)?))
    }

    pub(crate) fn poll(&mut self, doc: &mut Doc<'_>, should_yield: impl FnMut() -> bool)
        -> Result<Option<Program>, QueryFail>
    {
        self.0.poll(doc.values, doc.meter, &mut ticks(should_yield))
    }
}

/// J9 returns a completed stream. Transfer its buffer once and advance by
/// index so a writer suspension never re-enters the evaluator.
pub(crate) struct Run {
    program: Program,
    eval: Eval,
    results: Option<KVec<Value>>,
    cursor: usize,
    limit: u64,
    status: i32,
}

impl Run {
    pub(crate) fn new(program: Program, root: Value, doc: &Doc<'_>, caps: Caps) -> Self {
        let mut eval = Eval::new(doc.values.budget());
        eval.begin(program.root, root);
        Self { program, eval, results: None, cursor: 0, limit: caps.elements,
            status: i32::from(doc.options.flags.exit_status) }
    }

    /// Reuse the compiled filter and invocation-wide exit status for the next
    /// decoded root. Call only after Next::End and completion of its writers.
    pub(crate) fn begin(&mut self, root: Value) {
        self.results = None;
        self.cursor = 0;
        self.eval.begin(self.program.root, root);
    }

    /// None suspends. Errors discard the entire staged output at the caller.
    pub(crate) fn poll(&mut self, doc: &mut Doc<'_>, should_yield: impl FnMut() -> bool)
        -> Result<Option<Next<Value>>, QueryFail>
    {
        let mut pause = ticks(should_yield);
        let results = match &self.results {
            Some(results) => results,
            None => {
                let Some(batch) = self.eval.poll(&self.program, doc.values, doc.meter, &mut pause)?
                    else { return Ok(None) };
                if batch.len() as u64 > self.limit {
                    return Err(QueryFail::Fail(support::build_limit(doc.values.budget(), b"yq",
                        b"query result element", self.limit, false, "maxQueryElements", false)));
                }
                self.results.insert(batch)
            }
        };
        while !pause() {
            let Some(&value) = results.as_slice().get(self.cursor) else {
                return Ok(Some(Next::End));
            };
            doc.meter.charge(1)?;
            self.cursor += 1;
            // An empty fold can leave an internal absent slot. It emits no record.
            if value == Value::Missing { continue; }
            if !matches!(value, Value::Bool(false) | Value::Null) { self.status = 0; }
            return Ok(Some(Next::Item(value)));
        }
        Ok(None)
    }

    /// With -e, one truthy result anywhere in the stream suffices.
    pub(crate) fn status(&self) -> i32 { self.status }
}

use crate::cmd::jq_core::Meter;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::KBytes;

/// QueryFail holds unprefixed details from the filter or a document adapter.
/// Keep the owned detail intact for the frame's stderr write, including any
/// trailing LF in a YAML excerpt. Terminal failures bypass text classification.
pub(crate) struct Diagnostic {
    detail: KBytes,
    at: usize,
}

impl Diagnostic {
    pub(crate) fn new(error: QueryFail) -> Result<Self, Fail> {
        let detail = match error {
            QueryFail::Fail(fail) => return Err(fail),
            QueryFail::Parse(text) | QueryFail::Raise(text, _) => text,
        };
        Ok(Self { detail, at: 0 })
    }

    /// Raised text can also contain the unknown-function marker. Check a
    /// bounded set of start positions with lookahead across chunk boundaries.
    pub(crate) fn poll(&mut self, meter: &mut Meter, mut should_yield: impl FnMut() -> bool)
        -> Result<Option<(i32, [&[u8]; 3])>, QueryFail>
    {
        if should_yield() { return Ok(None); }
        const UNKNOWN: &[u8] = b"Unknown function";
        let bytes = self.detail.as_slice();
        let rest = bytes.get(self.at..).unwrap_or_default();
        let scan = rest.get(..BYTE_CHUNK + UNKNOWN.len() - 1).unwrap_or(rest);
        meter.charge(scan.len() as u64)?;
        let (status, prefix): (i32, &[u8]) = if scan.windows(UNKNOWN.len()).any(|w| w == UNKNOWN) {
            (3, b"yq: error: ")
        } else if scan.len() == rest.len() {
            (5, b"yq: parse error: ")
        } else {
            self.at += BYTE_CHUNK;
            return Ok(None);
        };
        meter.output(bytes.len() as u64 + prefix.len() as u64 + 1)?;
        Ok(Some((status, [prefix, bytes, b"\n"])))
    }
}
