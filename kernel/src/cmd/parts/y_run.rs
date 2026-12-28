//! L15b-1 S5. The caller decodes the document (including any slurp array)
//! and stages each returned root with its chosen writer before requesting more.
use super::y_format::Doc;
use crate::cmd::cmd_jq::{EnvStep, Environment};
use crate::cmd::jq_core::query::{Parser, Program};
use crate::cmd::jq_core::{Caps, Eval, Meter, Next, QueryFail, Value};
use crate::cmd::{support, CmdCtx};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{KBytes, KVec};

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
        doc.meter.string(source.len() as u64)?;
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
    environment: Option<Environment>,
    results: Option<KVec<Value>>,
    cursor: usize,
    limit: u64,
    total: u64,
    status: i32,
}

impl Run {
    pub(crate) fn new(program: Program, root: Value, doc: &Doc<'_>, caps: Caps) -> Self {
        let mut eval = Eval::new(doc.values.budget());
        eval.begin(program.root, root);
        Self { program, eval, environment: Some(Environment::new(false)), results: None, cursor: 0, limit: caps.elements, total: 0,
            status: i32::from(doc.options.flags.exit_status) }
    }

    pub(crate) fn prepare(&mut self, doc: &mut Doc<'_>, ctx: &mut CmdCtx<'_>) -> Result<bool, QueryFail> {
        if let Some(environment) = &mut self.environment {
            match environment.step(ctx, Some(&self.program), &mut self.eval, doc.values, doc.meter)? {
                EnvStep::More => return Ok(false),
                EnvStep::Clock => return Err(Fail::Input.into()),
                EnvStep::Ready => self.environment = None,
            }
        }
        Ok(true)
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
                let total = self.total.saturating_add(batch.len() as u64);
                if total > self.limit {
                    return Err(QueryFail::Fail(support::build_limit(doc.values.budget(), b"yq",
                        b"query result element", self.limit, false, "maxQueryElements", false)));
                }
                self.total = total;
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
    use crate::cmd::diff::input::tests::{chk, fiber_with, run_frame, wf, TRes};
    use crate::cmd::jq_core::{JsonMode, Reader, Values};
    use crate::cmd::{CmdCtx, CmdFrame, CmdPoll};
    use crate::fiber::{Fiber, Outcome};
    use crate::limits::Resolved;
    use crate::mem::{Budget, KChunks, LimitId};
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

    type Check<T> = Result<T, String>;

    fn field(values: &mut Values, object: Value, name: &[u8]) -> Check<Value> {
        let Value::Object(id) = object else { return Err("fixture object".into()) };
        let key = values.try_text(name, name.len() as u32).map_err(|_| "field name")?;
        Ok(values.object_get(id, key).unwrap_or(Value::Missing))
    }

    fn text(values: &mut Values, object: Value, name: &[u8]) -> Check<Vec<u8>> {
        match field(values, object, name)? {
            Value::Text(id) => Ok(values.text(id).to_vec()),
            Value::Missing if name == b"stdin" => Ok(Vec::new()),
            _ => Err("fixture text".into()),
        }
    }

    fn steps(src: &[u8], values: &mut Values, meter: &mut Meter) -> Check<(Value, Vec<Value>)> {
        let mut reader = Reader::new(src, JsonMode::Single, values.budget()).map_err(|_| "reader")?;
        let Ok(Next::Item(root)) = reader.next(values, meter) else { return Err("fixture".into()) };
        let Value::Array(id) = field(values, root, b"steps")? else { return Err("steps".into()) };
        Ok((root, values.array(id).to_vec()))
    }

    struct Sample {
        script: Vec<u8>,
        stdin: Vec<u8>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        exit: Value,
    }

    fn replay(case: &[u8], snap: &[u8]) -> TRes {
        let mut files = Vec::new();
        let mut samples = Vec::new();
        // Finish decoding before fiber_with resets the per-test allocation account.
        {
            crate::mem::testing::reset(1 << 30);
            let budget = Budget::root(LimitId(40), 1 << 40).map_err(|_| "budget")?;
            let mut values = Values::new_in(&budget);
            let mut meter = Meter::new(Caps::of_limits(&Resolved::of_profile(0)), &budget);
            let (root, inputs) = steps(case, &mut values, &mut meter)?;
            let (_, expected) = steps(snap, &mut values, &mut meter)?;
            if let Value::Object(id) = field(&mut values, root, b"files")? {
                let mut keys = KVec::new_in(&budget);
                values.keys_in_order(id, &mut keys, &mut meter).map_err(|_| "file keys")?;
                for &key in keys.as_slice() {
                    let Some(Value::Text(body)) = values.object_get(id, key) else { return Err("file".into()) };
                    files.push((values.text(key).to_vec(), values.text(body).to_vec()));
                }
            }
            chk(inputs.len() == expected.len() && !inputs.is_empty(), "step count")?;
            for (input, step) in inputs.into_iter().zip(expected) {
                samples.push(Sample {
                    script: text(&mut values, input, b"script")?,
                    stdin: text(&mut values, input, b"stdin")?,
                    stdout: text(&mut values, step, b"stdout")?,
                    stderr: text(&mut values, step, b"stderr")?,
                    exit: field(&mut values, step, b"exitCode")?,
                });
            }
        }
        for sample in samples {
            for fuel in [1, 10000] {
                let mut f = fiber_with(0, &[], |v| {
                    for (path, src) in &files { wf(v, path, src)?; }
                    Ok(())
                })?;
                f.stdin.try_append(&sample.stdin).map_err(|_| "stdin")?;
                let b = f.live_budget();
                let probe = Probe { args: args(&sample.script, b)?,
                    scanner: Scanner::default(), input: y_io::Input::new(b),
                    meter: Meter::new(Caps::of_limits(&f.shell.lim), b) };
                let code = run_frame(&mut f, probe, fuel)?.0;
                chk(sample.exit == Value::Num(f64::from(code)) && sample.stdout == drain(&mut f, false)
                    && sample.stderr == drain(&mut f, true), &String::from_utf8_lossy(&sample.script))?;
            }
        }
        Ok(())
    }

    #[test]
    fn query_snapshot() -> TRes {
        replay(include_bytes!("../../../../test/cases/l15b1-s5/09-query.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s5/09-query.snap.json"))
    }

    #[test]
    fn files_snapshot() -> TRes {
        replay(include_bytes!("../../../../test/cases/l15b1-s5/10-files.case.json"),
            include_bytes!("../../../../test/cases/l15b1-s5/10-files.snap.json"))
    }

    fn session(script: &[u8], set: impl FnOnce(&mut Caps),
        check: impl FnOnce(&mut Doc<'_>, Caps) -> TRes) -> TRes
    {
        let f = fiber_with(0, &[], |_| Ok(()))?;
        let b = f.live_budget();
        let mut caps = Caps::of_limits(&f.shell.lim);
        set(&mut caps);
        let mut meter = Meter::new(caps, b);
        let argv = args(script, b)?;
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&argv, &mut meter, || false)
            else { return Err("scan".into()) };
        let mut values = Values::new_in(b);
        let mut csv = Csv::new(&f.shell.lim);
        check(&mut Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv }, caps)
    }

    #[test]
    fn mixed_stream_status_and_output_cap() -> TRes {
        let expected = b"null\n0\nfalse\n";
        for extra in [0, 1] {
            session(b"yq -ne 'null, 0, false'", |c| c.output = expected.len() as u64 - extra, |doc, caps| {
                let mut out = KChunks::new_in(doc.values.budget());
                match stage(Value::Null, doc, caps, &mut out) {
                    Ok(0) if extra == 0 => chk(out.chunks().flatten().eq(expected.iter()), "result order"),
                    Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxOutputSize", .. })) if extra == 1 =>
                        chk(out.len() <= caps.output, "staging exceeded cap"),
                    _ => Err("mixed output cap or status".into()),
                }
            })?;
        }
        session(b"yq -ne 'reduce (1,2) as $x (1; empty)'", |_| {}, |doc, caps| {
            let mut out = KChunks::new_in(doc.values.budget());
            chk(matches!(stage(Value::Null, doc, caps, &mut out), Ok(1)) && out.len() == 0, "missing result")
        })
    }

    #[test]
    fn reuse_filter_without_replaying_results_or_resetting_limits() -> TRes {
        session(b"yq -e .", |c| c.elements = 3, |doc, caps| {
            let mut filter = Filter::new(doc.options.filter, doc).map_err(|_| "parser")?;
            chk(matches!(filter.poll(doc, || true), Ok(None)), "parser fuel")?;
            let Ok(Some(program)) = filter.poll(doc, || false) else { return Err("compile".into()) };
            let mut run = Run::new(program, Value::Null, doc, caps);
            for (root, status) in [(Value::Null, 1), (Value::Num(0.), 0), (Value::Bool(false), 0)] {
                if root != Value::Null { run.begin(root); }
                chk(matches!(run.poll(doc, || true), Ok(None)), "eval fuel")?;
                let mut item = None;
                let mut ended = false;
                for _ in 0..16 {
                    match run.poll(doc, tick()) {
                        Ok(None) => continue,
                        Ok(Some(Next::Item(v))) if item.is_none() => item = Some(v),
                        Ok(Some(Next::End)) => { ended = true; break; }
                        _ => return Err("stream error or duplicated item".into()),
                    }
                }
                chk(ended && item == Some(root) && run.status() == status, "stream state")?;
            }
            run.begin(Value::Null);
            chk(matches!(run.poll(doc, || false),
                Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxQueryElements", .. }))), "aggregate cap")
        })
    }

    #[test]
    fn terminal_limits_escape_query_and_diagnostic() -> TRes {
        for (limit, cap) in [("maxQueryTokens", 1), ("maxJqIterations", 1), ("maxStringLength", 3)] {
            session(b"yq 'try (1, 2) catch 3'", |c| match limit {
                "maxQueryTokens" => c.tokens = cap,
                "maxJqIterations" => c.iterations = cap,
                _ => c.string = cap,
            }, |doc, caps| {
                let mut out = KChunks::new_in(doc.values.budget());
                let Err(err) = stage(Value::Null, doc, caps, &mut out) else { return Err(limit.into()) };
                chk(matches!(Diagnostic::new(err), Err(Fail::CmdLimit { limit: name, .. }) if name == limit)
                    && out.len() == 0, limit)
            })?;
        }
        Ok(())
    }

    #[test]
    fn interrupted_stream_drops_unpublished_results() -> TRes {
        session(b"yq '1, 2, 3'", |_| {}, |doc, caps| {
            let program = compile(doc).map_err(|_| "compile")?;
            let budget = doc.values.budget().clone();
            let allocated = budget.used();
            {
                let mut run = Run::new(program, Value::Null, doc, caps);
                let mut out = KChunks::new_in(&budget);
                let Ok(Some(Next::Item(first))) = run.poll(doc, || false)
                    else { return Err("first result".into()) };
                y_emit::write(first, doc, &mut out).map_err(|_| "stage")?;
                chk(matches!(run.poll(doc, || true), Ok(None)), "pause before next result")?;
                chk(out.chunks().flatten().eq(b"1\n".iter()), "staged only first")?;
                // Cancellation drops the run and its staged sink here, before Y6 publication.
            }
            chk(budget.used() <= allocated, "retained stream or staging buffer")
        })
    }

    #[test]
    fn diagnostics_resume_across_marker_and_payload_boundaries() -> TRes {
        session(b"yq .", |_| {}, |doc, _| {
            for (offset, expected) in [(BYTE_CHUNK - 3, 3), (BYTE_CHUNK * 2, 3), (0, 5)] {
                let mut data = vec![b'x'; BYTE_CHUNK * 4];
                if offset > 0 { data.splice(offset..offset, b"Unknown function".iter().copied()); }
                data.push(b'\n');
                let bytes = bytes_in(&data, doc.values.budget()).map_err(|_| "detail")?;
                let mut diag = Diagnostic::new(QueryFail::Raise(bytes, Value::Null)).map_err(|_| "raised")?;
                chk(matches!(diag.poll(doc.meter, || true), Ok(None)), "paused diagnostic")?;
                let mut done = false;
                for _ in 0..8 {
                    let Some((code, [prefix, body, lf])) = diag.poll(doc.meter, tick()).map_err(|_| "message")?
                        else { continue };
                    let want: &[u8] = if expected == 3 { b"yq: error: " } else { b"yq: parse error: " };
                    chk(code == expected && prefix == want && body == data && lf == b"\n", "diagnostic")?;
                    done = true;
                    break;
                }
                chk(done, "diagnostic did not advance")?;
            }
            Ok(())
        })
    }
}
