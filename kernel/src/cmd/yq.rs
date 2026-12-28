use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec};
use super::jq_core::{self, Caps, Meter, Next, QueryFail, Value, Values};
use super::parts::{y_emit::YamlWriter, y_format::{Csv, Doc, Format, Scan, Scanner},
    y_io::{Input, JsonReader, JsonWriter, Output}, y_run::{Diagnostic, Run}, y_yaml::YamlReader};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::mem::{KBytes, KChunks, KVec};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "yq", kind: CommandKind::Standard, flags: &["-o", "-i", "-r", "-c", "-s"], start,
}];

enum Phase {
    Acquire, DecodeYaml(YamlReader), DecodeJson(JsonReader), Compile(Value),
    Evaluate, EmitYaml(YamlWriter), EmitJson(Value, JsonWriter), Publish, Help(u64), Error(Diagnostic),
}

struct Job {
    argv: KVec<KBytes>,
    scanner: Scanner,
    input: Input,
    phase: Phase,
    values: Values,
    meter: Meter,
    csv: Csv,
    filter_at: usize,
    filter_units: u64,
    run: Option<Run>,
    staged: KChunks,
    output: Output,
}

fn start(ctx: &mut CmdCtx<'_>, argv: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let b = ctx.live_budget();
    let job = Job {
        argv, scanner: Scanner::default(), input: Input::new(b), phase: Phase::Acquire,
        values: Values::new_in(b), meter: Meter::new(Caps::of_limits(ctx.limits()), b),
        csv: Csv::new(ctx.limits()), filter_at: 0, filter_units: 0, run: None, staged: KChunks::new_in(b), output: Output::default(),
    };
    finish_frame(ctx, job)
}

// Keep each resumable adapter out of the frame dispatch loop.
#[inline(never)]
fn scan<'a>(scanner: &mut Scanner, args: &'a [KBytes], meter: &mut Meter,
    ctx: &CmdCtx<'_>, ready: bool) -> Result<Scan<'a>, QueryFail> {
    // Once acquisition completes, only rebuild the borrowed option views.
    if ready { scanner.poll(args, meter, || false) }
    else { scanner.poll(args, meter, || ctx.should_yield()) }
}

#[inline(never)]
fn acquire(input: &mut Input, ctx: &mut CmdCtx<'_>, reply: Option<Outcome<'_>>,
    doc: &mut Doc<'_>) -> Result<Option<CmdPoll>, QueryFail> {
    input.poll(ctx, reply, doc.options, doc.meter)
}

#[inline(never)]
fn publish(output: &mut Output, ctx: &mut CmdCtx<'_>, reply: Option<Outcome<'_>>,
    doc: &mut Doc<'_>, staged: &KChunks) -> Result<CmdPoll, QueryFail> {
    output.poll(ctx, reply, doc.options, doc.meter, staged)
}

#[inline(never)]
fn json(reader: &mut JsonReader, input: &[u8], doc: &mut Doc<'_>,
    ctx: &CmdCtx<'_>) -> Result<Option<Value>, QueryFail> {
    reader.poll(input, doc, || ctx.should_yield())
}

#[inline(never)]
fn yaml_out(writer: &mut YamlWriter, doc: &mut Doc<'_>, out: &mut KChunks,
    ctx: &CmdCtx<'_>) -> Result<bool, QueryFail> {
    writer.poll(doc, out, || ctx.should_yield())
}

#[inline(never)]
fn json_out(writer: &mut JsonWriter, root: Value, doc: &mut Doc<'_>, out: &mut KChunks,
    ctx: &CmdCtx<'_>) -> Result<bool, QueryFail> {
    writer.poll(root, doc, out, || ctx.should_yield())
}

