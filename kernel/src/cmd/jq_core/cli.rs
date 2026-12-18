//! Invocation state for the jq command. File operands are argv indices until their read phase.
use super::jq_core::{ArrayId, Caps, Eval, JsonMode, Meter, Next, ObjectId, QueryFail,
    Reader, Style, TextId, Value, Values, Writer, query::Program};
use crate::cmd::{support::{self, utf8}, CmdCtx, CmdFrame, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits::I_INPUT_BYTES;
use crate::mem::{KBytes, KChunks, KVec, MemError};

impl From<Fail> for QueryFail {
    fn from(fail: Fail) -> Self { Self::Fail(fail) }
}

type Step = Result<Option<CmdPoll>, QueryFail>;

#[derive(Clone, Copy)]
enum Phase { Scan, Acquire, Copy, Decode, Compile, Environment, Evaluate, Render, Flush }

struct Job {
    phase: Phase,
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
        phase: Phase::Scan, argv, filter: None, positionals: None, bundle: 0, style,
        null: false, raw: false, slurp: false, exit: false, truthy: false,
        named: values.try_object()?, positional: values.try_array()?,
        bindings: KVec::new_in(b), files: KVec::new_in(b), binding: true, index: 0,
        read: None, aggregate: 0, sources: KVec::new_in(b), offset: 0,
        buffer: KBytes::new_in(b), scan: utf8::Utf8Scan::new(), line: KBytes::new_in(b),
        reader: None, array: None, program: None, values,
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
        self.index += 1;
        if word.starts_with(b"-") && word != b"-" && !word.starts_with(b"--") {
            let at = self.bundle.max(1);
            opt = word.get(at..=at).unwrap_or_default();
            if at + 1 < word.len() {
                self.bundle = at + 1;
                self.index = i;
            } else {
                self.bundle = 0;
            }
            if !matches!(opt, b"R"|b"r"|b"c"|b"e"|b"s"|b"n"|b"j"|b"a"|b"S"|b"C"|b"M") {
                return Ok(Some(support::invalid_bundle_opt(ctx, "jq", word.get(at..).unwrap_or_default())?));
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
