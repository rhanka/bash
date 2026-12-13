// `sed` (spec L13 §5): options, script assembly, the resumable frame and all I/O.
use super::sed_core::exec::{Machine, Step};
use super::sed_core::{exec, parse, Op, Program, ReadNext};
use super::support::lines::{LineOut, LineScan, LineStep};
use super::support::{self, fs_err, Dash, Inputs};
use super::{
    finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KVec, Outcome, VfsAccess,
    VfsPoll, VfsReply,
};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};
use crate::limits::{I_ARRAY_ELEMENTS, I_INPUT_BYTES, I_STRING_LENGTH};
use crate::mem::{Budget, KBytes, KChunks, MemError, TryClone};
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
    Prepare,
    Truncate,
    Aids,
    Inputs,
    Run,
    Mutate,
    Final,
    Flush,
}

/// A script fragment in argument order: `true` is a text, `false` a file name.
type Part = (bool, KBytes);

/// Use bits of a file-table slot (§5.5): the slot is a `r`/`R` source, a `w`/`W` destination, or has a
/// name no path normalizes to (a NUL), which is unreadable and a prepare error as a destination.
const KIND_READ: u8 = 1;
const KIND_WRITE: u8 = 2;
const KIND_BROKEN: u8 = 4;

/// Steps of the `-i` mutation of one operand (§5.6).
const STEP_BACKUP: u8 = 0;
const STEP_STAT: u8 = 1;
const STEP_REMOVE: u8 = 2;
const STEP_RESULT: u8 = 3;

