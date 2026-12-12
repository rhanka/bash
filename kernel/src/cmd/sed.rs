// `sed` (spec L13 §5): options, script assembly, the resumable frame and all I/O.
use super::sed_core::exec::{Machine, Step};
use super::sed_core::{exec, parse, Program};
use super::support::lines::{LineOut, LineScan, LineStep};
use super::support::{self, Dash, Inputs};
use super::{
    finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KVec, Outcome, VfsAccess,
    VfsPoll, VfsReply,
};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;
use crate::limits::{I_ARRAY_ELEMENTS, I_INPUT_BYTES, I_STRING_LENGTH};
use crate::mem::{KBytes, MemError, TryClone};
use crate::regex::{BreDialect, CompileLimits, CompiledRegex, RegexError, RegexFlags, RegexMode};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "sed",
    kind: CommandKind::Standard,
    flags: &["-n", "-e", "-i", "-E", "-r"],
    start,
}];

const HELP: &str = "sed - stream editor for filtering and transforming text\n\nUsage: sed [OPTION]... {script} [input-file]...\n\nDescription:\n  Commands:\n    s/regexp/replacement/[flags]  substitute\n    d                             delete pattern space\n    p                             print pattern space\n    a\\ text                       append text after line\n    i\\ text                       insert text before line\n    c\\ text                       change (replace) line with text\n    h                             copy pattern space to hold space\n    H                             append pattern space to hold space\n    g                             copy hold space to pattern space\n    G                             append hold space to pattern space\n    x                             exchange pattern and hold spaces\n    n                             read next line into pattern space\n    N                             append next line to pattern space\n    y/source/dest/                transliterate characters\n    =                             print line number\n    l                             list pattern space (escape special chars)\n    b [label]                     branch to label\n    t [label]                     branch on substitution\n    T [label]                     branch if no substitution\n    :label                        define label\n    q                             quit\n    Q                             quit without printing\n\n  Addresses:\n    N                             line number\n    $                             last line\n    /regexp/                      lines matching regexp\n    N,M                           range from line N to M\n    first~step                    every step-th line starting at first\n\nOptions:\n  -n, --quiet, --silent  suppress automatic printing of pattern space\n  -e script              add the script to commands to be executed\n  -f script-file         read script from file\n  -i, --in-place         edit files in place\n  -E, -r, --regexp-extended  use extended regular expressions\n      --help             display this help and exit\n";

enum Phase {
    Scripts,
    Inputs,
    Run,
    Flush,
}

/// A script fragment in argument order: `true` is a text, `false` a file name.
type Part = (bool, KBytes);

struct Frame {
    phase: Phase,
    quiet: bool,
    extended: bool,
    parts: KVec<Part>,
    part_index: usize,
    read: Option<VfsAccess>,
    script: KBytes,
    aggregate: u64,
    positionals: KVec<KBytes>,
    operands: KVec<KBytes>,
    prog: Option<Program>,
    machine: Option<Machine>,
    regexes: KVec<CompiledRegex>,
    inputs: Option<Inputs>,
    scan: Option<LineScan>,
    cur: Option<LineOut>,
    look: Option<LineOut>,
    look_filled: bool,
    written: u64,
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, HELP);
    }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget().clone();
    let mut frame = Frame {
        phase: Phase::Scripts,
        quiet: false,
        extended: false,
        parts: KVec::new_in(&budget),
        part_index: 0,
        read: None,
        script: KBytes::new_in(&budget),
        aggregate: 0,
        positionals: KVec::new_in(&budget),
        operands: KVec::new_in(&budget),
        prog: None,
        machine: None,
        regexes: KVec::new_in(&budget),
        inputs: None,
        scan: None,
        cur: None,
        look: None,
        look_filled: false,
        written: 0,
    };
    if let Some(poll) = frame.options(ctx, &args)? {
        return Ok(poll);
    }
    finish_frame(ctx, frame)
}

impl Frame {
    /// Reads the command line (§5.1) and picks the script operand.
    fn options(&mut self, ctx: &mut CmdCtx<'_>, args: &[KBytes]) -> Result<Option<CmdPoll>, Fail> {
        let mut i = 0;
        while i < args.len() {
            let word = args.get(i).map_or(b"".as_slice(), KBytes::as_slice);
            if word.len() > 1 && word.starts_with(b"--") {
                match word {
                    b"--quiet" | b"--silent" => self.quiet = true,
                    _ => return Ok(Some(support::unknown_option(ctx, "sed", word)?)),
                }
            } else if word.len() > 1 && word.starts_with(b"-") {
                let mut j = 1;
                while let Some(&letter) = word.get(j) {
                    match letter {
                        b'n' => self.quiet = true,
                        b'E' | b'r' => self.extended = true,
                        b'e' | b'f' => {
                            // An `e` or `f` with no next argument adds no fragment; the rest of the
                            // cluster is still read as options (`-e1p` faults on `1`).
                            if let Some(value) = args.get(i + 1) {
                                self.parts.try_push((letter == b'e', value.try_clone()?))?;
                                i += 1;
                            }
                        }
                        _ => {
                            let rest = word.get(j..).unwrap_or(b"");
                            return Ok(Some(support::invalid_bundle_opt(ctx, "sed", rest)?));
                        }
                    }
                    j += 1;
                }
            } else if let Some(value) = args.get(i) {
                self.positionals.try_push(value.try_clone()?)?;
            }
            i += 1;
        }
        self.pick(ctx)
    }

