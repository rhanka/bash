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

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{y_emit, y_io, y_yaml};
    use super::super::y_format::{Csv, Format, Scan, Scanner};
    use crate::cmd::diff::input::tests::{chk, fiber_with, run_frame, TRes};
    use crate::cmd::jq_core::Values;
    use crate::cmd::{CmdCtx, CmdFrame, CmdPoll};
    use crate::fiber::{Fiber, Outcome};

    use crate::mem::{Budget, KChunks};
    use crate::util::bytes_in;

    fn tick() -> impl FnMut() -> bool {
        let mut spent = false;
        move || core::mem::replace(&mut spent, true)
    }

    fn compile(doc: &mut Doc<'_>) -> Result<Program, QueryFail> {
        let mut filter = Filter::new(doc.options.filter, doc)?;
        for _ in 0..4096 {
            if let Some(program) = filter.poll(doc, tick())? { return Ok(program); }
        }
        Err(QueryFail::Fail(Fail::Input))
    }

    fn stage(root: Value, doc: &mut Doc<'_>, caps: Caps, out: &mut KChunks) -> Result<i32, QueryFail> {
        let mut run = Run::new(compile(doc)?, root, doc, caps);
        for _ in 0..8192 {
            match run.poll(doc, tick())? {
                None => continue,
                Some(Next::End) => return Ok(run.status()),
                Some(Next::Item(value)) => match doc.options.output {
                    Format::Json => y_io::write(value, doc, out)?,
                    Format::Yaml => y_emit::write(value, doc, out)?,
                    _ => return Err(doc.unsupported()),
                }
            }
        }
        Err(QueryFail::Fail(Fail::Input))
    }

    // Use Y6 to acquire the real file or stdin. Exercise the filter one tick
    // at a time and publish only a complete, successfully staged test result.
    struct Probe {
        args: Vec<KBytes>,
        scanner: Scanner,
        input: y_io::Input,
        meter: Meter,
    }

    impl Probe {
        fn check(&mut self, ctx: &mut CmdCtx<'_>, reply: Option<Outcome<'_>>) -> Result<CmdPoll, QueryFail> {
            let options = match self.scanner.poll(&self.args, &mut self.meter, || ctx.should_yield())? {
                Scan::Yield => return Ok(CmdPoll::Yield),
                Scan::Ready(options) => options,
                _ => return Err(QueryFail::Fail(Fail::Input)),
            };
            if let Some(p) = self.input.poll(ctx, reply, &options, &mut self.meter)? { return Ok(p); }
            let mut values = Values::new_in(ctx.live_budget());
            let mut csv = Csv::new(ctx.limits());
            let mut doc = Doc { options: &options, values: &mut values, meter: &mut self.meter, csv: &mut csv };
            let root = match self.input.document() {
                None => Value::Null,
                Some(src) if options.input == Format::Json => y_io::read(src, &mut doc)?,
                Some(src) => y_yaml::read(src, &mut doc)?,
            };
            let mut out = KChunks::new_in(ctx.live_budget());
            let code = stage(root, &mut doc, Caps::of_limits(ctx.limits()), &mut out)?;
            for chunk in out.chunks() { ctx.stdout(chunk).map_err(QueryFail::Fail)?; }
            Ok(CmdPoll::Done(code))
        }
    }

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, reply: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let mut diag = match self.check(ctx, reply) {
                Ok(poll) => return Ok(poll),
                Err(error) => Diagnostic::new(error)?,
            };
            for _ in 0..128 {
                match diag.poll(&mut self.meter, tick()) {
                    Ok(None) => continue,
                    Ok(Some((code, parts))) => {
                        support::write_stderr_parts(ctx, &parts)?;
                        return Ok(CmdPoll::Done(code));
                    }
                    Err(QueryFail::Fail(fail)) => return Err(fail),
                    Err(_) => return Err(Fail::Input),
                }
            }
            Err(Fail::Input)
        }
    }

    fn args(script: &[u8], budget: &Budget) -> Result<Vec<KBytes>, String> {
        // These fixtures quote whole filters with single quotes.
        let script = script.strip_prefix(b"yq ").ok_or("command")?;
        let mut words = Vec::new();
        for (at, piece) in script.split(|&b| b == b'\'').enumerate() {
            if at % 2 == 1 {
                words.push(bytes_in(piece, budget).map_err(|_| "filter")?);
            } else {
                for word in piece.split(|&b| b == b' ').filter(|s| !s.is_empty()) {
                    words.push(bytes_in(word, budget).map_err(|_| "argument")?);
                }
            }
        }
        Ok(words)
    }

    fn drain(f: &mut Fiber, stderr: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        f.drain_output(stderr, 65536, |chunk| bytes.extend_from_slice(chunk));
        bytes
    }

    #[test]
    fn late_error_discards_all_results() -> TRes {
        let mut f = fiber_with(0, &[], |_| Ok(()))?;
        let b = f.live_budget();
        let probe = Probe { args: args(br#"yq -n '1, error("boom")'"#, b)?,
            scanner: Scanner::default(), input: y_io::Input::new(b),
            meter: Meter::new(Caps::of_limits(&f.shell.lim), b) };
        chk(run_frame(&mut f, probe, 1)?.0 == 5, "raised error status")?;
        chk(drain(&mut f, false).is_empty(), "partial output")?;
        chk(drain(&mut f, true) == b"yq: parse error: boom\n", "raised error message")
    }
}