/// A destination written outside the cycle, chunk by chunk (§5.5, §5.6).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sink {
    /// `<F><SUFFIX>`, the operand's original bytes.
    Backup,
    /// `F`, the edited bytes.
    Result,
    /// A `w`, `W` or `s///w` buffer, by slot.
    Slot(usize),
}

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
    prog: Program,
    machine: Machine,
    regexes: KVec<CompiledRegex>,
    inputs: Option<Inputs>,
    scan: LineScan,
    cur: Option<LineOut>,
    look: Option<LineOut>,
    look_filled: bool,
    /// The read the program is waiting for (§5.4).
    pending: ReadNext,
    /// True while a cycle is in progress: the PC and the pattern carry it across a yield.
    running: bool,
    written: u64,
    /// `-i` and its literal suffix (§5.1, `P-L13-12`).
    in_place: bool,
    suffix: KBytes,
    status: i32,
    /// The `-i` operand being edited, then the `w` slot being written (§5.6).
    operand: usize,
    /// `q` or `Q` under `-i`: the current operand is committed, no other is read (§5.6).
    stop: bool,
    /// Program file index to slot or stream sink, then one slot per normalized name (§5.5).
    keys: KVec<u32>,
    norms: KVec<KBytes>,
    spells: KVec<KBytes>,
    kinds: KVec<u8>,
    cursor: usize,
    /// Chunk of the sink in flight, and the `-i` step it belongs to (§5.6).
    chunk: usize,
    step: u8,
    io: Option<VfsAccess>,
    link: bool,
    /// Mode the current `-i` operand had before the edit (`P-L13-11`).
    mode: Option<u32>,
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
        prog: Program::empty(&budget),
        machine: Machine::idle(&budget),
        regexes: KVec::new_in(&budget),
        inputs: None,
        scan: LineScan::new(&budget),
        cur: None,
        look: None,
        look_filled: false,
        pending: ReadNext::Cycle,
        running: false,
        written: 0,
        in_place: false,
        suffix: KBytes::new_in(&budget),
        status: 0,
        operand: 0,
        stop: false,
        keys: KVec::new_in(&budget),
        norms: KVec::new_in(&budget),
        spells: KVec::new_in(&budget),
        kinds: KVec::new_in(&budget),
        cursor: 0,
        chunk: 0,
        step: STEP_BACKUP,
        io: None,
        link: false,
        mode: None,
    };
    if let Some(poll) = frame.options(ctx, &args)? {
        return Ok(poll);
    }
    finish_frame(ctx, frame)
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
                    b"--in-place" => self.in_place = true,
                    _ => return Ok(Some(support::unknown_option(ctx, "sed", word)?)),
                }
            } else if word.len() > 1 && word.starts_with(b"-") {
                let mut j = 1;
                while let Some(&letter) = word.get(j) {
                    match letter {
                        b'n' => self.quiet = true,
                        b'E' | b'r' => self.extended = true,
                        b'i' => {
                            // The rest of the cluster is the suffix, literally (§5.1, `P-L13-12`).
                            self.in_place = true;
                            self.suffix.truncate(0);
                            self.suffix.try_extend_from_slice(word.get(j + 1..).unwrap_or(b""))?;
                            break;
                        }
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
    #[inline(never)]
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
    #[inline(never)]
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
        self.compile_program(ctx)
    }

    fn script_error(&self, ctx: &mut CmdCtx<'_>, index: usize) -> Result<CmdPoll, Fail> {
        let name = self.parts.get(index).map_or(b"".as_slice(), |(_, n)| n.as_slice());
        support::write_stderr_parts(
            ctx,
            &[b"sed: couldn't open file ", name, b": No such file or directory\n"],
        )?;
        Ok(CmdPoll::Done(1))
    }

    /// `#n` on the first line turns `-n` on (`P-L13-17`), then parses, compiles and prepares the
    /// file table (§5.1 order of checks).
    #[inline(never)]
    fn compile_program(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        if self.script.starts_with(b"#n") && self.script.get(2).map_or(true, |&b| b == b'\n') {
            self.quiet = true;
        }
        let tokens = ctx.limits().vals[I_ARRAY_ELEMENTS];
        let mut prog = match parse::run(self.script.as_slice(), ctx.live_budget(), tokens) {
            Ok(prog) => prog,
            Err(parse::ParseFail::Diag(diag)) => {
                support::write_stderr_parts(
                    ctx,
                    &[b"sed: ", diag.text.as_bytes(), diag.arg.as_slice(), diag.suffix.as_bytes(), b"\n"],
                )?;
                return Ok(Some(CmdPoll::Done(1)));
            }
            Err(parse::ParseFail::Tokens) => {
                return Err(support::limit(ctx, "sed", "token", tokens, false, "maxArrayElements"));
            }
            Err(parse::ParseFail::Mem(e)) => return Err(Fail::Mem(e)),
        };
        prog.quiet |= self.quiet;
        let mode = if self.extended { RegexMode::Extended } else { RegexMode::Basic(BreDialect::Sed) };
        let Some(empty_re) = self.compile(ctx, &prog, mode)? else {
            return Ok(Some(CmdPoll::Done(1)));
        };
        self.prog = prog;
        let slots = self.build_slots(ctx)?;
        if self.in_place && self.operands.is_empty() {
            support::write_stderr_parts(ctx, &[b"sed: -i requires at least one file argument\n"])?;
            return Ok(Some(CmdPoll::Done(1)));
        }
        let keys = core::mem::replace(&mut self.keys, KVec::new_in(ctx.live_budget()));
        self.machine = Machine::new(ctx, &self.prog, empty_re, keys, slots)?;
        self.machine.set_in_place(self.in_place);
        self.scan = LineScan::new(ctx.live_budget());
        self.phase = Phase::Prepare;
        Ok(None)
    }

    /// Compiles the pattern table; `Ok(None)` means an invalid regex was reported (§5.2).
    #[inline(never)]
    fn compile(&mut self, ctx: &mut CmdCtx<'_>, prog: &Program, mode: RegexMode) -> Result<Option<u32>, Fail> {
        for (i, pattern) in prog.pats.iter().enumerate() {
            let flags = RegexFlags {
                ignore_case: prog.icase.get(i).copied().unwrap_or(false),
                allow_backrefs: true,
                comma_first_interval: true,
                ..RegexFlags::default()
            };
            let limits = CompileLimits::default();
            match CompiledRegex::compile(pattern.as_slice(), mode, flags, limits, ctx.live_budget()) {
                Ok(re) => self.regexes.try_push(re)?,
                Err(RegexError::Mem(e)) => return Err(Fail::Mem(e)),
                Err(_) => {
                    let text = b"sed: invalid regular expression: ";
                    support::write_stderr_parts(ctx, &[text, pattern.as_slice(), b"\n"])?;
                    return Ok(None);
                }
            }
        }
        if !prog.needs_empty {
            return Ok(Some(u32::MAX));
        }
        let limits = CompileLimits::default();
        match CompiledRegex::compile(b"", mode, RegexFlags::default(), limits, ctx.live_budget()) {
            Ok(re) => {
                let index = self.regexes.len() as u32;
                self.regexes.try_push(re)?;
                Ok(Some(index))
            }
            Err(RegexError::Mem(e)) => Err(Fail::Mem(e)),
            Err(_) => Ok(Some(u32::MAX)),
        }
    }

    /// Resolves the `r`, `R`, `w`, `W` and `s///w` names: one slot per normalized path (§5.5).
    /// Consumes the file table, which nothing reads once the slots exist.
    #[inline(never)]
    fn build_slots(&mut self, ctx: &mut CmdCtx<'_>) -> Result<usize, Fail> {
        let files = core::mem::replace(&mut self.prog.files, KVec::new_in(ctx.live_budget()));
        let mut uses = KVec::new_in(ctx.live_budget());
        for _ in 0..files.len() {
            uses.try_push(0u8)?;
        }
        for cmd in self.prog.cmds.iter() {
            match &cmd.op {
                Op::ReadFile { file, .. } => mark(&mut uses, *file, KIND_READ)?,
                Op::WriteFile { file, .. } => mark(&mut uses, *file, KIND_WRITE)?,
                Op::Sub(sub) => mark(&mut uses, sub.write, KIND_WRITE)?,
                _ => {}
            }
        }
        for index in 0..files.len() {
            let name = &files[index];
            let used = uses[index];
            let slot = match name.as_slice() {
                b"/dev/stdout" => exec::SINK_OUT,
                b"/dev/stderr" => exec::SINK_ERR,
                _ => self.slot(ctx, name.as_slice(), used)?,
            };
            self.keys.try_push(slot)?;
        }
        Ok(self.norms.len())
    }

    /// The slot of one name, merging spellings of the same normalized path (§5.5).
    #[inline(never)]
    fn slot(&mut self, ctx: &mut CmdCtx<'_>, name: &[u8], used: u8) -> Result<u32, Fail> {
        let norm = match ctx.vfs().resolve(ctx.cwd(), name) {
            Ok(path) => path,
            Err(_) => {
                let slot = self.norms.len() as u32;
                self.norms.try_push(KBytes::new_in(ctx.live_budget()))?;
                self.spells.try_push(bytes_of(ctx, name)?)?;
                self.kinds.try_push(used | KIND_BROKEN)?;
                return Ok(slot);
            }
        };
        for i in 0..self.norms.len() {
            if self.norms[i].as_slice() == norm.as_slice() {
                if let Some(kind) = self.kinds.get_mut(i) {
                    *kind |= used;
                }
                return Ok(i as u32);
            }
        }
        let slot = self.norms.len() as u32;
        self.norms.try_push(norm)?;
        self.spells.try_push(bytes_of(ctx, name)?)?;
        self.kinds.try_push(used)?;
        Ok(slot)
    }

    /// §5.1: a NUL in a `w` name is a prepare error, before the first operand is edited (§5.5).
    #[inline(never)]
    fn step_prepare(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        while self.cursor < self.norms.len() {
            let slot = self.cursor;
            let kind = self.kinds[slot];
            if kind & KIND_WRITE != 0 && kind & KIND_BROKEN != 0 {
                let name = self.spells[slot].as_slice();
                return Ok(Some(self.open_failed(ctx, name, Code::Invalid)?));
            }
            self.cursor = self.cursor.saturating_add(1);
        }
        self.cursor = 0;
        self.phase = Phase::Aids;
        Ok(None)
    }

    /// Without `-i`, create or truncate every `w` destination once the inputs are read, before the first
    /// cycle (`P-L13-14`).
    #[inline(never)]
    fn step_truncate(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if let Some(access) = self.io.as_mut() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        self.io = None;
                        if let Err(code) = reply {
                            if code == Code::NoSpace {
                                return Err(Fail::Mem(MemError::Ceiling));
                            }
                            let name = self.spells[self.cursor].as_slice();
                            return Ok(Some(self.open_failed(ctx, name, code)?));
                        }
                        self.cursor = self.cursor.saturating_add(1);
                    }
                }
                continue;
            }
            let mut next = None;
            while self.cursor < self.norms.len() {
                let slot = self.cursor;
                if self.kinds[slot] & KIND_WRITE != 0 {
                    next = Some(slot);
                    break;
                }
                self.cursor = self.cursor.saturating_add(1);
            }
            let Some(slot) = next else {
                self.cursor = 0;
                self.phase = Phase::Run;
                return Ok(None);
            };
            self.io = Some(VfsAccess::write_all(
                ctx,
                self.norms[slot].as_slice(),
                b"",
                false,
                false,
                None,
                None,
            )?);
        }
    }

    /// Reads every `r`/`R` source once, before any `w` output (`P-L13-7`, §5.5).
    #[inline(never)]
    fn step_aids(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if let Some(access) = self.read.as_mut() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        self.read = None;
                        self.take_aid(ctx, reply)?;
                    }
                }
                continue;
            }
            let Some(access) = self.next_aid(ctx)? else {
                self.cursor = 0;
                self.phase = Phase::Inputs;
                return Ok(None);
            };
            self.read = Some(access);
        }
    }

    /// The next `r`/`R` source, or `None` when every slot is settled. Unreadable names stay empty.
    fn next_aid(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<VfsAccess>, Fail> {
        while self.cursor < self.norms.len() {
            let slot = self.cursor;
            let kind = self.kinds[slot];
            if kind & KIND_READ != 0 && kind & KIND_BROKEN == 0 {
                let max = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.aggregate);
                return Ok(Some(VfsAccess::read_all(ctx, self.norms[slot].as_slice(), max)?));
            }
            self.cursor = self.cursor.saturating_add(1);
        }
        Ok(None)
    }

    /// Stores one cached read; a missing or unreadable `r` file stays empty without a word (§5.5).
    fn take_aid(&mut self, ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        let slot = self.cursor;
        self.cursor = self.cursor.saturating_add(1);
        match reply {
            Ok(VfsReply::Bytes(data)) => {
                ctx.charge_work(data.len().div_ceil(BYTE_CHUNK as u64).max(1))?;
                self.aggregate = self.aggregate.saturating_add(data.len());
                let Some(cell) = self.machine.reads.get_mut(slot) else { return Ok(()) };
                for chunk in data.chunks() {
                    cell.try_extend_from_slice(chunk)?;
                }
            }
            Err(Code::TooLarge) => {
                let max = ctx.limits().vals[I_INPUT_BYTES];
                return Err(support::limit(ctx, "sed", "aggregate input size", max, true, "maxInputBytes"));
            }
            Err(Code::NoSpace) => return Err(Fail::Mem(MemError::Ceiling)),
            _ => {}
        }
        Ok(())
    }

    /// Acquires the inputs: all operands at once, or one `-i` operand at a time (§5.5, §5.6).
    #[inline(never)]
    fn step_inputs(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if let Some(inputs) = self.inputs.as_mut() {
                if let Some(poll) = inputs.poll(ctx, outcome.take())? {
                    return Ok(Some(poll));
                }
                if self.in_place {
                    if inputs.first_failed().is_some() {
                        self.drop_operand();
                        let name = self.operands.get(self.operand).map_or(b"".as_slice(), KBytes::as_slice);
                        support::write_stderr_parts(ctx, &[b"sed: ", name, b": No such file or directory\n"])?;
                        self.status = 1;
                        self.operand = self.operand.saturating_add(1);
                        continue;
                    }
                    let bytes = inputs.inputs().iter().map(|i| i.data.len()).sum::<u64>();
                    self.aggregate = self.aggregate.saturating_add(bytes);
                    self.machine.restart(&self.prog)?;
                    self.scan = LineScan::new(ctx.live_budget());
                } else if let Some((index, _)) = inputs.first_failed() {
                    // §5.5: one unreadable operand stops the whole run with status 1.
                    let name = inputs.operands().get(index).map_or(b"".as_slice(), KBytes::as_slice);
                    support::write_stderr_parts(ctx, &[b"sed: ", name, b": No such file or directory\n"])?;
                    return Ok(Some(CmdPoll::Done(1)));
                }
                self.phase = match self.in_place {
                    true => Phase::Run,
                    false => Phase::Truncate,
                };
                return Ok(None);
            }
            let Some(inputs) = self.next_operand(ctx)? else {
                self.phase = Phase::Final;
                self.cursor = 0;
                self.chunk = 0;
                return Ok(None);
            };
            self.inputs = Some(inputs);
        }
    }

    /// Starts the acquisition of the next input set (§5.5, §5.6). `-` is skipped under `-i`.
    #[inline(never)]
    fn next_operand(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<Inputs>, Fail> {
        if self.in_place {
            while let Some(name) = self.operands.get(self.operand) {
                let dash = name.as_slice() == b"-";
                if !dash {
                    let mut one = KVec::new_in(ctx.live_budget());
                    one.try_push(name.try_clone()?)?;
                    let mut inputs = Inputs::new(ctx, "sed", one, Dash::Stdin)?;
                    inputs.set_aggregate(self.aggregate);
                    return Ok(Some(inputs));
                }
                self.operand = self.operand.saturating_add(1);
            }
            return Ok(None);
        }
        let mut list = KVec::new_in(ctx.live_budget());
        for name in self.operands.iter() {
            list.try_push(name.try_clone()?)?;
        }
        let mut inputs = Inputs::new(ctx, "sed", list, Dash::Stdin)?;
        inputs.set_aggregate(self.aggregate);
        Ok(Some(inputs))
    }

    /// Releases the acquired operand, keeping the aggregate count (§5.7).
    fn drop_operand(&mut self) {
        self.inputs = None;
        self.machine.set_operand(None);
    }

    /// Fills the one-line lookahead: `Ok(false)` means the caller must yield first.
    #[inline(never)]
    fn fill_look(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        let Some(inputs) = self.inputs.as_ref() else { return Ok(true) };
        let scan = &mut self.scan;
        match scan.poll_line(ctx, inputs)? {
            LineStep::Line(line) => {
                self.look = Some(line);
                self.look_filled = true;
                Ok(true)
            }
            LineStep::Yield => Ok(false),
            LineStep::Done => {
                self.look = None;
                self.look_filled = true;
                Ok(true)
            }
        }
    }

    #[inline(never)]
    fn step_run(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        loop {
            let at_last;
            if self.running {
                // Resume the program where the last yield left it.
                if !self.look_filled && !self.fill_look(ctx)? {
                    return Ok(CmdPoll::Yield);
                }
                at_last = self.look.is_none();
            } else {
                if self.cur.is_none() {
                    if !self.look_filled && !self.fill_look(ctx)? {
                        return Ok(CmdPoll::Yield);
                    }
                    match self.look.take() {
                        Some(line) => {
                            self.cur = Some(line);
                            self.look_filled = false;
                        }
                        None => {
                            // `N` at the end of input prints the pattern once (§5.4).
                            if self.pending == ReadNext::Append {
                                exec::finish_append(ctx, &mut self.machine)?;
                            }
                            return self.finish_operand();
                        }
                    }
                }
                if !self.look_filled && !self.fill_look(ctx)? {
                    return Ok(CmdPoll::Yield);
                }
                at_last = self.look.is_none();
                let Some(line) = self.cur.take() else { continue };
                let cap = ctx.limits().vals[I_STRING_LENGTH];
                if line.text.len() as u64 > cap {
                    let fail = support::limit(ctx, "sed", "string length", cap, true, "maxStringLength");
                    return limit_poll(ctx, fail);
                }
                self.machine.set_operand(self.operand_of(line.operand));
                let kind = core::mem::replace(&mut self.pending, ReadNext::Cycle);
                let next = self.machine.line_no.saturating_add(1);
                match kind {
                    ReadNext::Cycle => self.machine.start_cycle(next, line.text, line.newline),
                    ReadNext::Replace => self.machine.replace_line(next, line.text, line.newline),
                    ReadNext::Append => {
                        let fail = exec::append_line(ctx, &mut self.machine, next, line.text, line.newline);
                        if let Err(fail) = fail {
                            return match fail {
                                Fail::CmdLimit { .. } => limit_poll(ctx, fail),
                                other => Err(other),
                            };
                        }
                    }
                }
                self.running = true;
            }
            let step = match exec::run(ctx, &mut self.machine, &self.prog, &mut self.regexes, at_last, &self.operands) {
                Ok(step) => step,
                Err(fail @ Fail::CmdLimit { .. }) => return limit_poll(ctx, fail),
                Err(e) => return Err(e),
            };
            match step {
                Step::NeedLine(kind) => {
                    self.pending = kind;
                    self.running = false;
                }
                Step::Yield => return Ok(CmdPoll::Yield),
                Step::Quit => {
                    self.stop = self.in_place;
                    return self.finish_operand();
                }
            }
        }
    }

    /// The operand index `F` reports; a `-i` operand is the file being edited (§5.4, §5.6).
    fn operand_of(&self, line: Option<usize>) -> Option<usize> {
        match self.in_place {
            true => Some(self.operand),
            false => line,
        }
    }

    /// Ends the current operand: `-i` commits it, otherwise stdout is flushed (§5.5, §5.6).
    #[inline(never)]
    fn finish_operand(&mut self) -> Result<CmdPoll, Fail> {
        self.running = false;
        self.pending = ReadNext::Cycle;
        self.look = None;
        self.look_filled = false;
        self.step = STEP_BACKUP;
        self.chunk = 0;
        self.link = false;
        self.mode = None;
        self.io = None;
        self.phase = match self.in_place {
            true => Phase::Mutate,
            false => Phase::Final,
        };
        self.cursor = 0;
        Ok(CmdPoll::Yield)
    }

    /// Writes `F<SUFFIX>`, replaces a symbolic link, then writes `F` (§5.6 steps 3 and 4).
    #[inline(never)]
    fn step_mutate(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if let Some(access) = self.io.as_mut() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        self.io = None;
                        match reply {
                            Ok(VfsReply::Info(info)) => {
                                self.link = info.kind == Kind::Symlink;
                                self.mode = if self.link { None } else { Some(info.mode) };
                                self.step = if self.link { STEP_REMOVE } else { STEP_RESULT };
                            }
                            Ok(_) => {
                                if self.step == STEP_REMOVE {
                                    self.step = STEP_RESULT;
                                } else {
                                    self.chunk = self.chunk.saturating_add(1);
                                }
                            }
                            Err(code) => {
                                let sink = match self.step {
                                    STEP_BACKUP => Sink::Backup,
                                    _ => Sink::Result,
                                };
                                let path = self.sink_path(ctx.live_budget(), sink)?;
                                self.write_failed(ctx, path.as_slice(), code)?;
                                self.phase = Phase::Flush;
                                return Ok(None);
                            }
                        }
                    }
                }
                continue;
            }
            match self.step {
                STEP_BACKUP => {
                    if self.suffix.is_empty() {
                        self.step = STEP_STAT;
                        self.chunk = 0;
                        continue;
                    }
                    if self.write_chunk(ctx, Sink::Backup)? {
                        continue;
                    }
                    self.step = STEP_STAT;
                    self.chunk = 0;
                }
                STEP_STAT => {
                    let path = self.sink_path(ctx.live_budget(), Sink::Result)?;
                    self.io = Some(VfsAccess::stat(ctx, path.as_slice(), false)?);
                }
                STEP_REMOVE => {
                    let path = self.sink_path(ctx.live_budget(), Sink::Result)?;
                    self.io = Some(VfsAccess::remove(ctx, path.as_slice(), false, false)?);
                }
                _ => {
                    if self.write_chunk(ctx, Sink::Result)? {
                        continue;
                    }
                    self.inputs = None;
                    self.step = STEP_BACKUP;
                    self.chunk = 0;
                    if self.stop {
                        self.phase = Phase::Final;
                        self.cursor = 0;
                        return Ok(None);
                    }
                    self.operand = self.operand.saturating_add(1);
                    self.phase = Phase::Inputs;
                    return Ok(None);
                }
            }
        }
    }

    /// Writes each `w` buffer in first occurrence order, empty ones included (§5.5).
    #[inline(never)]
    fn step_final(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if let Some(access) = self.io.as_mut() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        self.io = None;
                        if let Err(code) = reply {
                            let path = self.sink_path(ctx.live_budget(), Sink::Slot(self.cursor))?;
                            self.write_failed(ctx, path.as_slice(), code)?;
                            self.phase = Phase::Flush;
                            return Ok(None);
                        }
                        self.cursor = self.cursor.saturating_add(1);
                    }
                }
                continue;
            }
            let mut next = None;
            while self.cursor < self.norms.len() {
                let slot = self.cursor;
                if self.kinds[slot] & KIND_WRITE != 0 {
                    next = Some(slot);
                    break;
                }
                self.cursor = self.cursor.saturating_add(1);
            }
            let Some(slot) = next else {
                self.cursor = 0;
                self.phase = Phase::Flush;
                return Ok(None);
            };
            if !self.write_chunk(ctx, Sink::Slot(slot))? {
                self.cursor = self.cursor.saturating_add(1);
            }
        }
    }

    /// Flushes stdout, then whatever `/dev/stdout` received while `-i` held the file buffer (§5.5).
    #[inline(never)]
    fn step_flush(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        if !self.in_place {
            if let CmdPoll::Yield = support::flush_chunks(ctx, &self.machine.out, &mut self.written)? {
                return Ok(CmdPoll::Yield);
            }
        }
        if let CmdPoll::Yield = support::flush_chunks(ctx, &self.machine.streams, &mut self.written)? {
            return Ok(CmdPoll::Yield);
        }
        Ok(CmdPoll::Done(self.status))
    }

    /// Writes chunk `self.chunk` of `sink`: `Ok(false)` when the sink has no more bytes (§5.6).
    #[inline(never)]
    fn write_chunk(&mut self, ctx: &mut CmdCtx<'_>, sink: Sink) -> Result<bool, Fail> {
        let Some(data) = self.sink_chunk(sink, self.chunk) else { return Ok(false) };
        let mut buf = KBytes::new_in(ctx.live_budget());
        buf.try_extend_from_slice(data)?;
        let path = self.sink_path(ctx.live_budget(), sink)?;
        let append = self.chunk > 0;
        let mode = if sink == Sink::Result && !append { self.mode } else { None };
        self.io = Some(VfsAccess::write_all(ctx, path.as_slice(), buf.as_slice(), append, false, mode, None)?);
        Ok(true)
    }

    /// The `index`-th 64 KiB slice of a sink; an empty file still has one empty slice.
    fn sink_chunk(&self, sink: Sink, index: usize) -> Option<&[u8]> {
        match sink {
            Sink::Backup => {
                let inputs = self.inputs.as_ref()?;
                chunk_of(&inputs.inputs().first()?.data, index)
            }
            Sink::Result => chunk_of(&self.machine.out, index),
            Sink::Slot(slot) => {
                let buf = self.machine.writes.get(slot)?;
                if index != 0 {
                    return None;
                }
                Some(buf.as_slice())
            }
        }
    }

    /// The path of a sink, as written and as reported (§5.5, `P-L13-12`).
    fn sink_path(&self, budget: &Budget, sink: Sink) -> Result<KBytes, Fail> {
        let mut path = KBytes::new_in(budget);
        match sink {
            Sink::Backup | Sink::Result => {
                if let Some(name) = self.operands.get(self.operand) {
                    path.try_extend_from_slice(name.as_slice())?;
                }
                if sink == Sink::Backup {
                    path.try_extend_from_slice(self.suffix.as_slice())?;
                }
            }
            Sink::Slot(slot) => {
                if let Some(name) = self.norms.get(slot) {
                    path.try_extend_from_slice(name.as_slice())?;
                }
            }
        }
        Ok(path)
    }

    /// `sed: couldn't open file <F>: <reason>`, status 1 (§5.5).
    fn open_failed(&self, ctx: &mut CmdCtx<'_>, name: &[u8], code: Code) -> Result<CmdPoll, Fail> {
        support::write_stderr_parts(
            ctx,
            &[b"sed: couldn't open file ", name, b": ", fs_err::reason(code).as_bytes(), b"\n"],
        )?;
        Ok(CmdPoll::Done(1))
    }

    /// `sed: couldn't write <F>: <reason>`, status 1, no further write (§5.5, §5.6).
    fn write_failed(&mut self, ctx: &mut CmdCtx<'_>, path: &[u8], code: Code) -> Result<(), Fail> {
        if code == Code::NoSpace {
            return Err(Fail::Mem(MemError::Ceiling));
        }
        support::write_stderr_parts(
            ctx,
            &[b"sed: couldn't write ", path, b": ", fs_err::reason(code).as_bytes(), b"\n"],
        )?;
        self.status = 1;
        Ok(())
    }
}

