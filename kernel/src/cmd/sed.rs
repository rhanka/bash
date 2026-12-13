// `sed` (spec L13 §5): options, script assembly, the resumable frame and all I/O.
use super::sed_core::exec::{Machine, Step};
use super::sed_core::{exec, parse, Program, ReadNext};
use core::mem::ManuallyDrop;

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

/// The buffers a `sed` run owns. The frame keeps them in `ManuallyDrop` and gives them back in
/// `Frame::release`: rule R10 counts one drop glue per owned type, so the boxed frame holds
/// only scalars of its own and releases these by hand.
struct Owned {
    /// Script fragments in argument order, and one flag per fragment: `true` is a text,
    /// `false` a file name.
    frag: KVec<KBytes>,
    texts: KVec<bool>,
    read: Option<VfsAccess>,
    script: KBytes,
    positionals: KVec<KBytes>,
    operands: KVec<KBytes>,
    prog: Program,
    machine: Machine,
    regexes: KVec<CompiledRegex>,
    inputs: Inputs,
    scan: LineScan,
    /// The line that starts the next cycle, with its trailing newline.
    cur: KBytes,
    /// The one-line lookahead; `look_ok` false is the end of input.
    look: KBytes,
}

struct Frame {
    owned: ManuallyDrop<Owned>,
    phase: Phase,
    quiet: bool,
    extended: bool,
    part_index: usize,
    aggregate: u64,
    cur_ok: bool,
    cur_nl: bool,
    look_ok: bool,
    look_nl: bool,
    look_filled: bool,
    /// A cycle is running: a resume continues it instead of starting a new one (§5.4).
    active: bool,
    /// `$` for the running cycle, fixed when it started.
    at_last: bool,
    /// The read the program is waiting for (§5.4).
    pending: ReadNext,
    written: u64,
}

impl Owned {
    /// Moves the lookahead line into the slot the next cycle starts from.
    fn swap_cur_look(&mut self) {
        core::mem::swap(&mut self.cur, &mut self.look);
    }

    /// Moves the current line into the pattern space the cycle owns.
    fn swap_cur_pattern(&mut self) {
        core::mem::swap(&mut self.machine.pattern, &mut self.cur);
    }

    /// Reads one line of the next input.
    fn poll_line(&mut self, ctx: &mut CmdCtx<'_>) -> Result<LineStep, Fail> {
        self.scan.poll_line(ctx, &self.inputs)
    }

    /// Runs the program until the cycle ends.
    fn exec(&mut self, ctx: &mut CmdCtx<'_>, at_last: bool) -> Result<Step, Fail> {
        exec::run(ctx, &mut self.machine, &self.prog, &mut self.regexes, at_last)
    }

    /// `N`: appends the line the frame just read to the pattern space.
    fn append_line(&mut self, ctx: &mut CmdCtx<'_>, line_no: u64, newline: bool) -> Result<(), Fail> {
        exec::append_line(ctx, &mut self.machine, line_no, self.cur.as_slice(), newline)
    }
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, HELP);
    }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget().clone();
    let owned = Owned {
        frag: KVec::new_in(&budget),
        texts: KVec::new_in(&budget),
        read: None,
        script: KBytes::new_in(&budget),
        positionals: KVec::new_in(&budget),
        operands: KVec::new_in(&budget),
        prog: Program::empty(&budget),
        machine: Machine::idle(&budget),
        regexes: KVec::new_in(&budget),
        inputs: Inputs::new(ctx, "sed", KVec::new_in(&budget), Dash::Stdin)?,
        scan: LineScan::new(&budget),
        cur: KBytes::new_in(&budget),
        look: KBytes::new_in(&budget),
    };
    let mut frame = Frame {
        owned: ManuallyDrop::new(owned),
        phase: Phase::Scripts,
        quiet: false,
        extended: false,
        part_index: 0,
        aggregate: 0,
        cur_ok: false,
        cur_nl: false,
        look_ok: false,
        look_nl: false,
        look_filled: false,
        active: false,
        at_last: false,
        pending: ReadNext::Cycle,
        written: 0,
    };
    let outcome = frame.options(ctx, &args);
    match outcome {
        Ok(None) => finish_frame(ctx, frame),
        Ok(Some(poll)) => {
            frame.release_when_done(&poll);
            Ok(poll)
        }
        Err(fail) => {
            frame.release();
            Err(fail)
        }
    }
}