    /// Without `-e` and `-f`, the first operand that is not `-` is the script (§5.1).
    fn pick(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        if self.parts.is_empty() {
            let mut taken = false;
            for value in self.positionals.iter() {
                if !taken && value.as_slice() != b"-" {
                    self.parts.try_push((true, value.try_clone()?))?;
                    taken = true;
                } else {
                    self.operands.try_push(value.try_clone()?)?;
                }
            }
            if !taken {
                return Ok(Some(support::usage_error(ctx, "sed", b"no script specified", 1)?));
            }
        } else {
            for value in self.positionals.iter() {
                self.operands.try_push(value.try_clone()?)?;
            }
        }
        Ok(None)
    }

    /// Reads the `-f` files and assembles the script (§5.1).
    fn step_scripts(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        if let Some(access) = self.read.as_mut() {
            match access.poll(ctx, outcome)? {
                VfsPoll::Pending(poll) => return Ok(Some(poll)),
                VfsPoll::Ready(reply) => {
                    self.read = None;
                    match reply {
                        Ok(VfsReply::Bytes(data)) => {
                            ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64).max(1))?;
                            self.aggregate = self.aggregate.saturating_add(data.len());
                            for chunk in data.chunks() {
                                self.script.try_extend_from_slice(chunk)?;
                            }
                        }
                        Err(Code::TooLarge) => {
                            let max = ctx.limits().vals[I_INPUT_BYTES];
                            return Err(support::limit(ctx, "sed", "aggregate input size", max, true, "maxInputBytes"));
                        }
                        Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
                        _ => return Ok(Some(self.script_error(ctx, self.part_index.saturating_sub(1))?)),
                    }
                }
            }
        }
        while let Some((is_text, value)) = self.parts.get(self.part_index) {
            let is_text = *is_text;
            let value = value.try_clone()?;
            if !self.script.is_empty() {
                self.script.try_push(b'\n')?;
            }
            self.part_index = self.part_index.saturating_add(1);
            if is_text {
                self.script.try_extend_from_slice(value.as_slice())?;
                continue;
            }
            if value.is_empty() || value.contains(&0) {
                return Ok(Some(self.script_error(ctx, self.part_index.saturating_sub(1))?));
            }
            let max = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.aggregate);
            self.read = Some(VfsAccess::read_all(ctx, value.as_slice(), max)?);
            return Ok(None);
        }
        self.prepare(ctx)
    }

    fn script_error(&self, ctx: &mut CmdCtx<'_>, index: usize) -> Result<CmdPoll, Fail> {
        let name = self.parts.get(index).map_or(b"".as_slice(), |(_, n)| n.as_slice());
        support::write_stderr_parts(
            ctx,
            &[b"sed: couldn't open file ", name, b": No such file or directory\n"],
        )?;
        Ok(CmdPoll::Done(1))
    }

    /// `#n` on the first line turns `-n` on (`P-L13-17`), then parses and compiles the program.
    fn prepare(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        if self.script.starts_with(b"#n") && self.script.get(2).map_or(true, |&b| b == b'\n') {
            self.quiet = true;
        }
        let tokens = ctx.limits().vals[I_ARRAY_ELEMENTS];
        let mut prog = match parse::run(self.script.as_slice(), ctx.live_budget(), tokens) {
            Ok(prog) => prog,
            Err(parse::ParseFail::Diag(diag)) => {
                support::write_stderr_parts(ctx, &[b"sed: ", diag.text.as_bytes(), diag.arg.as_slice(), b"\n"])?;
                return Ok(Some(CmdPoll::Done(1)));
            }
            Err(parse::ParseFail::Tokens) => {
                return Err(support::limit(ctx, "sed", "token", tokens, false, "maxArrayElements"));
            }
            Err(parse::ParseFail::Mem(e)) => return Err(Fail::Mem(e)),
        };
        prog.quiet |= self.quiet;
        let mode = if self.extended { RegexMode::Extended } else { RegexMode::Basic(BreDialect::Sed) };
        for (i, pattern) in prog.pats.iter().enumerate() {
            let icase = prog.icase.get(i).copied().unwrap_or(false);
            let flags = RegexFlags {
                ignore_case: icase,
                allow_backrefs: true,
                comma_first_interval: true,
                ..RegexFlags::default()
            };
            match CompiledRegex::compile(pattern.as_slice(), mode, flags, CompileLimits::default(), ctx.live_budget()) {
                Ok(re) => self.regexes.try_push(re)?,
                Err(RegexError::Mem(e)) => return Err(Fail::Mem(e)),
                Err(_) => {
                    support::write_stderr_parts(
                        ctx,
                        &[b"sed: invalid regular expression: ", pattern.as_slice(), b"\n"],
                    )?;
                    return Ok(Some(CmdPoll::Done(1)));
                }
            }
        }
        let empty_re = if prog.needs_empty {
            match CompiledRegex::compile(b"", mode, RegexFlags::default(), CompileLimits::default(), ctx.live_budget()) {
                Ok(re) => {
                    let index = self.regexes.len() as u32;
                    self.regexes.try_push(re)?;
                    index
                }
                Err(RegexError::Mem(e)) => return Err(Fail::Mem(e)),
                Err(_) => u32::MAX,
            }
        } else {
            u32::MAX
        };
        self.machine = Some(Machine::new(ctx, &prog, empty_re)?);
        self.prog = Some(prog);
        self.scan = Some(LineScan::new(ctx.live_budget()));
        let operands = core::mem::replace(&mut self.operands, KVec::new_in(ctx.live_budget()));
        let mut inputs = Inputs::new(ctx, "sed", operands, Dash::Stdin)?;
        inputs.set_repeat_stdin();
        inputs.set_aggregate(self.aggregate);
        self.inputs = Some(inputs);
        self.phase = Phase::Inputs;
        Ok(None)
    }