#[inline(never)]
fn evaluate(run: &mut Run, doc: &mut Doc<'_>, ctx: &mut CmdCtx<'_>,
    _out: &mut KChunks) -> Result<Option<Phase>, QueryFail> {
    if !run.prepare(doc, ctx)? { return Ok(Some(Phase::Evaluate)); }
    Ok(Some(match run.poll(doc, || ctx.should_yield())? {
        None => return Ok(None),
        Some(Next::End) => Phase::Publish,
        Some(Next::Item(v)) => match doc.options.output {
            Format::Yaml => {
                // Open the result before moving its cursor into the suspended frame.
                let mut writer = YamlWriter::new(v, doc);
                let mut spent = false;
                if writer.poll(doc, _out, || core::mem::replace(&mut spent, true) || ctx.should_yield())? {
                    Phase::Evaluate
                } else {
                    Phase::EmitYaml(writer)
                }
            }
            Format::Json => Phase::EmitJson(v, JsonWriter::new(v, doc)),
            #[cfg(y_xt)]
            f @ (Format::Xml | Format::Toml) => {
                super::parts::y_xt::write(f, v, doc, _out)?;
                Phase::Evaluate
            }
            #[cfg(y_ic)]
            f @ (Format::Ini | Format::Csv) => {
                super::parts::y_ic::write(f, v, doc, _out)?;
                Phase::Evaluate
            }
            #[cfg(not(all(y_ic, y_xt)))]
            _ => return Err(doc.unsupported()),
        },
    }))
}

// YAML collects documents in its reader. Other formats supply one root, even
// when that root is already an array. -n bypasses the document stream.
#[inline(never)]
fn single(value: Value, doc: &mut Doc<'_>) -> Result<Phase, QueryFail> {
    if !doc.options.flags.slurp || doc.options.flags.null_input {
        return Ok(Phase::Compile(value));
    }
    doc.meter.depth(1)?;
    let id = doc.values.try_array()?;
    if doc.options.input != Format::Yaml {
        doc.meter.member(true, 0)?;
        doc.values.try_push(id, value)?;
    }
    Ok(Phase::Compile(Value::Array(id)))
}

// Outlined so the format arms stay out of Job::step (r6).
#[inline(never)]
fn decode(doc: &mut Doc<'_>, caps: Caps, input: Option<&[u8]>) -> Result<Phase, QueryFail> {
    match (input, doc.options.input) {
        (None, _) => single(Value::Null, doc),
        (_, Format::Yaml) => Ok(Phase::DecodeYaml(YamlReader::new(doc, caps))),
        (_, Format::Json) => Ok(Phase::DecodeJson(JsonReader::default())),
        #[cfg(y_xt)]
        (Some(src), f @ (Format::Xml | Format::Toml)) => {
            single(super::parts::y_xt::read(f, src, doc)?, doc)
        }
        #[cfg(y_ic)]
        (Some(src), f @ (Format::Ini | Format::Csv)) => {
            single(super::parts::y_ic::read(f, src, doc)?, doc)
        }
        #[cfg(not(all(y_ic, y_xt)))]
        _ => Err(doc.unsupported()),
    }
}

#[inline(never)]
fn compile(root: Value, doc: &mut Doc<'_>, ctx: &CmdCtx<'_>, at: &mut usize,
    units: &mut u64) -> Result<Option<Run>, QueryFail> {
    // Like JsonReader, prepay the borrowed source in fuel-sized chunks.
    while *at < doc.options.filter.len() {
        if ctx.should_yield() { return Ok(None); }
        let rest = doc.options.filter.get(*at..).ok_or(Fail::Input)?;
        let mut n = rest.len().min(BYTE_CHUNK);
        doc.meter.charge(n as u64)?;
        while rest.get(n).is_some_and(|b| b & 0xc0 == 0x80) && n > BYTE_CHUNK - 3 {
            n -= 1;
        }
        *units += support::utf8::utf16_len(rest.get(..n).ok_or(Fail::Input)?);
        doc.meter.string(*units)?;
        *at += n;
    }
    if ctx.should_yield() { return Ok(None); }
    let program = jq_core::parse(doc.options.filter, doc.values, doc.meter)?;
    Ok(Some(Run::new(program, root, doc, Caps::of_limits(ctx.limits()))))
}