impl Frame {
    /// Reads the command line (§5.1) and picks the script operand.
    #[inline(never)]
    fn options(&mut self, ctx: &mut CmdCtx<'_>, args: &[KBytes]) -> Result<Option<CmdPoll>, Fail> {
        let mut i = 0;
        while i < args.len() {
            let word = args.get(i).map_or(b"".as_slice(), KBytes::as_slice);
            if word.len() > 1 && word.starts_with(b"--") {
                match word {
                    b"--quiet" | b"--silent" => self.quiet = true,
                    b"--regexp-extended" => self.extended = true,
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
                                self.owned.frag.try_push(value.try_clone()?)?;
                                self.owned.texts.try_push(letter == b'e')?;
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
                self.owned.positionals.try_push(value.try_clone()?)?;
            }
            i += 1;
        }
        self.pick(ctx)
    }

    /// Without `-e` and `-f`, the first operand that is not `-` is the script (§5.1).
    #[inline(never)]
    fn pick(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        if self.owned.frag.is_empty() {
            let mut taken = false;
            for i in 0..self.owned.positionals.len() {
                let Some(original) = self.owned.positionals.get(i) else { continue };
                let is_script = !taken && original.as_slice() != b"-";
                let value = original.try_clone()?;
                if is_script {
                    self.owned.frag.try_push(value)?;
                    self.owned.texts.try_push(true)?;
                    taken = true;
                } else {
                    self.owned.operands.try_push(value)?;
                }
            }
            if !taken {
                return Ok(Some(support::usage_error(ctx, "sed", b"no script specified", 1)?));
            }
        } else {
            for i in 0..self.owned.positionals.len() {
                let Some(original) = self.owned.positionals.get(i) else { continue };
                let value = original.try_clone()?;
                self.owned.operands.try_push(value)?;
            }
        }
        Ok(None)
    }

    /// Reads the `-f` files and assembles the script (§5.1).
    #[inline(never)]
    fn step_scripts(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        if let Some(access) = self.owned.read.as_mut() {
            match access.poll(ctx, outcome)? {
                VfsPoll::Pending(poll) => return Ok(Some(poll)),
                VfsPoll::Ready(reply) => {
                    self.owned.read = None;
                    match reply {
                        Ok(VfsReply::Bytes(data)) => {
                            ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64).max(1))?;
                            self.aggregate = self.aggregate.saturating_add(data.len());
                            for chunk in data.chunks() {
                                self.owned.script.try_extend_from_slice(chunk)?;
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
        while let Some(value) = self.owned.frag.get(self.part_index) {
            let is_text = self.owned.texts.get(self.part_index).copied().unwrap_or(false);
            let value = value.try_clone()?;
            // The separator follows the fragment index, so a leading empty fragment keeps its newline.
            if self.part_index > 0 {
                self.owned.script.try_push(b'\n')?;
            }
            self.part_index = self.part_index.saturating_add(1);
            if is_text {
                self.owned.script.try_extend_from_slice(value.as_slice())?;
                continue;
            }
            if value.is_empty() || value.contains(&0) {
                return Ok(Some(self.script_error(ctx, self.part_index.saturating_sub(1))?));
            }
            let max = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.aggregate);
            self.owned.read = Some(VfsAccess::read_all(ctx, value.as_slice(), max)?);
            return Ok(None);
        }
        self.prepare(ctx)
    }

    fn script_error(&self, ctx: &mut CmdCtx<'_>, index: usize) -> Result<CmdPoll, Fail> {
        let name = self.owned.frag.get(index).map_or(b"".as_slice(), KBytes::as_slice);
        support::write_stderr_parts(
            ctx,
            &[b"sed: couldn't open file ", name, b": No such file or directory\n"],
        )?;
        Ok(CmdPoll::Done(1))
    }

    /// `#n` on the first line turns `-n` on (`P-L13-17`), then parses and compiles the program.
    #[inline(never)]
    fn prepare(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        if self.owned.script.starts_with(b"#n") && self.owned.script.get(2).map_or(true, |&b| b == b'\n') {
            self.quiet = true;
        }
        if !self.parse_script(ctx)? {
            return Ok(Some(CmdPoll::Done(1)));
        }
        self.owned.prog.quiet |= self.quiet;
        let mode = if self.extended { RegexMode::Extended } else { RegexMode::Basic(BreDialect::Sed) };
        let Some(empty_re) = self.compile(ctx, mode)? else {
            return Ok(Some(CmdPoll::Done(1)));
        };
        let max_iterations = crate::limits::index_of("maxSedIterations")
            .and_then(|i| ctx.limits().vals.get(i).copied())
            .unwrap_or(u64::MAX);
        {
            let owned = &mut *self.owned;
            owned.machine.fill(&owned.prog, empty_re, max_iterations)?;
        }
        let operands = core::mem::replace(&mut self.owned.operands, KVec::new_in(ctx.live_budget()));
        let mut inputs = Inputs::new(ctx, "sed", operands, Dash::Stdin)?;
        inputs.set_aggregate(self.aggregate);
        // §2.3: the first unreadable operand ends the command, so a later limit cannot mask it.
        inputs.set_stop_on_failure();
        self.owned.inputs = inputs;
        self.phase = Phase::Inputs;
        Ok(None)
    }

    /// Parses the script into `self.owned.prog`; `Ok(false)` means the failure was reported and ends
    /// the command with 1. The parser charges its own work (§4.3.1): script scan, tokens and
    /// pattern comparisons.
    #[inline(never)]
    fn parse_script(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        let tokens = ctx.limits().vals[I_ARRAY_ELEMENTS];
        let parsed = {
            let budget = ctx.live_budget().clone();
            let mut work = |units| ctx.charge_work(units);
            let owned = &mut *self.owned;
            parse::run(owned.script.as_slice(), &budget, tokens, &mut work, &mut owned.prog)
        };
        match parsed {
            Ok(()) => Ok(true),
            Err(parse::ParseFail::Diag(diag)) => {
                support::write_stderr_parts(
                    ctx,
                    &[b"sed: ", diag.text.as_bytes(), diag.arg.as_slice(), diag.suffix.as_bytes(), b"\n"],
                )?;
                Ok(false)
            }
            Err(parse::ParseFail::Tokens) => {
                Err(support::limit(ctx, "sed", "token", tokens, false, "maxArrayElements"))
            }
            Err(parse::ParseFail::Mem(e)) => Err(Fail::Mem(e)),
            Err(parse::ParseFail::Work) => Err(Fail::Work),
        }
    }

    /// Compiles the pattern table; `Ok(None)` means an invalid regex was reported (§5.2).
    #[inline(never)]
    fn compile(&mut self, ctx: &mut CmdCtx<'_>, mode: RegexMode) -> Result<Option<u32>, Fail> {
        let owned = &mut *self.owned;
        for (i, pattern) in owned.prog.pats.iter().enumerate() {
            let flags = RegexFlags {
                ignore_case: owned.prog.icase.get(i).copied().unwrap_or(false),
                allow_backrefs: true,
                comma_first_interval: true,
                ..RegexFlags::default()
            };
            let limits = CompileLimits::default();
            match CompiledRegex::compile(pattern.as_slice(), mode, flags, limits, ctx.live_budget()) {
                Ok(re) => owned.regexes.try_push(re)?,
                Err(RegexError::Mem(e)) => return Err(Fail::Mem(e)),
                Err(_) => {
                    let text = b"sed: invalid regular expression: ";
                    support::write_stderr_parts(ctx, &[text, pattern.as_slice(), b"\n"])?;
                    return Ok(None);
                }
            }
        }
        if !owned.prog.needs_empty {
            return Ok(Some(u32::MAX));
        }
        let limits = CompileLimits::default();
        match CompiledRegex::compile(b"", mode, RegexFlags::default(), limits, ctx.live_budget()) {
            Ok(re) => {
                let index = owned.regexes.len() as u32;
                owned.regexes.try_push(re)?;
                Ok(Some(index))
            }
            Err(RegexError::Mem(e)) => Err(Fail::Mem(e)),
            Err(_) => Ok(Some(u32::MAX)),
        }
    }

    #[inline(never)]
    fn step_inputs(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        let inputs = &mut self.owned.inputs;
        while let Some(poll) = inputs.poll(ctx, outcome.take())? {
            return Ok(Some(poll));
        }
        let failed = inputs.first_failed();
        if let Some((index, _)) = failed {
            let name = inputs.operands().get(index).map_or(b"".as_slice(), KBytes::as_slice);
            support::write_stderr_parts(ctx, &[b"sed: ", name, b": No such file or directory\n"])?;
            return Ok(Some(CmdPoll::Done(1)));
        }
        self.phase = Phase::Run;
        Ok(None)
    }

    /// Fills the one-line lookahead: `Ok(false)` means the caller must yield first.
    #[inline(never)]
    fn fill_look(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        match self.owned.poll_line(ctx)? {
            LineStep::Line(line) => {
                let LineOut { text, newline, .. } = line;
                self.owned.look = text;
                self.look_ok = true;
                self.look_nl = newline;
                self.look_filled = true;
                Ok(true)
            }
            LineStep::Yield => Ok(false),
            LineStep::Done => {
                self.look_ok = false;
                self.look_filled = true;
                Ok(true)
            }
        }
    }

    #[inline(never)]
    fn step_run(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        loop {
            if !self.active {
                if !self.cur_ok {
                    if !self.look_filled && !self.fill_look(ctx)? {
                        return Ok(CmdPoll::Yield);
                    }
                    if !self.look_ok {
                        self.phase = Phase::Flush;
                        // `N` at the end of input prints the pattern once (§5.4).
                        if self.pending == ReadNext::Append {
                            if let Err(fail) = exec::finish_append(ctx, &mut self.owned.machine) {
                                return match fail {
                                    Fail::CmdLimit { .. } => limit_poll(ctx, fail),
                                    other => Err(other),
                                };
                            }
                        }
                        return self.step_flush(ctx);
                    }
                    self.owned.swap_cur_look();
                    self.cur_ok = true;
                    self.cur_nl = self.look_nl;
                    self.look_filled = false;
                }
                if !self.look_filled && !self.fill_look(ctx)? {
                    return Ok(CmdPoll::Yield);
                }
                let at_last = !self.look_ok;
                if !self.cur_ok {
                    continue;
                }
                let cap = ctx.limits().vals[I_STRING_LENGTH];
                if self.owned.cur.len() as u64 > cap {
                    let fail = support::limit(ctx, "sed", "string length", cap, true, "maxStringLength");
                    return limit_poll(ctx, fail);
                }
                let next = self.owned.machine.line_no.saturating_add(1);
                let newline = self.cur_nl;
                match core::mem::replace(&mut self.pending, ReadNext::Cycle) {
                    // A fresh cycle, `n` and `N` differ only in how the line joins the pattern (§5.4).
                    ReadNext::Cycle => {
                        self.owned.swap_cur_pattern();
                        self.owned.machine.start_cycle(next, newline);
                    }
                    ReadNext::Replace => {
                        self.owned.swap_cur_pattern();
                        self.owned.machine.replace_line(next, newline);
                    }
                    ReadNext::Append => {
                        if let Err(fail) = self.owned.append_line(ctx, next, newline) {
                            return match fail {
                                Fail::CmdLimit { .. } => limit_poll(ctx, fail),
                                other => Err(other),
                            };
                        }
                    }
                }
                self.cur_ok = false;
                self.at_last = at_last;
                self.active = true;
            }
            let at_last = self.at_last;
            let step = match self.owned.exec(ctx, at_last) {
                Ok(step) => step,
                Err(fail @ Fail::CmdLimit { .. }) => return limit_poll(ctx, fail),
                Err(e) => return Err(e),
            };
            match step {
                Step::NeedLine(kind) => {
                    self.pending = kind;
                    self.active = false;
                }
                Step::Yield => return Ok(CmdPoll::Yield),
                Step::Quit => {
                    self.active = false;
                    self.phase = Phase::Flush;
                    return self.step_flush(ctx);
                }
            }
        }
    }

    #[inline(never)]
    fn step_flush(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        support::flush_chunks(ctx, &self.owned.machine.out, &mut self.written)
    }

    /// Gives every buffer back once the command is over: `Done` ends it, and so does an error.
    fn release_when_done(&mut self, poll: &CmdPoll) {
        if matches!(poll, CmdPoll::Done(_)) {
            self.release();
        }
    }

    /// Hands each owned buffer back to its budget and empties the machine. The frame itself
    /// owns nothing that needs dropping (rule R10 counts one drop glue per owned type), so
    /// every terminal path of the command funnels here instead of relying on a destructor.
    fn release(&mut self) {
        let owned = &mut *self.owned;
        owned.frag.clear();
        owned.frag.shrink_to_fit();
        owned.texts.clear();
        owned.texts.shrink_to_fit();
        owned.script.clear();
        owned.script.shrink_to_fit();
        owned.positionals.clear();
        owned.positionals.shrink_to_fit();
        owned.operands.clear();
        owned.operands.shrink_to_fit();
        owned.regexes.clear();
        owned.regexes.shrink_to_fit();
        owned.read = None;
        owned.scan.release();
        owned.cur.clear();
        owned.cur.shrink_to_fit();
        owned.look.clear();
        owned.look.shrink_to_fit();
        owned.prog.release();
        owned.machine.release();
        owned.inputs.release();
    }

    /// Runs the phase machine until it yields or ends.
    #[inline(never)]
    fn drive(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail> {
        loop {
            let step = match self.phase {
                Phase::Scripts => self.step_scripts(ctx, outcome.take())?,
                Phase::Inputs => self.step_inputs(ctx, outcome.take())?,
                Phase::Run => return self.step_run(ctx),
                Phase::Flush => return self.step_flush(ctx),
            };
            if let Some(poll) = step {
                return Ok(poll);
            }
        }
    }
}

/// A command limit of §5.7: its line on stderr, no stdout, status 126.
fn limit_poll(ctx: &mut CmdCtx<'_>, fail: Fail) -> Result<CmdPoll, Fail> {
    let Fail::CmdLimit { text, .. } = fail else { return Err(fail) };
    support::write_stderr_parts(ctx, &[b"sed: ", text.as_slice(), b"\n"])?;
    Ok(CmdPoll::Done(126))
}

impl CmdFrame for Frame {
    fn resume(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail> {
        let poll = self.drive(ctx, outcome);
        match &poll {
            Ok(poll) => self.release_when_done(poll),
            Err(_) => self.release(),
        }
        poll
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fiber::{ExecResult, Fiber, Opts, Step};
    use crate::fs::{Op, Vfs};
    use crate::mem::{Budget, KRc, LimitId};
    use crate::shell::{Config, Shell};

    const CEIL: u64 = 1 << 30;

    fn shell(files: &[(&[u8], &[u8])], overrides: &[(&str, u64)]) -> KRc<Shell> {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).ok().unwrap();
        let vfs = Vfs::create(8 << 20, LimitId(30)).ok().unwrap();
        vfs.op(Op::Mkdir { path: b"/w", recursive: true, mode: None }).ok().unwrap();
        for &(p, data) in files {
            let op = Op::WriteFile { path: p, data, offset: Some(0), truncate: true, mode: None, mtime_ms: None };
            vfs.op(op).ok().unwrap();
        }
        let vfs = KRc::try_new_in(vfs, &meta).ok().unwrap();
        let cfg = Config { profile: 1, overrides, grants: 0, cwd: Some(b"/w"), ..Config::default() };
        KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).ok().unwrap(), &meta).ok().unwrap()
    }

    fn drain(f: &mut Fiber, stderr: bool) -> std::vec::Vec<u8> {
        let mut out = std::vec::Vec::new();
        f.drain_output(stderr, usize::MAX, |s| out.extend_from_slice(s));
        out
    }

    fn run(sh: &KRc<Shell>, script: &str) -> (i32, std::string::String, std::string::String) {
        run_fuel(sh, script, 200_000)
    }

    /// Runs `script` in slices of `fuel` ticks, so a yield can land anywhere, including mid-cycle.
    fn run_fuel(sh: &KRc<Shell>, script: &str, fuel: u64) -> (i32, std::string::String, std::string::String) {
        let opts = Opts { script: script.as_bytes(), ..Opts::default() };
        let mut f = Fiber::spawn(sh.clone(), None, &opts).ok().unwrap();
        let (mut out, mut err) = (std::vec::Vec::new(), std::vec::Vec::new());
        let r = loop {
            match f.run(fuel) {
                Step::Done(r) => {
                    out.extend_from_slice(&drain(&mut f, false));
                    err.extend_from_slice(&drain(&mut f, true));
                    break r;
                }
                Step::OutOfFuel => {
                    out.extend_from_slice(&drain(&mut f, false));
                    err.extend_from_slice(&drain(&mut f, true));
                }
                Step::Host { .. } => panic!("unexpected host"),
            }
        };
        let text = |v: std::vec::Vec<u8>| std::string::String::from_utf8_lossy(&v).into_owned();
        (r.exit, text(out), text(err))
    }

    fn check(sh: &KRc<Shell>, rows: &[(&str, i32, &str, &str)]) {
        for &(cmd, code, out, err) in rows {
            assert_eq!(run(sh, cmd), (code, std::string::String::from(out), std::string::String::from(err)), "{cmd}");
        }
    }

    fn check_fuel(sh: &KRc<Shell>, fuel: u64, rows: &[(&str, i32, &str, &str)]) {
        for &(cmd, code, out, err) in rows {
            let want = (code, std::string::String::from(out), std::string::String::from(err));
            assert_eq!(run_fuel(sh, cmd, fuel), want, "{cmd} at fuel {fuel}");
        }
    }

    const FILES: &[(&[u8], &[u8])] = &[
        (b"/w/a.txt", b"one\ntwo\nthree\n"),
        (b"/w/b.txt", b"x\ny\n"),
        (b"/w/e", b""),
    ];

    #[test]
    fn options_scripts_and_files() {
        let sh = shell(FILES, &[]);
        assert!(run(&sh, "sed --help").1.starts_with("sed - stream editor for filtering and transforming text\n\nUsage: sed [OPTION]... {script} [input-file]...\n"));
        assert!(run(&sh, "sed --bad -n p --help").1.starts_with("sed - stream editor"));
        check(&sh, &[
("sed", 1, "", "sed: no script specified\n"), ("sed -n", 1, "", "sed: no script specified\n"),
("sed -e", 1, "", "sed: no script specified\n"), ("sed -f", 1, "", "sed: no script specified\n"),
("sed p -f", 0, "", ""), ("sed -z p a.txt", 1, "", "sed: invalid option -- 'z'\n"),
("sed -s p a.txt", 1, "", "sed: invalid option -- 's'\n"), ("sed -e p -x", 1, "", "sed: invalid option -- 'x'\n"),
("sed --posix p a.txt", 1, "", "sed: unrecognized option '--posix'\n"), ("sed -- p a.txt", 1, "", "sed: unrecognized option '--'\n"),
("sed -e1p a.txt", 1, "", "sed: invalid option -- '1'\n"), ("sed -n p a.txt", 0, "one\ntwo\nthree\n", ""),
("sed --quiet p a.txt", 0, "one\ntwo\nthree\n", ""), ("sed --silent p a.txt", 0, "one\ntwo\nthree\n", ""),
("sed p a.txt -n", 0, "one\ntwo\nthree\n", ""), ("sed -e p -e p a.txt", 0, "one\none\none\ntwo\ntwo\ntwo\nthree\nthree\nthree\n", ""),
("sed -en p a.txt", 0, "one\ntwo\nthree\n", ""), ("printf '2p\\n' > f; sed -n -e 1p -f f a.txt", 0, "one\ntwo\n", ""),
("sed -f nof a.txt", 1, "", "sed: couldn't open file nof: No such file or directory\n"), ("sed -f - a.txt", 1, "", "sed: couldn't open file -: No such file or directory\n"),
("sed '#n' a.txt", 0, "", ""), ("sed '#n\np' a.txt", 0, "one\ntwo\nthree\n", ""),
("sed '# c' a.txt", 0, "one\ntwo\nthree\n", ""), ("sed -n 'p # c' a.txt", 0, "one\ntwo\nthree\n", ""),
("sed -n '$p' a.txt b.txt", 0, "y\n", ""), ("sed -n '$p' a.txt e", 0, "three\n", ""),
("sed p a.txt nofile b.txt; echo $?", 0, "1\n", "sed: nofile: No such file or directory\n"), ("sed p nofile nofile2", 1, "", "sed: nofile: No such file or directory\n"),
("sed p .", 1, "", "sed: .: No such file or directory\n"), ("sed p ''", 1, "", "sed: : No such file or directory\n"),
        ]);
    }

    #[test]
    fn parse_diagnostics() {
        check(&shell(FILES, &[]), &[
("sed '1!!p' a.txt", 1, "", "sed: command expected\n"), ("sed 1 a.txt", 1, "", "sed: command expected\n"),
("sed '1,p' a.txt", 1, "", "sed: expected context address\n"), ("sed k nofile", 1, "", "sed: invalid command: k\n"),
("sed '}' a.txt", 1, "", "sed: unknown command: '}'\n"), ("sed '1{p' a.txt", 1, "", "sed: unmatched brace in grouped commands\n"),
("sed '/x' a.txt", 1, "", "sed: command expected\n"), ("sed -n '1,~2p' a.txt", 1, "", "sed: expected context address\n"),
("sed -n '/O/Ip' a.txt", 1, "", "sed: invalid command: I\n"), ("sed -n '\\,two,p' a.txt", 1, "", "sed: invalid command: \\\n"),
("sed 2q5 a.txt", 1, "", "sed: command expected\n"), ("sed 's/a/b/m' a.txt", 1, "", "sed: invalid command: m\n"),
("sed s a.txt", 1, "", "sed: invalid command: s\n"), ("sed s/a a.txt", 1, "", "sed: invalid command: unterminated substitution pattern\n"),
("sed -E -n '/(/p' a.txt", 1, "", "sed: invalid regular expression: (\n"), ("sed -n '/[z-a]/p' a.txt", 1, "", "sed: invalid regular expression: [z-a]\n"),
        ]);
    }

    #[test]
    fn addresses_and_ranges() {
        check(&shell(FILES, &[]), &[
("sed -n 2p a.txt", 0, "two\n", ""), ("sed -n '$p' a.txt", 0, "three\n", ""),
("sed -n 0p a.txt", 0, "one\ntwo\nthree\n", ""), ("sed -n '2,1p' a.txt", 0, "two\n", ""),
("sed -n '3,0p' a.txt", 0, "three\n", ""), ("sed -n /w/p a.txt", 0, "two\n", ""),
("sed -n '/one/,/two/p' a.txt", 0, "one\ntwo\n", ""), ("sed -n '0,/one/p' a.txt", 0, "one\n", ""),
("sed -n '0,/zzz/p' a.txt", 0, "one\ntwo\nthree\n", ""), ("sed -n '2,$p' a.txt", 0, "two\nthree\n", ""),
("sed -n '1~2p' a.txt", 0, "one\nthree\n", ""), ("sed -n '0~2p' a.txt", 0, "two\n", ""),
("sed -n '2~0p' a.txt", 0, "two\n", ""), ("sed -n '1,+1p' a.txt", 0, "one\ntwo\n", ""),
("sed -n '/e$/,+0p' a.txt", 0, "one\nthree\n", ""), ("printf 'a\\nb\\nc\\nd\\na\\nf\\ng\\nh\\n' | sed -n '/a/,+2p'", 0, "a\nb\nc\na\nf\ng\n", ""),
("printf 'a\\nb\\na\\nb\\na\\n' | sed -n '/a/,/b/p'", 0, "a\nb\na\nb\na\n", ""), ("printf 'a\\nb\\na\\nc\\n' | sed -n '0,/a/p'", 0, "a\n", ""),
("printf 'a\\nb\\nc\\nd\\ne\\n' | sed -n '3!{/a/,+2p}'", 0, "a\nb\nd\n", ""), ("sed -n '2!{1,2p}' a.txt", 0, "one\n", ""),
("sed -n '2!{/one/,2p}' a.txt", 0, "one\nthree\n", ""), ("sed -n '/two/,1p' a.txt", 0, "two\nthree\n", ""),
("sed -n '2~2,3p' a.txt", 0, "one\ntwo\nthree\n", ""), ("sed -n '1!p' a.txt", 0, "two\nthree\n", ""),
("sed -n '1 , 2 { p ; p } ; p' a.txt", 0, "one\none\none\ntwo\ntwo\ntwo\nthree\n", ""), ("sed -n '1,3{1,2p}' a.txt", 0, "one\ntwo\n", ""),
("sed -n '{}' a.txt", 0, "", ""), ("sed -n '1{p}p' a.txt", 0, "one\none\ntwo\nthree\n", ""),
        ]);
    }

    #[test]
    fn substitutions() {
        check(&shell(FILES, &[]), &[
("sed s/o/0/ a.txt", 0, "0ne\ntw0\nthree\n", ""), ("sed s/o/0/g a.txt", 0, "0ne\ntw0\nthree\n", ""),
("echo ooooo | sed s/o/0/3", 0, "oo0oo\n", ""), ("echo OoOo | sed s/o/0/gi", 0, "0000\n", ""),
("echo OoOo | sed s/o/0/I", 0, "0oOo\n", ""), ("echo ooooo | sed 's/o/0/2g'", 0, "o0000\n", ""),
("sed -n s/o/0/gp a.txt", 0, "0ne\ntw0\n", ""), ("sed -n 's/o/0/ p' a.txt", 0, "0ne\ntw0\nthree\n", ""),
("sed -n 's/o/0/;p' a.txt", 0, "0ne\ntw0\nthree\n", ""), ("sed 's/o/0/q' a.txt", 0, "0ne\n", ""),
("echo abc | sed 's|b|\\||'", 0, "a|c\n", ""), ("echo abc | sed 's,b,\\,,'", 0, "a,c\n", ""),
("echo a/c | sed 's/[/]/x/'", 0, "axc\n", ""), ("echo abc | sed 's/b/\\//'", 0, "a/c\n", ""),
("echo abc | sed 's/b/[&\\&]/'", 0, "a[b&]c\n", ""), ("echo abc | sed 's/\\(a\\)\\(b\\)/\\2\\1/'", 0, "bac\n", ""),
("echo abc | sed 's/b/x\\ny\\tz\\\\w/'", 0, "ax\ny\tzwc\n", ""), ("echo abc | sed 's/b/x\\\ny/'", 0, "ax\nyc\n", ""),
("echo abc | sed 's/b/\\u&/'", 0, "aubc\n", ""), ("echo abc | sed 's/.*/\\0/'", 0, "abc\n", ""),
("echo abc | sed 's/b*/-/g'", 0, "-a-c-\n", ""), ("sed 's/x*/&-/2' a.txt", 0, "o-ne\nt-wo\nt-hree\n", ""),
("echo abc | sed -E 's/^|$/_/g'", 0, "_abc_\n", ""), ("echo a+b | sed s/a+/x/", 0, "xb\n", ""),
("echo aab | sed 's/a\\+/x/'", 0, "xb\n", ""), ("sed -n '/o\\|w/p' a.txt", 0, "one\ntwo\n", ""),
("echo aaa | sed -E 's/a{2}/x/'", 0, "xa\n", ""), ("sed -E 's/a{,2}/x/' a.txt", 0, "xone\nxtwo\nxthree\n", ""),
("echo 'a1 b2' | sed 's/\\w/W/g;s/\\s/_/'", 0, "WW_WW\n", ""), ("echo aab | sed 's/\\(a\\)\\1/x/'", 0, "xb\n", ""),
        ]);
    }

    #[test]
    fn printing_deleting_and_quitting() {
        check(&shell(FILES, &[]), &[
("printf 'a\\nb' | sed p", 0, "a\na\nb\nb", ""), ("printf '' | sed p", 0, "", ""),
("printf a > f; printf b > g; sed p f g", 0, "a\na\nb\nb", ""), ("sed -n //p a.txt", 0, "one\ntwo\nthree\n", ""),
("sed -n '/two/{//p}' a.txt", 0, "two\n", ""), ("echo abc | sed 's//x/'", 0, "xabc\n", ""),
("echo ab | sed '/zz/s/b/B/;s//X/'", 0, "ab\n", ""), ("echo aaa | sed '/a/s//b/g'", 0, "bbb\n", ""),
("sed 1d a.txt", 0, "two\nthree\n", ""), ("sed 2q a.txt b.txt", 0, "one\ntwo\n", ""),
("sed 2Q a.txt", 0, "one\n", ""), ("sed qx a.txt", 0, "one\n", ""),
("sed -n -e '1{p}' -e 's/o/0/' -e 2d -e 3q a.txt", 0, "one\n", ""), ("sed -E -r --quiet 2Q a.txt", 0, "", ""),
        ]);
    }

    #[test]
    fn execution_limits() {
        let out = shell(FILES, &[("maxStringLength", 24)]);
        check(&out, &[("sed p a.txt; echo after $?", 0, "after 126\n", "sed: sed: output size limit exceeded (24 bytes)\n")]);
        let tok = shell(FILES, &[("maxArrayElements", 3)]);
        check(&tok, &[("sed 'p;p;p;p;p;p;p;p' a.txt; echo after", 126, "", "bash: sed: token limit exceeded (3)\n")]);
    }

    /// The cycle, its `$` state and its program counter survive a yield (§5.4).
    #[test]
    fn yields_preserve_the_cycle() {
        let sh = shell(FILES, &[]);
        let rows: &[(&str, i32, &str, &str)] = &[
            ("printf 'a\\nb\\n' | sed -n 's/a/A/;p'", 0, "A\nb\n", ""),
            ("printf 'a\\nb\\n' | sed -n 's/a/A/gp'", 0, "A\n", ""),
            ("sed -n '1{p}' a.txt", 0, "one\n", ""),
            ("sed 's/o/0/g' a.txt", 0, "0ne\ntw0\nthree\n", ""),
            ("sed 2q a.txt", 0, "one\ntwo\n", ""),
            ("sed 1d a.txt", 0, "two\nthree\n", ""),
            ("printf 'a\\nb' | sed p", 0, "a\na\nb\nb", ""),
        ];
        for fuel in [1, 2, 7] {
            check_fuel(&sh, fuel, rows);
        }
    }

    /// `--regexp-extended` and the separators of §5.1 step 4.
    #[test]
    fn options_and_script_fragments() {
        check(&shell(FILES, &[]), &[
            ("echo aaa | sed --regexp-extended 's/a{2}/x/'", 0, "xa\n", ""),
            ("sed --regexp-extended --quiet -e 's/o+/0/gp' a.txt", 0, "0ne\ntw0\n", ""),
            ("sed --regexp-extended -n 's/o+/0/p' a.txt", 0, "0ne\ntw0\n", ""),
            ("echo a | sed -e '' -e '#n'", 0, "a\n", ""),
            ("sed -e '' -e p a.txt", 0, "one\none\ntwo\ntwo\nthree\nthree\n", ""),
            ("sed -n -e '' -e '$p' a.txt", 0, "three\n", ""),
        ]);
    }

    /// §4.3.1: the script scan, its tokens and the pattern comparisons charge work.
    #[test]
    fn parser_work_is_charged() {
        let comment = std::format!("sed '#{}' a.txt", "x".repeat(8192));
        let scan = shell(FILES, &[("maxWorkUnits", 16)]);
        let (code, out, err) = run_fuel(&scan, &comment, 200_000);
        assert_eq!((code, out.as_str()), (126, ""), "scan charge");
        assert!(err.contains("aggregate work"), "{err}");
        let mut script = std::string::String::from("sed -n '");
        for k in 0..200 {
            script.push_str(&std::format!("99s/{k}/{k}/;"));
        }
        script.push_str("' a.txt");
        let compare = shell(FILES, &[("maxWorkUnits", 5000)]);
        let (code, out, err) = run_fuel(&compare, &script, 200_000);
        assert_eq!((code, out.as_str()), (126, ""), "comparison charge");
        assert!(err.contains("aggregate work"), "{err}");
        assert_eq!(run_fuel(&shell(FILES, &[]), &script, 200_000), (0, std::string::String::new(), std::string::String::new()));
    }

    /// §2.3: an unreadable operand ends the command before a later read can hit a limit.
    #[test]
    fn first_input_failure_ends_the_command() {
        let sh = shell(FILES, &[("maxInputBytes", 10)]);
        check(&sh, &[
            ("sed p nofile a.txt", 1, "", "sed: nofile: No such file or directory\n"),
            ("sed p nofile nofile2", 1, "", "sed: nofile: No such file or directory\n"),
        ]);
    }

    /// §5.4/§5.7: the print of `N` at the end of input is a sed command limit, not a fatal one.
    #[test]
    fn append_eof_print_reports_the_command_limit() {
        let sh = shell(&[(b"/w/f", b"abcd\n")], &[("maxStringLength", 4)]);
        check(&sh, &[("sed N f", 126, "", "sed: sed: output size limit exceeded (4 bytes)\n")]);
    }

    /// §5.3: the `[0, 0]` interval of a step start is line 1, and line 1 is also its closing line.
    #[test]
    fn zero_bound_step_range_closes_on_line_one() {
        check(&shell(FILES, &[]), &[
            ("printf 'a\\nb\\n' | sed -n '0~2,0c X'", 0, "X\n", ""),
            ("printf 'a\\nb\\nc\\n' | sed -n '0~2,0p'", 0, "a\n", ""),
            ("printf 'a\\nb\\n' | sed '0~2,0d'", 0, "b\n", ""),
        ]);
    }

    /// §4.3.1: the `h`/`g` copies, each `y` set scan and each label comparison charge work.
    #[test]
    fn s2_work_is_charged() {
        crate::mem::testing::reset(CEIL);
        let big = std::vec![b'x'; 1 << 20];
        let hold = shell(&[(b"/w/l.txt", &big)], &[("maxWorkUnits", 12_000)]);
        let (code, out, _) = run_fuel(&hold, "sed -n d l.txt", 200_000);
        assert_eq!((code, out.len()), (0, 0), "the read alone fits the budget");
        let (code, out, err) = run_fuel(&hold, "sed -n -e h -e g -e d l.txt", 200_000);
        assert_eq!((code, out.as_str(), err.contains("aggregate work")), (126, "", true), "hold copy");
        let mut script = std::string::String::from("sed -n '");
        for k in 0..64 {
            script.push_str(&std::format!(":a{k};"));
        }
        for k in 0..64 {
            script.push_str(&std::format!("99b a{k};"));
        }
        script.push_str("' a.txt");
        let labels = shell(FILES, &[("maxWorkUnits", 3_000)]);
        let (code, out, err) = run_fuel(&labels, &script, 200_000);
        assert_eq!((code, out.as_str(), err.contains("aggregate work")), (126, "", true), "label resolution");
        let set = "a".repeat(4 * 1024);
        let script = std::format!("sed -n 'y/{set}/{}/' z.txt", "b".repeat(4 * 1024));
        let grid = std::vec![b'z'; 4 * 1024];
        let sets = shell(&[(b"/w/z.txt", &grid)], &[("maxWorkUnits", 1_000)]);
        let (code, out, err) = run_fuel(&sets, &script, 200_000);
        assert_eq!((code, out.as_str(), err.contains("aggregate work")), (126, "", true), "y set scans");
    }

    /// §5.7: `l` refuses the growth of its escaped text before allocating it, so its line reports the
    /// string-length limit; growing first would report the live-byte limit instead.
    #[test]
    fn list_escape_is_refused_before_it_grows() {
        crate::mem::testing::reset(CEIL);
        let mut line = std::vec![0u8; 64 * 1024];
        line.push(b'\n');
        let over = [
            ("maxStringLength", 128 * 1024),
            ("maxLiveBytes", 320 * 1024),
            ("maxWorkUnits", 5_000_000),
        ];
        let sh = shell(&[(b"/w/n", &line)], &over);
        let (code, out, err) = run_fuel(&sh, "sed -n l n", 200_000);
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (126, "", "sed: sed: output size limit exceeded (131072 bytes)\n")
        );
    }

    /// §5.4/§5.7: `P` writes its head with the newline it ends on, so an emit that fills the cap
    /// exactly is allowed and only the next byte is refused.
    #[test]
    fn first_print_fits_the_output_limit_exactly() {
        let mut file = std::vec![b'a'; 31];
        file.extend_from_slice(b"\n\n");
        let head = std::string::String::from_utf8_lossy(&file[..32]).into_owned();
        let want = std::format!("{head}{head}");
        let sh = shell(&[(b"/w/f", &file)], &[("maxStringLength", 64)]);
        let (code, out, err) = run_fuel(&sh, "sed -n 'N;P;P' f", 200_000);
        assert_eq!((code, out.as_str(), err.as_str()), (0, want.as_str(), ""));
    }

    /// §4.3.1/§5.4: a `D` shift charges the bytes it moves, so `maxWorkUnits` bounds it.
    #[test]
    fn delete_first_charges_the_copy() {
        crate::mem::testing::reset(CEIL);
        let mut file = std::vec![b'z', b'\n'];
        file.extend(std::vec![b'x'; 1 << 20]);
        file.push(b'\n');
        let sh = shell(&[(b"/w/f", &file)], &[("maxWorkUnits", 14_000)]);
        let (code, out, _) = run_fuel(&sh, "sed -n 'N;d' f", 200_000);
        assert_eq!((code, out.len()), (0, 0), "the read and the append fit the budget");
        let (code, out, err) = run_fuel(&sh, "sed -n 'N;D' f", 200_000);
        assert_eq!((code, out.as_str(), err.contains("aggregate work")), (126, "", true), "D shift");
    }
}
