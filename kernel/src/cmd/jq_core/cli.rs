//! Invocation state for the jq command. File operands are argv indices until their read phase.
use crate::cmd::jq_core::{self, ArrayId, Caps, Eval, JsonMode, Meter, Next, ObjectId, QueryFail,
    Reader, Style, TextId, Value, Values, Writer, query::{Node, Program, NONE}};
use crate::cmd::{support::{self, utf8}, CmdCtx, CmdFrame, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits::I_INPUT_BYTES;
use crate::mem::{KBytes, KChunks, KVec, MemError};

impl From<Fail> for QueryFail {
    #[inline(never)]
    fn from(fail: Fail) -> Self { Self::Fail(fail) }
}

type Step = Result<Option<CmdPoll>, QueryFail>;

#[derive(Clone, Copy)]
enum Phase { Scan, Acquire, Copy, Decode, Compile, Bind, Environment, Evaluate, Render, Flush }

struct Job {
    phase: Phase,
    after: Phase,
    units: u64,
    argv: KVec<KBytes>,
    filter: Option<usize>,
    positionals: Option<bool>,
    bundle: usize,
    style: Style,
    null: bool,
    raw: bool,
    slurp: bool,
    exit: bool,
    truthy: bool,
    named: ObjectId,
    positional: ArrayId,
    bindings: KVec<usize>,
    files: KVec<usize>,
    binding: bool,
    index: usize,
    read: Option<VfsAccess>,
    aggregate: u64,
    sources: KVec<Option<KChunks>>,
    offset: u64,
    buffer: KBytes,
    scan: utf8::Utf8Scan,
    line: KBytes,
    reader: Option<Reader>,
    array: Option<ArrayId>,
    program: Option<Program>,
    cursor: u64,
    environment: Environment,
    values: Values,
    meter: Meter,
    eval: Eval,
    results: KVec<Value>,
    result: usize,
    count: u64,
    writer: Writer,
    output: KChunks,
    written: u64,
}

pub(super) fn start(ctx: &mut CmdCtx<'_>, argv: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&argv) { return support::help(ctx, HELP); }
    let b = ctx.live_budget();
    let mut values = Values::new_in(b);
    let style = Style::default();
    let frame = Job {
        phase: Phase::Scan, after: Phase::Flush, units: 0, argv, filter: None, positionals: None, bundle: 0, style,
        null: false, raw: false, slurp: false, exit: false, truthy: false,
        named: values.try_object()?, positional: values.try_array()?,
        bindings: KVec::new_in(b), files: KVec::new_in(b), binding: true, index: 0,
        read: None, aggregate: 0, sources: KVec::new_in(b), offset: 0,
        buffer: KBytes::new_in(b), scan: utf8::Utf8Scan::new(), line: KBytes::new_in(b),
        reader: None, array: None, program: None, cursor: 0, environment: Environment::new(true), values,
        meter: Meter::new(Caps::of_limits(ctx.limits()), b), eval: Eval::new(b),
        results: KVec::new_in(b), result: 0, count: 0, writer: Writer::new(style, b),
        output: KChunks::new_in(b), written: 0,
    };
    crate::cmd::finish_frame(ctx, frame)
}

fn error(ctx: &mut CmdCtx<'_>, parts: &[&[u8]]) -> Step {
    support::write_stderr_parts(ctx, parts)?;
    Ok(Some(CmdPoll::Done(2)))
}

fn invalid_json(ctx: &mut CmdCtx<'_>, option: &[u8]) -> Step {
    error(ctx, &[b"jq: invalid JSON text passed to ", option, b"\n"])
}

fn text(values: &mut Values, meter: &mut Meter, s: &[u8]) -> Result<TextId, QueryFail> {
    meter.charge(s.len() as u64)?;
    let units = utf8::utf16_len(s);
    meter.string(units)?;
    Ok(values.try_text(s, units as u32)?)
}

fn put(values: &mut Values, meter: &mut Meter, obj: ObjectId, key: &[u8], v: Value) -> Result<(), QueryFail> {
    let name = text(values, meter, key)?;
    if values.object_get(obj, name).is_none() {
        meter.member(true, values.object_len(obj))?;
    }
    Ok(values.try_set(obj, name, v)?)
}

fn append(values: &mut Values, meter: &mut Meter, id: ArrayId, value: Value) -> Result<(), QueryFail> {
    meter.member(true, values.array(id).len())?;
    Ok(values.try_push(id, value)?)
}

const HELP: &str = "jq - command-line JSON processor\n\nUsage: jq [OPTIONS] FILTER [FILE...]\n\nOptions:\n  -R, --raw-input   read each line as string instead of JSON\n  -r, --raw-output  output strings without quotes\n  -c, --compact-output  compact instead of pretty-printed output\n  -e, --exit-status set exit status based on output\n  -s, --slurp       read entire input into array\n  -n, --null-input  don't read any input\n  -j, --join-output don't print newlines after each output\n  -a, --ascii       force ASCII output\n  -S, --sort-keys   sort object keys\n  -C, --color       colorize output (ignored)\n  -M, --monochrome  monochrome output (ignored)\n      --tab         use tabs for indentation\n      --arg NAME VALUE      bind $NAME to the string VALUE\n      --argjson NAME JSON   bind $NAME to the JSON-decoded value JSON\n      --rawfile NAME FILE   bind $NAME to the raw contents of FILE\n      --slurpfile NAME FILE bind $NAME to the array of JSON values in FILE\n      --args        remaining arguments are string positional args ($ARGS.positional)\n      --jsonargs    remaining arguments are JSON positional args ($ARGS.positional)\n      --help        display this help and exit\n";

impl Job {
    // One word or one short option per turn. A consumed parameter never enters the scanner.
    #[inline(never)]
    fn option(&mut self, ctx: &mut CmdCtx<'_>) -> Step {
        let i = self.index;
        let Some(arg) = self.argv.get(i) else {
            if self.files.is_empty() && !self.null { self.files.try_push(self.argv.len())?; }
            self.index = 0;
            self.phase = Phase::Acquire;
            return Ok(None);
        };
        let word = arg.as_slice();
        let mut opt = word;
        let at = self.bundle.max(1);
        self.index += 1;
        if word.starts_with(b"-") && word != b"-" && !word.starts_with(b"--") {
            opt = word.get(at..=at).unwrap_or_default();
            if at + 1 < word.len() {
                self.bundle = at + 1;
                self.index = i;
            } else {
                self.bundle = 0;
            }
        } else if !word.starts_with(b"--") {
            if word == b"-" {
                if self.positionals.is_none() { self.files.try_push(i)?; }
            } else if self.filter.is_none() {
                self.filter = Some(i);
            } else if let Some(json) = self.positionals {
                return Self::inline(&mut self.values, &mut self.meter, self.named, self.positional, ctx, None, word, json);
            } else {
                self.files.try_push(i)?;
            }
            return Ok(None);
        }
        match opt {
            b"R" | b"--raw-input" => self.raw = true,
            b"r" | b"--raw-output" => self.style.raw = true,
            b"c" | b"--compact-output" => self.style.compact = true,
            b"e" | b"--exit-status" => self.exit = true,
            b"s" | b"--slurp" => self.slurp = true,
            b"n" | b"--null-input" => self.null = true,
            b"j" | b"--join-output" => self.style.join = true,
            b"S" | b"--sort-keys" => self.style.sort = true,
            b"a" | b"--ascii" | b"C" | b"--color" | b"M" | b"--monochrome" => {}
            b"--tab" => self.style.tab = true,
            b"--args" | b"--jsonargs" => self.positionals = Some(opt == b"--jsonargs"),
            b"--arg" | b"--argjson" | b"--rawfile" | b"--slurpfile" => {
                let (Some(key), Some(val)) = (self.argv.get(i + 1), self.argv.get(i + 2)) else {
                    let kind: &[u8] = match opt {
                        b"--arg" => b"value", b"--argjson" => b"text", _ => b"filename",
                    };
                    return error(ctx, &[b"jq: ", opt, b" takes two parameters (e.g. ", opt,
                        b" varname ", kind, b")\n"]);
                };
                self.index += 2;
                if opt.ends_with(b"file") { self.bindings.try_push(i + 2)?; }
                else { return Self::inline(&mut self.values, &mut self.meter, self.named, self.positional, ctx, Some(key), val, opt == b"--argjson"); }
            }
            _ if !word.starts_with(b"--") => {
                let rest = word.get(at..).unwrap_or_default();
                return Ok(Some(support::invalid_bundle_opt(ctx, "jq", rest)?));
            }
            _ => return Ok(Some(support::unknown_option(ctx, "jq", word)?)),
        }
        Ok(None)
    }

    fn inline(v: &mut Values, m: &mut Meter, named: ObjectId, positional: ArrayId, ctx: &mut CmdCtx<'_>, key: Option<&[u8]>, bytes: &[u8], json: bool) -> Step {
        let value = if json {
            m.charge(bytes.len() as u64)?;
            let mut r = Reader::new(bytes, JsonMode::Single, v.budget())?;
            match r.next(v, m) {
                Ok(Next::Item(item)) => item,
                Err(e @ QueryFail::Fail(_)) => return Err(e),
                _ => return invalid_json(ctx, if key.is_some() { b"--argjson" } else { b"--jsonargs" }),
            }
        } else { Value::Text(text(v, m, bytes)?) };
        if let Some(k) = key { put(v, m, named, k, value)?; }
        else { append(v, m, positional, value)?; }
        Ok(None)
    }
}

impl Job {
    fn operand(&self) -> Option<usize> {
        let list = if self.binding { &self.bindings } else { &self.files };
        list.get(self.index).copied()
    }

    // Keep a marker for stdin. Each logical use pays the byte limit but shares the same view.
    #[inline(never)]
    fn acquire(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Step {
        let Some(i) = self.operand().filter(|_| self.binding || !self.null) else {
            self.index = 0;
            self.phase = if self.binding { Phase::Copy } else { Phase::Compile };
            return Ok(None);
        };
        let path = self.argv.get(i).map_or(&b"-"[..], |p| p.as_slice());
        let cap = ctx.limits().vals[I_INPUT_BYTES];
        let left = cap.saturating_sub(self.aggregate);
        let limit = |c: &CmdCtx<'_>| support::limit(c, "jq", "aggregate input size", cap, true, "maxInputBytes");
        let source = if path == b"-" {
            let len = ctx.stdin().len();
            if len > left { return Err(limit(ctx).into()); }
            self.aggregate += len;
            None
        } else {
            let reply = if path.is_empty() || path.contains(&0) {
                Err(Code::NotFound)
            } else {
                let read = match &mut self.read {
                    Some(read) => read,
                    None => self.read.insert(VfsAccess::read_all_metered(ctx, path, left)?),
                };
                match read.poll(ctx, outcome)? {
                    VfsPoll::Pending(p) => return Ok(Some(p)),
                    VfsPoll::Ready(r) => { self.read = None; r }
                }
            };
            match reply {
                Ok(VfsReply::Bytes(b)) if b.len() <= left => {
                    self.aggregate += b.len();
                    Some(b)
                }
                Ok(VfsReply::Bytes(_)) | Err(Code::TooLarge) => return Err(limit(ctx).into()),
                Err(Code::NoSpace) => return Err(MemError::Ceiling.into()),
                _ => return error(ctx, &[b"jq: ", path, b": No such file or directory\n"]),
            }
        };
        self.sources.try_push(source)?;
        self.index += 1;
        Ok(None)
    }

    fn raw_source(&self) -> bool {
        if !self.binding { return self.raw; }
        self.operand().and_then(|i| self.argv.get(i.saturating_sub(2)))
            .is_some_and(|a| a.as_slice() == b"--rawfile")
    }

    #[inline(never)]
    fn copy(&mut self, ctx: &mut CmdCtx<'_>) -> Step {
        let Some(source) = self.sources.get(self.index) else {
            if self.binding {
                self.binding = false;
                self.index = 0;
                self.sources.clear();
                self.phase = Phase::Acquire;
            } else {
                self.phase = Phase::Flush;
                if let Some(id) = self.array.take() {
                    self.begin(Value::Array(id), Phase::Flush);
                } else if self.raw && (self.slurp || !self.line.is_empty()) {
                    let id = text(&mut self.values, &mut self.meter, &self.line)?;
                    self.begin(Value::Text(id), Phase::Flush);
                }
            }
            return Ok(None);
        };
        let data = match source { Some(bytes) => bytes, None => ctx.stdin() };
        let mut chunk = [0; BYTE_CHUNK];
        let n = data.read_at(self.offset, &mut chunk);
        let bytes = chunk.get(..n).unwrap_or_default();
        if n > 0 {
            if self.raw_source() { self.scan.step(bytes); }
            else { self.buffer.try_extend_from_slice(bytes)?; }
            self.offset += n as u64;
            return Ok(None);
        }
        self.offset = 0;
        if self.raw_source() {
            let (_, bom, _) = self.scan.finish(data.len());
            if bom { self.offset = 3; }
        } else {
            self.reader = Some(Reader::new(&self.buffer, JsonMode::Stream, self.values.budget())?);
            self.buffer.clear();
            if self.binding { self.array = Some(self.values.try_array()?); }
        }
        self.phase = Phase::Decode;
        Ok(None)
    }

    fn end_source(&mut self, value: Option<Value>) -> Step {
        if let (Some(item), Some(i)) = (value, self.operand()) {
            if let Some(key) = self.argv.get(i.saturating_sub(1)) {
                put(&mut self.values, &mut self.meter, self.named, key, item)?;
            }
        }
        if let Some(source) = self.sources.get_mut(self.index) { *source = None; }
        self.index += 1;
        self.reader = None;
        self.scan = utf8::Utf8Scan::new();
        self.offset = 0;
        self.phase = Phase::Copy;
        Ok(None)
    }
}

impl Job {
    fn begin(&mut self, item: Value, after: Phase) {
        if let Some(p) = &self.program {
            self.after = after;
            self.phase = Phase::Evaluate;
            self.eval.begin(p.root, item);
        }
    }

    #[inline(never)]
    fn decode(&mut self, ctx: &mut CmdCtx<'_>) -> Step {
        let Some(r) = &mut self.reader else { return self.raw_step(ctx); };
        match r.next(&mut self.values, &mut self.meter) {
            Ok(Next::Item(v)) => match self.array {
                Some(id) => append(&mut self.values, &mut self.meter, id, v)?,
                None => self.begin(v, Phase::Decode),
            },
            Ok(Next::End) => {
                let value = if self.binding { self.array.take().map(Value::Array) } else { None };
                return self.end_source(value);
            }
            Err(e @ QueryFail::Fail(_)) => return Err(e),
            Err(_) if self.binding => return invalid_json(ctx, b"--slurpfile"),
            Err(e) => return Err(e),
        }
        Ok(None)
    }

    // Validate each source independently, then retain just the unfinished line across files.
    fn raw_step(&mut self, ctx: &mut CmdCtx<'_>) -> Step {
        let data = match self.sources.get(self.index) {
            Some(Some(bytes)) => bytes, _ => ctx.stdin(),
        };
        let mut chunk = [0; BYTE_CHUNK];
        let n = data.read_at(self.offset, &mut chunk);
        let valid = self.scan.finish(data.len()).0;
        let mut complete = false;
        for &byte in chunk.get(..n).unwrap_or_default() {
            self.offset += 1;
            if !self.binding && !self.slurp && byte == b'\n' {
                complete = true;
                break;
            }
            if !valid || byte & 0xc0 != 0x80 {
                self.units += if valid && byte >= 0xf0 { 2 } else { 1 };
                self.meter.string(self.units)?;
            }
            if valid || byte < 128 {
                self.line.try_push(byte)?;
            } else {
                self.line.try_extend_from_slice(&[0xc0 | (byte >> 6), 0x80 | (byte & 63)])?;
            }
        }
        if complete || (self.binding && n == 0) {
            let value = Value::Text(self.values.try_text(&self.line, self.units as u32)?);
            self.line.clear();
            self.units = 0;
            if self.binding { return self.end_source(Some(value)); }
            self.begin(value, Phase::Decode);
        } else if n == 0 {
            return self.end_source(None);
        }
        Ok(None)
    }

    #[inline(never)]
    fn evaluate(&mut self, ctx: &mut CmdCtx<'_>) -> Step {
        let Some(program) = &self.program else { return Err(MemError::Overflow.into()); };
        let mut work = 0;
        let poll = self.eval.poll(program, &mut self.values, &mut self.meter, &mut || {
            if ctx.should_yield() { return true; }
            work += 1;
            false
        });
        ctx.charge_work(work)?;
        let Some(results) = poll? else { return Ok(Some(CmdPoll::Yield)); };
        self.count = self.count.saturating_add(results.len() as u64);
        let max = Caps::of_limits(ctx.limits()).elements;
        if self.count > max {
            return Err(support::limit(ctx, "jq", "query result element", max, false, "maxQueryElements").into());
        }
        self.results = results;
        self.result = 0;
        self.phase = Phase::Render;
        Ok(None)
    }

    fn render(&mut self) -> Step {
        let Some(&item) = self.results.get(self.result) else {
            self.phase = self.after;
            return Ok(None);
        };
        if let Next::End = self.writer.poll(item, &self.values, &mut self.meter, &mut self.output)? {
            self.truthy |= !matches!(item, Value::Missing | Value::Bool(false) | Value::Null);
            self.result += 1;
        }
        Ok(None)
    }
}

impl Job {
    #[inline(never)]
    fn compile(&mut self, ctx: &mut CmdCtx<'_>) -> Step {
        let filter = self.filter.and_then(|i| self.argv.get(i)).map_or(&b"."[..], |a| a.as_slice());
        ctx.charge_work((filter.len() as u64).div_ceil(BYTE_CHUNK as u64))?;
        self.meter.string(utf8::utf16_len(filter))?;
        let program = jq_core::parse(filter, &mut self.values, &mut self.meter)?;
        self.writer = Writer::new(self.style, self.values.budget());
        if !self.null && self.slurp && !self.raw { self.array = Some(self.values.try_array()?); }
        self.program = Some(program);
        self.phase = Phase::Bind;
        Ok(None)
    }

    // A lexical binding for each CLI variable lets ordinary patterns shadow its value.
    #[inline(never)]
    fn bind(&mut self) -> Step {
        let Some(p) = self.program.as_mut() else { return Err(MemError::Overflow.into()); };
        let v = &mut self.values;
        if let Some((key, next)) = v.next_key(self.named, self.cursor) {
            self.cursor = next;
            self.buffer.clear();
            self.meter.charge(v.text(key).len() as u64)?;
            self.buffer.try_push(b'$')?;
            self.buffer.try_extend_from_slice(v.text(key))?;
            let name = v.try_text(&self.buffer, v.units(key).saturating_add(1) as u32)?;
            let value = v.object_get(self.named, key).unwrap_or(Value::Null);
            let source = u32::try_from(p.nodes.len()).map_err(|_| MemError::Overflow)?;
            p.nodes.try_push(Node::Literal(value))?;
            p.nodes.try_push(Node::Capture { name, nested: NONE })?;
            p.nodes.try_push(Node::Bind { source, pattern: source + 1, body: p.root, fold: None })?;
            p.root = source + 2;
        } else {
            self.buffer.clear();
            let args = v.try_object()?;
            let positional = v.try_text(b"positional", 10)?;
            let named = v.try_text(b"named", 5)?;
            v.try_set(args, positional, Value::Array(self.positional))?;
            v.try_set(args, named, Value::Object(self.named))?;
            self.eval.args = Some(args);
            self.phase = Phase::Environment;
        }
        Ok(None)
    }

    fn environment(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Step {
        if self.environment.clock == 2 {
            self.eval.now_ms = match outcome {
                Some(Outcome::Clock { wall_ms, .. }) => wall_ms,
                _ => ctx.virt_ms() as i64,
            };
            self.environment.clock = 3;
        }
        match self.environment.step(ctx, self.program.as_ref(), &mut self.eval,
            &mut self.values, &mut self.meter)? {
            EnvStep::More => {}
            EnvStep::Clock => return Ok(Some(CmdPoll::Host(crate::fiber::HostReq::Clock))),
            EnvStep::Ready => {
                if self.null { self.begin(Value::Null, Phase::Flush); }
                else { self.phase = Phase::Copy; }
            }
        }
        Ok(None)
    }
}

pub(crate) enum EnvStep { More, Clock, Ready }

pub(crate) struct Environment {
    inspect: usize,
    index: usize,
    // Search, found, awaiting host reply, or disabled/resolved.
    clock: u8,
}

impl Environment {
    pub(crate) fn new(clock: bool) -> Self {
        Self { inspect: 0, index: 0, clock: if clock { 0 } else { 3 } }
    }

    // Inspect one compiled node or copy one environment entry per command step.
    #[inline(never)]
    pub(crate) fn step(&mut self, ctx: &mut CmdCtx<'_>, program: Option<&Program>,
        eval: &mut Eval, values: &mut Values, meter: &mut Meter)
        -> Result<EnvStep, QueryFail> {
        if eval.env.is_none() || self.clock == 0 {
            if let Some(node) = program.and_then(|p| p.nodes.get(self.inspect)) {
                let wants_env = match node {
                    Node::Variable(id) => values.text(*id) == b"$ENV",
                    Node::Call { name, .. } => match values.text(*name) {
                        b"env" => true,
                        b"now" if self.clock == 0 => { self.clock = 1; false }
                        _ => false,
                    },
                    _ => false,
                };
                if wants_env && eval.env.is_none() {
                    eval.env = Some(values.try_object()?);
                }
                self.inspect = self.inspect.wrapping_add(1);
                return Ok(EnvStep::More);
            }
        }
        if self.clock == 1 {
            if ctx.grants() & crate::shell::G_REAL_CLOCK != 0 {
                self.clock = 2;
                return Ok(EnvStep::Clock);
            }
            eval.now_ms = ctx.virt_ms() as i64;
            self.clock = 3;
        }
        if let Some(obj) = eval.env {
            if let Some((name, value)) = ctx.env().entry(self.index) {
                let id = text(values, meter, &value.value)?;
                put(values, meter, obj, name.bytes(), Value::Text(id))?;
                self.index = self.index.wrapping_add(1);
                return Ok(EnvStep::More);
            }
        }
        Ok(EnvStep::Ready)
    }
}

impl Job {
    fn step(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Step {
        match self.phase {
            Phase::Scan => self.option(ctx),
            Phase::Acquire => self.acquire(ctx, outcome),
            Phase::Copy => self.copy(ctx),
            Phase::Decode => self.decode(ctx),
            Phase::Compile => self.compile(ctx),
            Phase::Bind => self.bind(),
            Phase::Environment => self.environment(ctx, outcome),
            Phase::Evaluate => self.evaluate(ctx),
            Phase::Render => self.render(),
            Phase::Flush => {
                if self.written == 0 { support::check_out_len(ctx, "jq", self.output.len())?; }
                let poll = support::flush_chunks(ctx, &self.output, &mut self.written)?;
                Ok(Some(match poll {
                    CmdPoll::Done(_) => CmdPoll::Done(i32::from(self.exit && !self.truthy)),
                    other => other,
                }))
            }
        }
    }
}

impl CmdFrame for Job {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut reply: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if reply.is_none() && ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            match self.step(ctx, reply.take()) {
                Ok(Some(poll)) => return Ok(poll),
                Ok(None) => {}
                Err(QueryFail::Fail(e)) => return Err(e),
                Err(QueryFail::Parse(msg) | QueryFail::Raise(msg, _)) => {
                    let unknown = msg.starts_with(b"Unknown function: ");
                    let head: &[u8] = if unknown { b"jq: error: " } else { b"jq: parse error: " };
                    support::write_stderr_parts(ctx, &[head, &msg, b"\n"])?;
                    return Ok(CmdPoll::Done(if unknown { 3 } else { 5 }));
                }
            }
        }
    }
}