/// The `index`-th 64 KiB slice of a chunked buffer; an empty buffer has one empty slice.
fn chunk_of(data: &KChunks, index: usize) -> Option<&[u8]> {
    if data.is_empty() {
        return if index == 0 { Some(b"") } else { None };
    }
    data.chunks().nth(index)
}

/// One file-table use, or nothing for a missing name (a no-op command).
fn mark(uses: &mut KVec<u8>, file: u32, kind: u8) -> Result<(), Fail> {
    if let Some(cell) = uses.get_mut(file as usize) {
        *cell |= kind;
    }
    Ok(())
}

/// A copy of `name` in the live budget.
fn bytes_of(ctx: &CmdCtx<'_>, name: &[u8]) -> Result<KBytes, Fail> {
    let mut out = KBytes::new_in(ctx.live_budget());
    out.try_extend_from_slice(name)?;
    Ok(out)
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
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail> {
        loop {
            let step = match self.phase {
                Phase::Scripts => self.step_scripts(ctx, outcome.take())?,
                Phase::Prepare => self.step_prepare(ctx)?,
                Phase::Truncate => self.step_truncate(ctx, outcome.take())?,
                Phase::Aids => self.step_aids(ctx, outcome.take())?,
                Phase::Inputs => self.step_inputs(ctx, outcome.take())?,
                Phase::Run => return self.step_run(ctx),
                Phase::Mutate => self.step_mutate(ctx, outcome.take())?,
                Phase::Final => self.step_final(ctx, outcome.take())?,
                Phase::Flush => return self.step_flush(ctx),
            };
            if let Some(poll) = step {
                return Ok(poll);
            }
        }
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
        let opts = Opts { script: script.as_bytes(), ..Opts::default() };
        let mut f = Fiber::spawn(sh.clone(), None, &opts).ok().unwrap();
        let (mut out, mut err) = (std::vec::Vec::new(), std::vec::Vec::new());
        let r = loop {
            match f.run(200_000) {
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
    fn cycles_holds_and_branches() {
        check(&shell(FILES, &[]), &[
("printf 'a\\nb\\nc\\n' | sed 'n;d'", 0, "a\nc\n", ""), ("printf 'a\\nb\\nc\\n' | sed -n 'n;p'", 0, "b\n", ""),
("printf a | sed -n 'n;p'", 0, "", ""), ("printf a | sed n", 0, "a\n", ""),
("printf 'a\\nb\\nc\\n' | sed 'n;s/^/X/'", 0, "a\nXb\nc\n", ""), ("printf 'a\\nb\\n' | sed -n 's/a/x/;n;t;p'", 0, "b\n", ""),
("printf 'a\\nb\\nc\\n' | sed 'N;s/\\n/+/'", 0, "a+b\nc\n", ""), ("printf 'a\\nb\\nc\\n' | sed -n 'N;p'", 0, "a\nb\n", ""),
("printf 'a\\nb\\n' | sed -n 'N;N;p'", 0, "", ""), ("printf 'a\\nb' | sed 'N;N'", 0, "a\nb", ""),
("sed 'N;s/\\n/+/;P;D' a.txt", 0, "one+two\nthree\n", ""), ("printf 'a\\nb\\nc\\n' | sed '$!N;P;D'", 0, "a\nb\nc\n", ""),
("printf 'a\\nb\\nc\\n' | sed -n 'N;=;D'", 0, "2\n3\n", ""), ("printf 'a\\n\\n\\nb\\n' | sed '/^$/N;/\\n$/D'", 0, "a\n\nb\n", ""),
("printf 'a\\nb\\nc\\n' | sed -n 'H;${x;p}'", 0, "a\nb\nc\n", ""), ("printf 'a\\nb\\nc\\n' | sed '1!G;h;$!d'", 0, "c\nb\na\n", ""),
("printf 'a\\nb\\nc\\n' | sed x", 0, "\na\nb\n", ""), ("printf 'a\\nb\\nc\\n' | sed G", 0, "a\n\nb\n\nc\n\n", ""),
("printf 'a\\nb\\nc\\n' | sed '1h;2g'", 0, "a\na\nc\n", ""), ("printf 'a\\nb\\nc\\n' | sed 'h;d;x'", 0, "", ""),
("sed ':a;N;$!ba;s/\\n/,/g' a.txt", 0, "one,two,three\n", ""), ("sed 's/o/0/;Tx;s/$/!/;:x' a.txt", 0, "0ne!\ntw0!\nthree\n", ""),
("sed 'b;s/o/0/' a.txt", 0, "one\ntwo\nthree\n", ""), ("sed ':;p' a.txt", 0, "one\none\ntwo\ntwo\nthree\nthree\n", ""),
("sed 'b nowhere' a.txt", 1, "", "sed: undefined label 'nowhere'\n"), ("sed -n 'b a b;p' a.txt", 1, "", "sed: undefined label 'a'\n"),
("sed -n ': a ;p' a.txt", 0, "one\ntwo\nthree\n", ""), ("printf '1\\n2\\n3\\n' | sed 's/1/x/;t a;s/$/-/;b;:a;s/$/+/'", 0, "x+\n2-\n3-\n", ""),
("printf 'a\\nb\\n' | sed 's/a/x/;N;t;s/$/!/'", 0, "x\nb\n", ""), ("printf 'a\\nb\\n' | sed -n '1{N;s/a/x/;D};t;p'", 0, "", ""),
        ]);
    }

    #[test]
    fn text_transliteration_and_listing() {
        check(&shell(FILES, &[]), &[
("sed 'a hello' a.txt", 0, "one\nhello\ntwo\nhello\nthree\nhello\n", ""), ("sed '1i\\  hi' a.txt", 0, "  hi\none\ntwo\nthree\n", ""),
("sed '1a\\\ntwo\\\nlines' a.txt", 0, "one\ntwo\nlines\ntwo\nthree\n", ""), ("sed 'a  lead trail  ' b.txt", 0, "x\nlead trail  \ny\nlead trail  \n", ""),
("sed a a.txt", 0, "one\n\ntwo\n\nthree\n\n", ""), ("sed 'a\\' a.txt", 0, "one\n\\\ntwo\n\\\nthree\n\\\n", ""),
("sed -e 'a\\' -e xx a.txt", 0, "one\nxx\ntwo\nxx\nthree\nxx\n", ""), ("sed '$a end;p' a.txt", 0, "one\ntwo\nthree\nend;p\n", ""),
("sed '1{a x;}' a.txt", 1, "", "sed: unmatched brace in grouped commands\n"), ("sed 'a\\tx' b.txt", 0, "x\n\tx\ny\n\tx\n", ""),
("sed '2c\\\nCC' a.txt", 0, "one\nCC\nthree\n", ""), ("sed '1,2!c CC' a.txt", 0, "one\ntwo\nCC\n", ""),
("printf 'a\\nb\\nc\\n' | sed '2c X\ns/^/y/'", 0, "ya\nX\nyc\n", ""), ("echo abc | sed y/abc/xyz/", 0, "xyz\n", ""),
("echo 'a/b\\c' | sed 'y/\\/\\\\/|_/'", 0, "a|b_c\n", ""), ("echo abc | sed 'y/aa/xy/'", 0, "xbc\n", ""),
("echo abc | sed y/abc/xy/", 1, "", "sed: transliteration sets must have same length\n"),
("echo abc | sed 'y|abc|xyz|g'", 1, "", "sed: invalid command: extra text at the end of a transform command\n"),
("sed = a.txt b.txt", 0, "1\none\n2\ntwo\n3\nthree\n4\nx\n5\ny\n", ""), ("sed -n '$=' a.txt", 0, "3\n", ""),
("printf 'a\\tb\\001\\177\\\\\\n' | sed -n l", 0, "a\\tb\\001\\177\\\\$\n", ""), ("sed -n 'l 4' a.txt", 1, "", "sed: command expected\n"),
("sed z a.txt", 0, "\n\n\n", ""), ("sed -n '2z;p' a.txt", 0, "one\n\nthree\n", ""),
        ]);
    }

    #[test]
    fn execution_limits() {
        let out = shell(FILES, &[("maxStringLength", 24)]);
        check(&out, &[("sed p a.txt; echo after $?", 0, "after 126\n", "sed: sed: output size limit exceeded (24 bytes)\n")]);
        let tok = shell(FILES, &[("maxArrayElements", 3)]);
        check(&tok, &[("sed 'p;p;p;p;p;p;p;p' a.txt; echo after", 126, "", "bash: sed: token limit exceeded (3)\n")]);
        let iter = shell(FILES, &[("maxSedIterations", 4)]);
        check(&iter, &[
("sed ':a;ba' a.txt; echo after $?", 0, "after 126\n", "sed: sed: command execution exceeded maximum iterations (4)\n"),
("printf 'a\nb\nc\nd\n' | sed -n 'N;$!{P;D};p'", 0, "a\nb\nc\nd\n", ""),
("printf 'a\n' | sed -n '1h;G;D'", 126, "", "sed: sed: command execution exceeded maximum iterations (4)\n"),
        ]);
    }

    #[test]
    fn in_place_edits_each_operand() {
        check(&shell(FILES, &[]), &[
("printf 'one\ntwo\nthree\n' > f; sed -i s/o/0/ f; cat f", 0, "0ne\ntw0\nthree\n", ""),
("printf 'x\ny\n' > f; sed -ni 2p f; cat f", 0, "y\n", ""),
("printf 'a\nb\n' > f; printf 'c\nd\n' > g; sed -i = f g; cat f g", 0, "1\na\n2\nb\n1\nc\n2\nd\n", ""),
("printf 'a\nb\n' > f; printf 'c\nd\n' > g; sed -i x f g; cat f g", 0, "\na\n\nc\n", ""),
("printf 'a\nb\n' > f; printf 'c\nd\n' > g; sed -i '$d' f g; cat f g", 0, "a\nc\n", ""),
("printf 'a\nb\n' > f; sed -i q f; cat f", 0, "a\n", ""),
("printf 'a\nb\n' > f; printf 'c\nd\n' > g; sed -i q f g; cat f g", 0, "a\nc\nd\n", ""),
("printf 'a\nb\n' > f; sed -i.bak s/a/x/ f; cat f f.bak", 0, "x\nb\na\nb\n", ""),
("printf 'a\nb' > f; sed -i s/a/c/ f; cat f", 0, "c\nb", ""),
("printf 'a\nb\n' > f; ln -s f l; sed -i s/a/x/ l; cat l f", 0, "x\nb\na\nb\n", ""),
("printf 'a\nb\n' > f; chmod 600 f; sed -i p f; stat -c %a f", 0, "600\n", ""),
("printf 'a\nb\n' > f; sed -i p f f; cat f", 0, "a\na\na\na\nb\nb\nb\nb\n", ""),
("sed -i p; echo $?", 0, "1\n", "sed: -i requires at least one file argument\n"),
("sed -i p nofile; echo $?", 0, "1\n", "sed: nofile: No such file or directory\n"),
("printf 'a\nb\n' > f; sed -i p f -; cat f", 0, "a\na\nb\nb\n", ""),
        ]);
    }

    #[test]
    fn read_write_and_name_commands() {
        check(&shell(FILES, &[]), &[
("printf 'a\n' > f; printf 'x\ny\n' > g; sed 'r g' f", 0, "a\nx\ny\n", ""),
("printf 'a\n' > f; sed 'r nope' f", 0, "a\n", ""),
("printf 'a\n' > f; : > g; sed 'r g' f", 0, "a\n", ""),
("printf 'a\n' > f; printf 'x' > g; sed 'r g' f", 0, "a\nx\n", ""),
("printf 'a\nb\nc\n' > f; printf 'x\ny\n' > g; sed 'R g' f", 0, "a\nx\nb\ny\nc\n", ""),
("printf 'a\nb\nc\n' > f; printf 'p\nq' > g; sed 'R g' f", 0, "a\np\nb\nq\nc\n", ""),
("printf 'a\nb\nc\n' > f; sed 'R f' f", 0, "a\na\nb\nb\nc\nc\n", ""),
("printf 'a\nb\n' > f; printf 'z\n' > o; sed 'w o' f; cat o", 0, "a\nb\na\nb\n", ""),
("printf 'a\nb\n' > f; printf 'z\n' > o; sed -n '/zz/w o' f; cat o", 0, "", ""),
("printf 'a\nb\n' > f; printf 'z\n' > o; sed -n 'w o;p' f; cat o", 0, "a\nb\na\nb\n", ""),
("printf 'a\nb\n' > f; sed 'N;W o' f; cat o", 0, "a\nb\na\n", ""),
("printf 'a\nb\n' > f; sed -n 's/a/x/w o' f; cat o", 0, "x\n", ""),
("printf 'a\nb\n' > f; sed -n 'w /dev/stdout' f", 0, "a\nb\n", ""),
("printf 'a\nb\n' > f; sed -n 'w /dev/stderr' f", 0, "", "a\nb\n"),
("printf 'a\n' > f; sed -n 'w /nodir/x' f; echo $?", 0, "1\n", "sed: couldn't open file /nodir/x: No such file or directory\n"),
("printf 'a\n' > f; sed 'w /nodir/x' f; echo after $?", 0, "after 1\n", "sed: couldn't open file /nodir/x: No such file or directory\n"),
("sed -n F a.txt b.txt", 0, "a.txt\na.txt\na.txt\nb.txt\nb.txt\n", ""),
("printf 'a\n' | sed -n F", 0, "-\n", ""),
("sed v a.txt", 0, "one\ntwo\nthree\n", ""),
("sed 'v 4.2' b.txt", 0, "x\ny\n", ""),
("sed 1e a.txt", 1, "", "sed: e command (shell execution) is not supported in sandboxed environment\n"),
("sed 'e echo hi' a.txt", 1, "", "sed: e command (shell execution) is not supported in sandboxed environment\n"),
("sed s/o/0/e a.txt", 1, "", "sed: e command (shell execution) is not supported in sandboxed environment\n"),
        ]);
    }
}