#[inline(never)]
fn diagnostic(d: &mut Diagnostic, meter: &mut Meter, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, QueryFail> {
    let Some((code, parts)) = d.poll(meter, || ctx.should_yield())?
        else { return Ok(CmdPoll::Yield) };
    support::write_stderr_parts(ctx, &parts)?;
    Ok(CmdPoll::Done(code))
}

impl Job {
    #[inline(never)]
    fn step(&mut self, ctx: &mut CmdCtx<'_>, reply: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, QueryFail> {
        if let Phase::Help(pos) = &mut self.phase {
            return Ok(Some(support::flush_chunks(ctx, &self.staged, pos)?));
        }
        if let Phase::Error(d) = &mut self.phase {
            return diagnostic(d, &mut self.meter, ctx).map(Some);
        }
        let ready = !matches!(self.phase, Phase::Acquire);
        let mut options = match scan(&mut self.scanner, &self.argv, &mut self.meter, ctx, ready)? {
            Scan::Ready(options) => options,
            Scan::Help => {
                jq_core::emit::put(&mut self.staged, &mut self.meter, HELP.as_bytes())?;
                support::check_out_len(ctx, "yq", self.staged.len())?;
                self.phase = Phase::Help(0);
                return Ok(None);
            }
            Scan::Yield => return Ok(Some(CmdPoll::Yield)),
            Scan::Error(code, parts) => {
                support::write_stderr_parts(ctx, &parts)?;
                return Ok(Some(CmdPoll::Done(code)));
            }
        };
        // The scanner still requires a file for -i, but -n never opens it.
        if options.flags.null_input {
            options.flags.inplace = false;
        }
        // Front matter is one YAML document, even with -s, -p or a format suffix.
        if options.flags.front_matter {
            options.input = Format::Yaml;
            options.flags.slurp = false;
        }
        let caps = Caps::of_limits(ctx.limits());
        let mut doc = Doc { options: &options, values: &mut self.values, meter: &mut self.meter, csv: &mut self.csv };
        let pause = || ctx.should_yield();
        self.phase = match &mut self.phase {
            Phase::Acquire => {
                if let Some(p) = acquire(&mut self.input, ctx, reply, &mut doc)? { return Ok(Some(p)); }
                decode(&mut doc, caps, self.input.document())?
            }
            Phase::DecodeYaml(reader) => {
                let input = self.input.document().ok_or(Fail::Input)?;
                let Some(v) = reader.poll(input, &mut doc, pause)? else { return Ok(Some(CmdPoll::Yield)) };
                Phase::Compile(v)
            }
            Phase::DecodeJson(reader) => {
                let input = self.input.document().ok_or(Fail::Input)?;
                let Some(v) = json(reader, input, &mut doc, ctx)? else { return Ok(Some(CmdPoll::Yield)) };
                single(v, &mut doc)?
            }
            Phase::Compile(root) => {
                let Some(run) = compile(*root, &mut doc, ctx, &mut self.filter_at, &mut self.filter_units)?
                    else { return Ok(Some(CmdPoll::Yield)) };
                self.run = Some(run);
                Phase::Evaluate
            }
            Phase::Evaluate => {
                let run = self.run.as_mut().ok_or(Fail::Input)?;
                let Some(next) = evaluate(run, &mut doc, ctx, &mut self.staged)? else { return Ok(Some(CmdPoll::Yield)) };
                next
            }
            Phase::EmitYaml(writer) => {
                if !yaml_out(writer, &mut doc, &mut self.staged, ctx)? { return Ok(Some(CmdPoll::Yield)); }
                Phase::Evaluate
            }
            Phase::EmitJson(root, writer) => {
                if !json_out(writer, *root, &mut doc, &mut self.staged, ctx)? { return Ok(Some(CmdPoll::Yield)); }
                Phase::Evaluate
            }
            Phase::Publish => {
                let poll = publish(&mut self.output, ctx, reply, &mut doc, &self.staged)?;
                return Ok(Some(match poll {
                    CmdPoll::Done(0) => CmdPoll::Done(self.run.as_ref().ok_or(Fail::Input)?.status()),
                    other => other,
                }));
            }
            Phase::Error(_) | Phase::Help(_) => return Err(Fail::Input.into()),
        };
        Ok(None)
    }
}

impl CmdFrame for Job {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut reply: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if reply.is_none() && ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            match self.step(ctx, reply.take()) {
                Ok(Some(p)) => return Ok(p),
                Ok(None) => {}
                Err(e) => self.phase = Phase::Error(Diagnostic::new(e)?),
            }
        }
    }
}

