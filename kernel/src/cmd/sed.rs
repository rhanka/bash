// `sed` (spec L13 §5): options, script assembly, the resumable frame and all I/O.
use super::sed_core::exec::{Machine, Step};
use super::sed_core::{exec, parse, Op, Program, ReadNext};
use core::mem::ManuallyDrop;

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

/// The buffers a `sed` run owns, and the filesystem access in flight. The frame keeps them in
/// `ManuallyDrop` and gives them back in `Frame::release`: rule R10 counts one drop glue per
/// owned type, so the boxed frame holds only scalars of its own and releases these by hand.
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
    /// `None` until the inputs are acquired; `-i` replaces it operand by operand (§5.6). Only
    /// `set_inputs` and `clear_inputs` write it, so its drop glue is never instantiated.
    inputs: ManuallyDrop<Option<Inputs>>,
    scan: LineScan,
    /// The line that starts the next cycle, with its trailing newline.
    cur: KBytes,
    /// The one-line lookahead; `look_ok` false is the end of input.
    look: KBytes,
    /// `-i` suffix, literally as typed (§5.1, `P-L13-12`).
    suffix: KBytes,
    /// Program file index to its `w`, `W` or `s///w` destination: a slot or a stream sink, then one
    /// slot per normalized name (§5.5).
    keys: KVec<u32>,
    /// Program file index to the slot its `r`/`R` reads, `u32::MAX` when the name owns no slot (§5.5).
    aids: KVec<u32>,
    norms: KVec<KBytes>,
    spells: KVec<KBytes>,
    kinds: KVec<u8>,
    /// The write, truncation, stat, removal or `-i` access in flight (§5.5, §5.6).
    io: Option<VfsAccess>,
}

struct Frame {
    owned: ManuallyDrop<Owned>,
    phase: Phase,
    quiet: bool,
    extended: bool,
    /// `-i` (§5.1).
    in_place: bool,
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
    /// Operand index of the line the cycle runs on, `None` for standard input (§5.4 `F`).
    line_operand: Option<usize>,
    /// Operand index of the lookahead line, moved into `line_operand` by the cycle start.
    look_operand: Option<usize>,
    /// The read the program is waiting for (§5.4).
    pending: ReadNext,
    written: u64,
    /// Exit status accumulated by `-i` operand failures (§5.5).
    status: i32,
    /// The `-i` operand being edited, then the `w` slot being written (§5.6).
    operand: usize,
    /// `q` or `Q` under `-i`: the current operand is committed, no other is read (§5.6).
    stop: bool,
    /// Slot walk of the prepare, truncation, read and finalization phases (§5.5).
    cursor: usize,
    /// Chunk of the sink in flight, and the `-i` step it belongs to (§5.6).
    chunk: usize,
    step: u8,
    link: bool,
    /// Mode the current `-i` operand had before the edit (`P-L13-11`).
    mode: Option<u32>,
}

impl Owned {
    /// Puts the next input set in place, giving the previous one back first (§5.5).
    fn set_inputs(&mut self, inputs: Inputs) {
        self.clear_inputs();
        self.inputs = ManuallyDrop::new(Some(inputs));
    }