const HELP: &str = "yq - command-line YAML/XML/INI/CSV/TOML processor\n\nUsage: yq [OPTIONS] [FILTER] [FILE]\n\nDescription:\n  yq uses jq-style expressions to query and transform data in various formats.\n  Supports YAML, JSON, XML, INI, CSV, and TOML with automatic format conversion.\n\n  EXAMPLES:\n    # Extract a value from YAML\n    yq '.name' config.yaml\n    yq '.users[0].email' data.yaml\n\n    # Filter arrays\n    yq '.items[] | select(.active == true)' data.yaml\n    yq '[.users[] | select(.age > 30)]' users.yaml\n\n    # Transform data\n    yq '.users | map({name, email})' data.yaml\n    yq '.items | sort_by(.price) | reverse' products.yaml\n\n    # Modify file in-place\n    yq -i '.version = \"2.0\"' config.yaml\n\n    # Read JSON, output YAML\n    yq -p json '.' config.json\n\n    # Read YAML, output JSON\n    yq -o json '.' config.yaml\n    yq -o json -c '.' config.yaml  # compact JSON\n\n    # Parse TOML config files\n    yq '.package.name' Cargo.toml\n    yq -o json '.' pyproject.toml\n\n    # Parse XML (attributes use +@ prefix, text uses +content)\n    yq -p xml '.root.items.item[].name' data.xml\n    yq -p xml '.root.user[\"+@id\"]' data.xml  # XML attributes\n\n    # Parse INI config files\n    yq -p ini '.database.host' config.ini\n    yq -p ini '.server' config.ini -o json\n\n    # Parse CSV/TSV (auto-detects delimiter)\n    yq -p csv '.[0].name' data.csv\n    yq '.[0].name' data.tsv              # auto-detected as CSV\n    yq -p csv '[.[] | select(.category == \"A\")]' data.csv\n\n    # Extract front-matter from markdown/content files\n    yq --front-matter '.title' post.md\n\n    # Convert between formats\n    yq -p json -o csv '.users' data.json   # JSON to CSV\n    yq -p csv -o yaml '.' data.csv         # CSV to YAML\n    yq -p ini -o json '.' config.ini       # INI to JSON\n    yq -p xml -o json '.' data.xml         # XML to JSON\n    yq -o toml '.' config.yaml             # YAML to TOML\n\n    # Common jq functions work in yq:\n    yq 'keys' data.yaml                    # get object keys\n    yq 'length' data.yaml                  # array/string length\n    yq '.items | first' data.yaml          # first element\n    yq '.items | last' data.yaml           # last element\n    yq '.nums | add' data.yaml             # sum numbers\n    yq '.nums | min' data.yaml             # minimum\n    yq '.nums | max' data.yaml             # maximum\n    yq '.items | unique' data.yaml         # unique values\n    yq '.items | group_by(.type)' data.yaml\n\nOptions:\n  -p, --input-format=FMT   input format: yaml (default), xml, json, ini, csv, toml\n  -o, --output-format=FMT  output format: yaml (default), json, xml, ini, csv, toml\n  -i, --inplace            modify file in-place\n  -r, --raw-output         output strings without quotes (json only)\n  -c, --compact            compact output (json only)\n  -e, --exit-status        set exit status based on output\n  -s, --slurp              read entire input into array\n  -n, --null-input         don't read any input\n  -j, --join-output        don't print newlines after each output\n  -f, --front-matter       extract and process front-matter only\n  -P, --prettyPrint        pretty print output\n  -I, --indent=N           set indent level (default: 2)\n      --xml-attribute-prefix=STR  XML attribute prefix (default: +@)\n      --xml-content-name=STR  XML text content name (default: +content)\n      --csv-delimiter=CHAR CSV delimiter (default: auto-detect)\n      --csv-header         CSV has header row (default: true)\n      --help               display this help and exit\n";