    /// Gives the acquired inputs back, then forgets the value: dropping an `Option<Inputs>` would
    /// cost one R10 site, and `Inputs::release` frees the same buffers and container handles.
    fn clear_inputs(&mut self) {
        if let Some(inputs) = self.inputs.as_mut() {
            inputs.release();
        }
        self.inputs = ManuallyDrop::new(None);
    }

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
        match self.inputs.as_ref() {
            Some(inputs) => self.scan.poll_line(ctx, inputs),
            None => Ok(LineStep::Done),
        }
    }

    /// Runs the program until the cycle ends.
    fn exec(&mut self, ctx: &mut CmdCtx<'_>, at_last: bool) -> Result<Step, Fail> {
        exec::run(ctx, &mut self.machine, &self.prog, &mut self.regexes, at_last, &self.operands)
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
        inputs: ManuallyDrop::new(None),
        scan: LineScan::new(&budget),
        cur: KBytes::new_in(&budget),
        look: KBytes::new_in(&budget),
        suffix: KBytes::new_in(&budget),
        keys: KVec::new_in(&budget),
        aids: KVec::new_in(&budget),
        norms: KVec::new_in(&budget),
        spells: KVec::new_in(&budget),
        kinds: KVec::new_in(&budget),
        io: None,
    };
    let mut frame = Frame {
        owned: ManuallyDrop::new(owned),
        phase: Phase::Scripts,
        quiet: false,
        extended: false,
        in_place: false,
        part_index: 0,
        aggregate: 0,
        cur_ok: false,
        cur_nl: false,
        look_ok: false,
        look_nl: false,
        look_filled: false,
        active: false,
        at_last: false,
        line_operand: None,
        look_operand: None,
        pending: ReadNext::Cycle,
        written: 0,
        status: 0,
        operand: 0,
        stop: false,
        cursor: 0,
        chunk: 0,
        step: STEP_BACKUP,
        link: false,
        mode: None,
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
                            self.owned.suffix.truncate(0);
                            let rest = word.get(j + 1..).unwrap_or(b"");
                            self.owned.suffix.try_extend_from_slice(rest)?;
                            break;
                        }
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
        let slots = self.build_slots(ctx)?;
        if self.in_place && self.owned.operands.is_empty() {
            support::write_stderr_parts(ctx, &[b"sed: -i requires at least one file argument\n"])?;
            return Ok(Some(CmdPoll::Done(1)));
        }
        let keys = core::mem::replace(&mut self.owned.keys, KVec::new_in(ctx.live_budget()));
        let aids = core::mem::replace(&mut self.owned.aids, KVec::new_in(ctx.live_budget()));
        {
            let owned = &mut *self.owned;
            let budget = ctx.live_budget().clone();
            owned.machine.fill(&budget, &owned.prog, empty_re, max_iterations, keys, aids, slots)?;
            owned.machine.set_in_place(self.in_place);
        }
        self.phase = Phase::Prepare;
        Ok(None)
    }

    /// Resolves the `r`, `R`, `w`, `W` and `s///w` names: one slot per normalized path (§5.5), and a
    /// read key and a write key per file-table entry, which a stream destination separates. A write
    /// destination gets its slot in the order the program first writes it, so the slot order is the
    /// finalization order (§5.5). Consumes the file table, which nothing reads once the slots exist.
    #[inline(never)]
    fn build_slots(&mut self, ctx: &mut CmdCtx<'_>) -> Result<usize, Fail> {
        let files = core::mem::replace(&mut self.owned.prog.files, KVec::new_in(ctx.live_budget()));
        let mut uses = KVec::new_in(ctx.live_budget());
        for _ in 0..files.len() {
            uses.try_push(0u8)?;
        }
        for cmd in self.owned.prog.cmds.iter() {
            match &cmd.op {
                Op::ReadFile { file, .. } => mark(&mut uses, *file, KIND_READ)?,
                Op::WriteFile { file, .. } => mark(&mut uses, *file, KIND_WRITE)?,
                Op::Sub(sub) => mark(&mut uses, sub.write, KIND_WRITE)?,
                _ => {}
            }
        }
        let mut keys = KVec::new_in(ctx.live_budget());
        let mut aids = KVec::new_in(ctx.live_budget());
        for _ in 0..files.len() {
            keys.try_push(u32::MAX)?;
            aids.try_push(u32::MAX)?;
        }
        for index in 0..self.owned.prog.cmds.len() {
            let file = match self.owned.prog.cmds.get(index).map(|cmd| &cmd.op) {
                Some(Op::WriteFile { file, .. }) => *file,
                Some(Op::Sub(sub)) => sub.write,
                _ => u32::MAX,
            };
            if file == u32::MAX || keys.get(file as usize) != Some(&u32::MAX) {
                continue;
            }
            let used = uses.get(file as usize).copied().unwrap_or(0);
            let (write, read) = self.slot(ctx, name_of(&files, file), used)?;
            if let Some(cell) = keys.get_mut(file as usize) {
                *cell = write;
            }
            if let Some(cell) = aids.get_mut(file as usize) {
                *cell = read;
            }
        }
        for index in 0..files.len() {
            if keys.get(index) == Some(&u32::MAX) {
                let used = uses[index];
                let (write, read) = self.slot(ctx, name_of(&files, index as u32), used)?;
                if let Some(cell) = keys.get_mut(index) {
                    *cell = write;
                }
                if let Some(cell) = aids.get_mut(index) {
                    *cell = read;
                }
            }
        }
        self.owned.keys = keys;
        self.owned.aids = aids;
        Ok(self.owned.norms.len())
    }

    /// The write and read keys of one name, merging spellings of the same normalized path (§5.5). A
    /// NUL names no path, a write to a normalized `/dev/stdout` or `/dev/stderr` is a stream, and each
    /// lookup comparison is work (§4.3.1).
    #[inline(never)]
    fn slot(&mut self, ctx: &mut CmdCtx<'_>, name: &[u8], used: u8) -> Result<(u32, u32), Fail> {
        let owned = &mut *self.owned;
        let norm = match (name.contains(&0), ctx.vfs().resolve(ctx.cwd(), name)) {
            (false, Ok(path)) => path,
            _ => {
                let slot = owned.norms.len() as u32;
                owned.norms.try_push(KBytes::new_in(ctx.live_budget()))?;
                owned.spells.try_push(bytes_of(ctx, name)?)?;
                owned.kinds.try_push(used | KIND_BROKEN)?;
                return Ok((slot, slot));
            }
        };
        let sink = match norm.as_slice() {
            b"/dev/stdout" if used & KIND_WRITE != 0 => Some(exec::SINK_OUT),
            b"/dev/stderr" if used & KIND_WRITE != 0 => Some(exec::SINK_ERR),
            _ => None,
        };
        // A stream destination reaches no file, so it owns no slot and nothing truncates or finalizes
        // that path; a read of the same name still reads the volume entry (`P-L13-15`, `P-L13-16`).
        let kinds = match sink {
            Some(_) => used & KIND_READ,
            None => used,
        };
        if kinds == 0 {
            return Ok((sink.unwrap_or(u32::MAX), u32::MAX));
        }
        for i in 0..owned.norms.len() {
            ctx.charge_work(1)?;
            if owned.norms[i].as_slice() == norm.as_slice() {
                if let Some(kind) = owned.kinds.get_mut(i) {
                    *kind |= kinds;
                }
                return Ok((sink.unwrap_or(i as u32), i as u32));
            }
        }
        let slot = owned.norms.len() as u32;
        owned.norms.try_push(norm)?;
        owned.spells.try_push(bytes_of(ctx, name)?)?;
        owned.kinds.try_push(kinds)?;
        Ok((sink.unwrap_or(slot), slot))
    }

    /// §5.1: a NUL in a `w` name is a prepare error, before the first operand is edited (§5.5): no path
    /// carries the name, so the reason is `No such file or directory`.
    #[inline(never)]
    fn step_prepare(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        while self.cursor < self.owned.norms.len() {
            let slot = self.cursor;
            let kind = self.owned.kinds[slot];
            if kind & KIND_WRITE != 0 && kind & KIND_BROKEN != 0 {
                let name = self.owned.spells[slot].as_slice();
                return Ok(Some(self.open_failed(ctx, name, Code::NotFound)?));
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
            if let Some(access) = self.owned.io.as_mut() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        self.owned.io = None;
                        if let Err(code) = reply {
                            if code == Code::NoSpace {
                                return Err(Fail::Mem(MemError::Ceiling));
                            }
                            let name = self.owned.spells[self.cursor].as_slice();
                            return Ok(Some(self.open_failed(ctx, name, code)?));
                        }
                        self.cursor = self.cursor.saturating_add(1);
                    }
                }
                continue;
            }
            let mut next = None;
            while self.cursor < self.owned.norms.len() {
                let slot = self.cursor;
                if self.owned.kinds[slot] & KIND_WRITE != 0 {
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
            self.owned.io = Some(VfsAccess::write_all(
                ctx,
                self.owned.norms[slot].as_slice(),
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
            if let Some(access) = self.owned.read.as_mut() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        self.owned.read = None;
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
            self.owned.read = Some(access);
        }
    }

    /// The next `r`/`R` source, or `None` when every slot is settled. Unreadable names stay empty.
    fn next_aid(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<VfsAccess>, Fail> {
        while self.cursor < self.owned.norms.len() {
            let slot = self.cursor;
            let kind = self.owned.kinds[slot];
            if kind & KIND_READ != 0 && kind & KIND_BROKEN == 0 {
                let max = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.aggregate);
                return Ok(Some(VfsAccess::read_all(
                    ctx,
                    self.owned.norms[slot].as_slice(),
                    max,
                )?));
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
                let Some(cell) = self.owned.machine.reads.get_mut(slot) else { return Ok(()) };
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
        loop {
            if let Some(inputs) = self.owned.inputs.as_mut() {
                if let Some(poll) = inputs.poll(ctx, outcome.take())? {
                    return Ok(Some(poll));
                }
                if self.in_place {
                    if inputs.first_failed().is_some() {
                        self.drop_operand();
                        let name = self.owned.operands.get(self.operand).map_or(b"".as_slice(), KBytes::as_slice);
                        support::write_stderr_parts(ctx, &[b"sed: ", name, b": No such file or directory\n"])?;
                        self.status = 1;
                        self.operand = self.operand.saturating_add(1);
                        continue;
                    }
                    let bytes = inputs.inputs().iter().map(|i| i.data.len()).sum::<u64>();
                    self.aggregate = self.aggregate.saturating_add(bytes);
                    {
                        let owned = &mut *self.owned;
                        owned.machine.restart(&owned.prog)?;
                    }
                    self.owned.scan = LineScan::new(ctx.live_budget());
                } else if let Some((index, _)) = inputs.first_failed() {
                    // §2.3: one unreadable operand stops the whole run with status 1.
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
            self.owned.set_inputs(inputs);
        }
    }

    /// Starts the acquisition of the next input set (§5.5, §5.6). `-` is skipped under `-i`.
    #[inline(never)]
    fn next_operand(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<Inputs>, Fail> {
        if self.in_place {
            while let Some(name) = self.owned.operands.get(self.operand) {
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
        for name in self.owned.operands.iter() {
            list.try_push(name.try_clone()?)?;
        }
        let mut inputs = Inputs::new(ctx, "sed", list, Dash::Stdin)?;
        inputs.set_aggregate(self.aggregate);
        // §2.3: the first unreadable operand ends the command, so a later limit cannot mask it.
        inputs.set_stop_on_failure();
        Ok(Some(inputs))
    }

    /// Releases the acquired operand, keeping the aggregate count (§5.7).
    fn drop_operand(&mut self) {
        self.owned.clear_inputs();
        self.owned.machine.set_operand(None);
    }

    /// Fills the one-line lookahead: `Ok(false)` means the caller must yield first.
    #[inline(never)]
    fn fill_look(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        match self.owned.poll_line(ctx)? {
            LineStep::Line(line) => {
                let LineOut { operand, text, newline } = line;
                self.owned.look = text;
                self.look_ok = true;
                self.look_nl = newline;
                self.look_operand = operand;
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
                        // `N` at the end of input prints the pattern once (§5.4).
                        if self.pending == ReadNext::Append {
                            if let Err(fail) = exec::finish_append(ctx, &mut self.owned.machine) {
                                return match fail {
                                    Fail::CmdLimit { .. } => limit_poll(ctx, fail),
                                    other => Err(other),
                                };
                            }
                        }
                        return self.finish_operand();
                    }
                    self.owned.swap_cur_look();
                    self.cur_ok = true;
                    self.cur_nl = self.look_nl;
                    self.line_operand = self.look_operand;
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
                let operand = self.operand_of(self.line_operand);
                self.owned.machine.set_operand(operand);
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
        self.active = false;
        self.pending = ReadNext::Cycle;
        self.look_ok = false;
        self.look_filled = false;
        self.step = STEP_BACKUP;
        self.chunk = 0;
        self.link = false;
        self.mode = None;
        self.owned.io = None;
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
            if let Some(access) = self.owned.io.as_mut() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        self.owned.io = None;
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
                    if self.owned.suffix.is_empty() {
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
                    self.owned.io = Some(VfsAccess::stat(ctx, path.as_slice(), false)?);
                }
                STEP_REMOVE => {
                    let path = self.sink_path(ctx.live_budget(), Sink::Result)?;
                    self.owned.io = Some(VfsAccess::remove(ctx, path.as_slice(), false, false)?);
                }
                _ => {
                    if self.write_chunk(ctx, Sink::Result)? {
                        continue;
                    }
                    self.owned.clear_inputs();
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
            if let Some(access) = self.owned.io.as_mut() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(Some(poll)),
                    VfsPoll::Ready(reply) => {
                        self.owned.io = None;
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
            while self.cursor < self.owned.norms.len() {
                let slot = self.cursor;
                if self.owned.kinds[slot] & KIND_WRITE != 0 {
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
            if let CmdPoll::Yield = support::flush_chunks(ctx, &self.owned.machine.out, &mut self.written)? {
                return Ok(CmdPoll::Yield);
            }
        }
        if let CmdPoll::Yield = support::flush_chunks(ctx, &self.owned.machine.streams, &mut self.written)? {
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
        self.owned.io = Some(VfsAccess::write_all(ctx, path.as_slice(), buf.as_slice(), append, false, mode, None)?);
        Ok(true)
    }

    /// The `index`-th 64 KiB slice of a sink; an empty file still has one empty slice.
    fn sink_chunk(&self, sink: Sink, index: usize) -> Option<&[u8]> {
        match sink {
            Sink::Backup => {
                let inputs = self.owned.inputs.as_ref()?;
                chunk_of(&inputs.inputs().first()?.data, index)
            }
            Sink::Result => chunk_of(&self.owned.machine.out, index),
            Sink::Slot(slot) => {
                let buf = self.owned.machine.writes.get(slot)?;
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
                if let Some(name) = self.owned.operands.get(self.operand) {
                    path.try_extend_from_slice(name.as_slice())?;
                }
                if sink == Sink::Backup {
                    path.try_extend_from_slice(self.owned.suffix.as_slice())?;
                }
            }
            Sink::Slot(slot) => {
                // The first spelling of the destination: both the write and its diagnostic (§5.5).
                if let Some(name) = self.owned.spells.get(slot) {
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

    /// Gives every buffer back once the command is over: `Done` ends it, and so does an error.
    fn release_when_done(&mut self, poll: &CmdPoll) {
        if matches!(poll, CmdPoll::Done(_)) {
            self.release();
        }
    }

    /// Hands each owned buffer back to its budget and empties the machine. The frame itself
    /// owns nothing that needs dropping (rule R10 counts one drop glue per owned type), so
    /// every terminal path of the command funnels here instead of relying on a destructor.
    /// Each container also drops its cloned live-budget handle and sits afterwards on the
    /// transfer account: the enclosing `ManuallyDrop` would skip that handle's destructor,
    /// and an empty container left on the live budget pins the fibre's budget node.
    fn release(&mut self) {
        let owned = &mut *self.owned;
        owned.frag.release();
        owned.texts.release();
        owned.read = None;
        owned.script.release();
        owned.positionals.release();
        owned.operands.release();
        owned.prog.release();
        owned.machine.release();
        owned.regexes.release();
        owned.scan.release();
        owned.cur.release();
        owned.look.release();
        owned.suffix.release();
        owned.keys.release();
        owned.aids.release();
        owned.norms.release();
        owned.spells.release();
        owned.kinds.release();
        owned.clear_inputs();
        owned.io = None;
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

/// The spelling of file-table entry `index`; an empty name outside the table.
fn name_of(files: &KVec<KBytes>, index: u32) -> &[u8] {
    files.get(index as usize).map_or(b"".as_slice(), KBytes::as_slice)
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
        outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail> {
        let poll = self.drive(ctx, outcome);
        match &poll {
            Ok(poll) => self.release_when_done(poll),
            Err(_) => self.release(),
        }
        poll
    }

    /// A cancelled or dropped fibre never resumes this frame again, so the hook frees the owned
    /// bag, including the access in flight, before the fibre discards it.
    fn release(&mut self) {
        Frame::release(self);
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

    /// Writes `path` once the shell exists: `Shell::create` lays the `/dev` entries out empty.
    fn seed(sh: &KRc<Shell>, path: &[u8], data: &[u8]) {
        let op = Op::WriteFile { path, data, offset: Some(0), truncate: true, mode: None, mtime_ms: None };
        let _ = sh.root.op(op);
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

    /// A NUL names no path: a `w` name holding one is a prepare error before any edit (`P-L13-14`),
    /// while `r` and `R` simply read nothing (`P-L13-16`).
    #[test]
    fn nul_in_a_file_name_never_reaches_the_volume() {
        check(&shell(FILES, &[]), &[
("printf 'a\n' > f; sed -i.bak -e s/a/b/ -e 'w bad\0path' f; echo $?; cat f; test -e f.bak; echo $?", 0, "1\na\n1\n", "sed: couldn't open file bad\0path: No such file or directory\n"),
("printf 'a\n' > f; sed -i -e 'w ./bad\0name' f; echo $?; cat f", 0, "1\na\n", "sed: couldn't open file ./bad\0name: No such file or directory\n"),
("printf 'a\n' > f; sed -e '1r bad\0path' -e '1R ./bad\0name' f; echo $?", 0, "a\n0\n", ""),
        ]);
    }

    /// Deferred writes land in the order the program first *writes* a destination, not the order it
    /// first mentions one: `r` of a symlink reads the body the earlier `w` already replaced
    /// (`P-L13-14`).
    #[test]
    fn deferred_writes_follow_the_first_write_order() {
        check(&shell(FILES, &[]), &[
("printf 'a\n' > f; printf 'a\n' > o; ln -s o alias; sed -ni -e 'r ./alias' -e 'w o' -e 's/a/b/w alias' f; cat o alias", 0, "b\nb\n", ""),
("printf 'a\n' > g; sed -ni -e 'r ./nodir2/p' -e 'w ./nodir1/q' -e 's/a/b/w ./nodir2/p' g; echo $?", 0, "1\n", "sed: couldn't write ./nodir1/q: No such file or directory\n"),
        ]);
    }

    /// A final write error names the first spelling of its destination, as the open did
    /// (`P-L13-14`).
    #[test]
    fn a_write_error_names_the_first_spelling() {
        check(&shell(FILES, &[]), &[
("printf 'a\n' > f; sed -i 'w ./missing/out' f; echo $?; cat f", 0, "1\na\n", "sed: couldn't write ./missing/out: No such file or directory\n"),
        ]);
    }

    /// Only a write use of a normalized `/dev/stdout` or `/dev/stderr` is a stream; a read of the
    /// same path is the volume entry (`P-L13-15`, `P-L13-16`), and the two uses keep separate keys.
    #[test]
    fn stream_writes_key_on_the_normalized_path() {
        check(&shell(FILES, &[]), &[
("printf 'a\n' > f; sed -n 'w /dev/./stdout' f", 0, "a\n", ""),
("printf 'a\n' > f; sed -n 'w /dev/./stderr' f", 0, "", "a\n"),
("printf 'a\n' > f; sed -n 'w /dev/./stdout' f; cat /dev/stdout", 0, "a\n", ""),
("printf 'a\n' > f; sed 'r /dev/stdout' f", 0, "a\n", ""),
("printf 'a\n' > f; sed 'r /dev/./stdout' f", 0, "a\n", ""),
        ]);
        // A read and a write of one spelling: the write reaches the stream, the read the volume
        // entry. The layout clears `/dev` at creation, so the entries are written once it exists.
        let dev = shell(FILES, &[]);
        for path in [b"/dev/stdout".as_slice(), b"/dev/stderr"] {
            seed(&dev, path, b"extra\n");
        }
        check(&dev, &[
("printf 'a\n' > f; sed -e 'r /dev/stdout' -e 'w /dev/stdout' f; cat /dev/stdout", 0, "a\na\nextra\nextra\n", ""),
("printf 'a\n' > f; sed -e 'r /dev/./stdout' -e 'w /dev/stdout' f", 0, "a\na\nextra\n", ""),
("printf 'a\n' > f; sed -e 'r /dev/./stdout' -e 'w /dev/./stdout' f", 0, "a\na\nextra\n", ""),
("printf 'a\n' > f; sed -n -e 's/a/b/w /dev/stderr' -e 'R /dev/stderr' f; cat /dev/stderr", 0, "extra\nextra\n", "b\n"),
        ]);
        // Both spellings of a source still share one `R` cursor, as for any normalized name (§5.5).
        let lines = shell(FILES, &[]);
        seed(&lines, b"/dev/stdout", b"e1\ne2\n");
        check(&lines, &[
("printf 'a\nb\n' > f; sed -n -e 'R /dev/stdout' -e 'R /dev/./stdout' f", 0, "e1\ne2\n", ""),
        ]);
    }

    /// A `w`, `W` or `s///w` record is its bytes plus the record newline, even when the pattern
    /// space already ends with one (§5.4).
    #[test]
    fn a_write_record_always_ends_with_a_newline() {
        check(&shell(FILES, &[]), &[
("printf 'a\n\n' > f; sed -n 'N;w o' f; cat o", 0, "a\n\n", ""),
("printf 'a\nb\n' > f; sed -n 'N;s/b/c\\n/w q' f; cat q", 0, "a\nc\n\n", ""),
("printf 'ab' > f; sed -n 'w r' f; cat r", 0, "ab\n", ""),
("printf 'a\nb\n' > f; sed -n 'N;W w' f; cat w", 0, "a\n", ""),
        ]);
    }

    /// §4.3.1: one work unit per comparison in the file-name table (`S-L13-4`).
    #[test]
    fn file_name_lookups_are_charged() {
        let mut script = std::string::String::from("sed");
        for k in 0..32 {
            script.push_str(&std::format!(" -e 'r a{k:02}'"));
        }
        script.push_str(" f");
        let sh = shell(&[(b"/w/f", b"")], &[("maxWorkUnits", 64)]);
        let (code, out, err) = run_fuel(&sh, &script, 200_000);
        assert_eq!((code, out.as_str()), (126, ""), "name table charge");
        assert!(err.contains("aggregate work"), "{err}");
        check(&sh, &[("sed -n p f; echo $?", 0, "0\n", "")]);
        check(&shell(&[(b"/w/f", b"")], &[]), &[(script.as_str(), 0, "", "")]);
    }

    /// The release hook frees the access in flight, path and payload included, and stays a no-op
    /// once the bag is empty: a cancelled fibre never resumes the frame, so nothing else frees it.
    #[test]
    fn release_frees_the_access_in_flight() -> Result<(), String> {
        let sh = shell(&[(b"/w/f", b"a\n")], &[]);
        let opts = Opts { script: b"exit", ..Opts::default() };
        let mut f = Fiber::spawn(sh, None, &opts).map_err(|e| format!("{e:?}"))?;
        let live = f.live_budget().clone();
        let base = live.used();
        let budget = live.clone();
        let owned = Owned {
            frag: KVec::new_in(&budget), texts: KVec::new_in(&budget), read: None,
            script: KBytes::new_in(&budget), positionals: KVec::new_in(&budget),
            operands: KVec::new_in(&budget), prog: Program::empty(&budget), machine: Machine::idle(&budget),
            regexes: KVec::new_in(&budget), inputs: ManuallyDrop::new(None), scan: LineScan::new(&budget),
            cur: KBytes::new_in(&budget), look: KBytes::new_in(&budget), suffix: KBytes::new_in(&budget),
            keys: KVec::new_in(&budget), aids: KVec::new_in(&budget), norms: KVec::new_in(&budget),
            spells: KVec::new_in(&budget), kinds: KVec::new_in(&budget), io: None,
        };
        let mut frame = Frame {
            owned: ManuallyDrop::new(owned), phase: Phase::Mutate, quiet: false, extended: false,
            in_place: true, part_index: 0, aggregate: 0, cur_ok: false, cur_nl: false, look_ok: false,
            look_nl: false, look_filled: false, active: false, at_last: false, line_operand: None,
            look_operand: None, pending: ReadNext::Cycle, written: 0, status: 0, operand: 0, stop: false,
            cursor: 0, chunk: 0, step: STEP_RESULT, link: false, mode: None,
        };
        let payload = std::vec![b'b'; 8192];
        {
            let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
            frame.owned.io = Some(
                VfsAccess::write_all(&ctx, b"/w/f", &payload, false, false, None, None)
                    .map_err(|e| format!("{e:?}"))?,
            );
        }
        if live.used() <= base { return Err(format!("nothing held: {} base {base}", live.used())); }
        CmdFrame::release(&mut frame);
        CmdFrame::release(&mut frame);
        if live.used() != base { return Err(format!("live {} base {base}", live.used())); }
        Ok(())
    }

    /// A frame suspended under fuel 1 and then cancelled or dropped leaves no more live bytes
    /// behind than the same run completed: the hook frees the bag the fibre will never resume.
    #[test]
    fn cancellation_reclaims_the_suspended_frame() -> Result<(), String> {
        let mut content = std::vec::Vec::new();
        for _ in 0..4000 { content.extend_from_slice(b"a\n"); }
        let mut seen = [0u64; 3];
        for (slot, ending) in seen.iter_mut().zip(0..3u8) {
            let sh = shell(&[(b"/w/f", content.as_slice())], &[]);
            let opts = Opts { script: b"sed -i 's/a/b/' /w/f", ..Opts::default() };
            let mut f = Fiber::spawn(sh, None, &opts).map_err(|e| format!("{e:?}"))?;
            let live = f.live_budget().clone();
            if ending == 0 {
                loop {
                    match f.run(1) {
                        Step::Done(r) => {
                            if r.exit != 0 { return Err(format!("exit {}", r.exit)); }
                            break;
                        }
                        Step::OutOfFuel => {}
                        Step::Host { .. } => return Err("unexpected host".into()),
                    }
                }
            } else {
                let mut suspended = false;
                for _ in 0..100_000 {
                    match f.run(1) {
                        Step::OutOfFuel => {
                            if f.active.is_some() { suspended = true; break; }
                        }
                        Step::Done(_) => break,
                        Step::Host { .. } => return Err("unexpected host".into()),
                    }
                }
                if !suspended { return Err("never suspended".into()); }
                if ending == 1 {
                    let _ = f.cancel(crate::fiber::CancelReason::Aborted);
                } else {
                    drop(f);
                }
            }
            *slot = live.used();
        }
        if seen[1] > seen[0] || seen[2] > seen[0] {
            return Err(format!("completed {} cancelled {} dropped {}", seen[0], seen[1], seen[2]));
        }
        Ok(())
    }

    /// Release drops every live-budget handle in the bag, not only the charged bytes: a
    /// frame with every field populated returns the node to the caller's own handle, and a
    /// fuel-1 `-i` fibre leaves the same single handle behind whether it completes, is
    /// cancelled while suspended, or is dropped while suspended.
    #[test]
    fn release_returns_every_live_budget_handle() -> Result<(), String> {
        use super::super::sed_core::{Addr, Cmd, Point, RangeState};
        macro_rules! m {
            ($e:expr) => {
                $e.map_err(|e| format!("{e:?}"))?
            };
        }
        {
            let sh = shell(&[(b"/w/f", b"a\n")], &[]);
            let opts = Opts { script: b"exit", ..Opts::default() };
            let mut f = Fiber::spawn(sh, None, &opts).map_err(|e| format!("{e:?}"))?;
            let live = f.live_budget().clone();
            let (base_refs, base_used) = (live.ref_count(), live.used());
            let kb = |s: &[u8]| -> Result<KBytes, String> {
                let mut v = KBytes::new_in(&live);
                m!(v.try_extend_from_slice(s));
                Ok(v)
            };
            let owned = Owned {
                frag: KVec::new_in(&live), texts: KVec::new_in(&live), read: None,
                script: KBytes::new_in(&live), positionals: KVec::new_in(&live),
                operands: KVec::new_in(&live), prog: Program::empty(&live), machine: Machine::idle(&live),
                regexes: KVec::new_in(&live), inputs: ManuallyDrop::new(None), scan: LineScan::new(&live),
                cur: KBytes::new_in(&live), look: KBytes::new_in(&live), suffix: KBytes::new_in(&live),
                keys: KVec::new_in(&live), aids: KVec::new_in(&live), norms: KVec::new_in(&live),
                spells: KVec::new_in(&live), kinds: KVec::new_in(&live), io: None,
            };
            let mut frame = Frame {
                owned: ManuallyDrop::new(owned), phase: Phase::Mutate, quiet: false, extended: false,
                in_place: true, part_index: 0, aggregate: 0, cur_ok: false, cur_nl: false, look_ok: false,
                look_nl: false, look_filled: false, active: false, at_last: false, line_operand: None,
                look_operand: None, pending: ReadNext::Cycle, written: 0, status: 0, operand: 0, stop: false,
                cursor: 0, chunk: 0, step: STEP_RESULT, link: false, mode: None,
            };
            let o = &mut *frame.owned;
            m!(o.frag.try_push(kb(b"x")?));
            m!(o.texts.try_push(true));
            m!(o.script.try_extend_from_slice(b"p"));
            m!(o.positionals.try_push(kb(b"f")?));
            m!(o.operands.try_push(kb(b"f")?));
            m!(o.prog.cmds.try_push(Cmd { addr: Addr { first: Point::None, second: Point::None }, negate: false, slot: u32::MAX, op: super::super::sed_core::Op::Print }));
            m!(o.prog.pats.try_push(kb(b"a")?));
            m!(o.prog.text.try_extend_from_slice(b"s/a/b/"));
            m!(o.prog.icase.try_push(false));
            m!(o.prog.files.try_push(kb(b"o")?));
            m!(o.machine.pattern.try_extend_from_slice(b"a\n"));
            m!(o.machine.hold.try_extend_from_slice(b"h"));
            m!(o.machine.out.try_append(b"out"));
            m!(o.machine.ranges.try_push(RangeState::Inactive));
            m!(o.machine.append.try_extend_from_slice(b"t\n"));
            m!(o.machine.scratch.try_extend_from_slice(b"s"));
            m!(o.machine.reads.try_push(kb(b"r")?));
            m!(o.machine.cursors.try_push(1));
            m!(o.machine.writes.try_push(kb(b"w")?));
            m!(o.machine.keys.try_push(0));
            m!(o.machine.aids.try_push(0));
            m!(o.machine.streams.try_append(b"st"));
            m!(o.regexes.try_push(m!(CompiledRegex::compile(b"a", RegexMode::Basic(BreDialect::Sed), RegexFlags::default(), CompileLimits::default(), &live))));
            m!(o.cur.try_extend_from_slice(b"c\n"));
            m!(o.look.try_extend_from_slice(b"l\n"));
            m!(o.suffix.try_extend_from_slice(b".bak"));
            m!(o.keys.try_push(0));
            m!(o.aids.try_push(0));
            m!(o.norms.try_push(kb(b"/w/f")?));
            m!(o.spells.try_push(kb(b"f")?));
            m!(o.kinds.try_push(1));
            {
                let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
                let payload = std::vec![b'b'; 8192];
                let mut ops = KVec::new_in(&live);
                m!(ops.try_push(kb(b"/w/f")?));
                let mut ins = m!(Inputs::new(&ctx, "sed", ops, Dash::Path));
                *ins.access() = Some(m!(VfsAccess::read_all(&ctx, b"/w/f", 16)));
                o.set_inputs(ins);
                o.read = Some(m!(VfsAccess::read_all(&ctx, b"/w/f", 16)));
                o.io = Some(m!(VfsAccess::write_all(&ctx, b"/w/f", &payload, false, false, None, None)));
            }
            if live.ref_count() <= base_refs || live.used() <= base_used {
                return Err(format!("nothing held: refs {} base {base_refs} used {} base {base_used}", live.ref_count(), live.used()));
            }
            CmdFrame::release(&mut frame);
            CmdFrame::release(&mut frame);
            if live.ref_count() != base_refs || live.used() != base_used {
                return Err(format!("refs {} base {base_refs} used {} base {base_used}", live.ref_count(), live.used()));
            }
        }
        let mut content = std::vec::Vec::new();
        for _ in 0..4000 { content.extend_from_slice(b"a\n"); }
        let mut seen = [0usize; 3];
        for (slot, ending) in seen.iter_mut().zip(0..3u8) {
            let sh = shell(&[(b"/w/f", content.as_slice())], &[]);
            let opts = Opts { script: b"sed -i 's/a/b/' /w/f", ..Opts::default() };
            let mut f = Fiber::spawn(sh, None, &opts).map_err(|e| format!("{e:?}"))?;
            let live = f.live_budget().clone();
            if ending == 0 {
                loop {
                    match f.run(1) {
                        Step::Done(r) => {
                            if r.exit != 0 { return Err(format!("exit {}", r.exit)); }
                            break;
                        }
                        Step::OutOfFuel => {}
                        Step::Host { .. } => return Err("unexpected host".into()),
                    }
                }
            } else {
                let mut suspended = false;
                for _ in 0..100_000 {
                    match f.run(1) {
                        Step::OutOfFuel => {
                            if f.active.is_some() { suspended = true; break; }
                        }
                        Step::Done(_) => break,
                        Step::Host { .. } => return Err("unexpected host".into()),
                    }
                }
                if !suspended { return Err("never suspended".into()); }
                if ending == 1 { let _ = f.cancel(crate::fiber::CancelReason::Aborted); }
            }
            drop(f);
            *slot = live.ref_count();
        }
        if seen != [1, 1, 1] { return Err(format!("refs completed {} cancelled {} dropped {}", seen[0], seen[1], seen[2])); }
        Ok(())
    }
}
