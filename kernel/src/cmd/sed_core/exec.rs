//! `sed` cycle executor (spec L13 §5.3, §5.4): one flat program, no VFS access, no line splitting.
use super::{Addr, Cmd, Op, Point, Program, RangeState, ReadNext, Translit};
use crate::cmd::support;
use crate::cmd::support::utf8::next_char_len;
use crate::cmd::CmdCtx;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::I_STRING_LENGTH;
use crate::mem::{Budget, KBytes, KChunks, KVec, MemResult, TryClone};
use crate::regex::{CompiledRegex, EmptyAdvance, MatchError, ReplaceFail, ReplaceMode};

/// What the frame must do when `run` returns.
pub(crate) enum Step {
    /// The cycle ended or is suspended: the read it asks for, or the end of input.
    NeedLine(ReadNext),
    Yield,
    Quit,
}

/// Everything a run carries from line to line.
pub(crate) struct Machine {
    pub(crate) pc: usize,
    pub(crate) line_no: u64,
    pub(crate) pattern: KBytes,
    pub(crate) newline: bool,
    pub(crate) hold: KBytes,
    /// Pending standard output, bounded by `maxStringLength`.
    pub(crate) out: KChunks,
    pub(crate) ranges: KVec<RangeState>,
    pub(crate) last_re: Option<u32>,
    pub(crate) empty_re: u32,
    pub(crate) quiet: bool,
    /// The last emit had no trailing newline, added only when something follows (`ref`).
    pub(crate) pending_nl: bool,
    /// Text queued by `a` (`r`, `R` later), each item already ending with its newline.
    pub(crate) append: KBytes,
    /// `s` replaced something since the last cycle start or `t` (`P-L13-5`).
    pub(crate) substituted: bool,
    /// Commands executed since the last reset, against `maxSedIterations` (§5.7).
    pub(crate) iterations: u64,
    pub(crate) max_iterations: u64,
    /// Line number of the last iteration reset (`S-L13-3`).
    pub(crate) reset_line: u64,
    /// Reused by `y` so a translation does not allocate per line.
    pub(crate) scratch: KBytes,
    /// Cached `r`/`R` bytes and their `R` cursor, per file-table slot (§5.5).
    pub(crate) reads: KVec<KBytes>,
    pub(crate) cursors: KVec<u64>,
    /// Deferred `w`, `W` and `s///w` output, per file-table slot (§5.5).
    pub(crate) writes: KVec<KBytes>,
    /// Program file index to its `w`, `W` or `s///w` destination: a slot or a stream sink (§5.5).
    pub(crate) keys: KVec<u32>,
    /// Program file index to the slot its `r`/`R` reads, `u32::MAX` when the name owns no slot (§5.5).
    pub(crate) aids: KVec<u32>,
    /// `w /dev/stdout` text while `-i` turns `out` into the file buffer (§5.5).
    pub(crate) streams: KChunks,
    pub(crate) in_place: bool,
    /// Operand of the current input, `u32::MAX` for standard input (§5.4 `F`).
    pub(crate) operand: u32,
}

/// Sink of `w /dev/stdout` and `w /dev/stderr` in `Machine::keys` (§5.5).
pub(crate) const SINK_OUT: u32 = u32::MAX;
pub(crate) const SINK_ERR: u32 = u32::MAX - 1;

impl Machine {
    /// A machine before the program exists, replaced in `prepare`.
    pub(crate) fn idle(b: &Budget) -> Self {
        Self {
            pc: 0,
            line_no: 0,
            pattern: KBytes::new_in(b),
            newline: false,
            hold: KBytes::new_in(b),
            out: KChunks::new_in(b),
            ranges: KVec::new_in(b),
            last_re: None,
            empty_re: u32::MAX,
            quiet: false,
            pending_nl: false,
            append: KBytes::new_in(b),
            substituted: false,
            iterations: 0,
            max_iterations: 0,
            reset_line: 0,
            scratch: KBytes::new_in(b),
            reads: KVec::new_in(b),
            cursors: KVec::new_in(b),
            writes: KVec::new_in(b),
            keys: KVec::new_in(b),
            aids: KVec::new_in(b),
            streams: KChunks::new_in(b),
            in_place: false,
            operand: u32::MAX,
        }
    }

    /// Fills `idle` for `p`: the frame keeps one machine for its whole life, so no cycle run
    /// ever drops a whole machine (rule R10 counts one drop glue per owned type).
    pub(crate) fn fill(
        &mut self,
        b: &Budget,
        p: &Program,
        empty_re: u32,
        max_iterations: u64,
        keys: KVec<u32>,
        aids: KVec<u32>,
        slots: usize,
    ) -> Result<(), Fail> {
        for cmd in p.cmds.iter() {
            if cmd.slot == u32::MAX {
                continue;
            }
            self.ranges.try_push(initial(cmd))?;
        }
        for _ in 0..slots {
            self.reads.try_push(KBytes::new_in(b))?;
            self.cursors.try_push(0)?;
            self.writes.try_push(KBytes::new_in(b))?;
        }
        self.keys = keys;
        self.aids = aids;
        self.empty_re = empty_re;
        self.quiet = p.quiet;
        self.max_iterations = max_iterations;
        Ok(())
    }

    /// Starts a `-i` operand: line 1, fresh ranges, empty hold space and append queue (§5.6).
    /// The `r`/`R` caches, their cursors and the deferred `w` buffers survive across operands.
    pub(crate) fn restart(&mut self, p: &Program) -> Result<(), Fail> {
        self.pc = 0;
        self.line_no = 0;
        self.pattern.truncate(0);
        self.newline = true;
        self.hold.truncate(0);
        self.out.clear();
        self.last_re = None;
        self.pending_nl = false;
        self.append.truncate(0);
        self.substituted = false;
        self.iterations = 0;
        self.reset_line = 0;
        self.operand = u32::MAX;
        self.ranges.clear();
        for cmd in p.cmds.iter() {
            if cmd.slot == u32::MAX {
                continue;
            }
            self.ranges.try_push(initial(cmd))?;
        }
        Ok(())
    }

    /// Gives every buffer back; the machine itself is never dropped.
    pub(crate) fn release(&mut self) {
        self.pattern.clear();
        self.pattern.shrink_to_fit();
        self.hold.clear();
        self.hold.shrink_to_fit();
        self.out.clear();
        self.ranges.clear();
        self.ranges.shrink_to_fit();
        self.append.clear();
        self.append.shrink_to_fit();
        self.scratch.clear();
        self.scratch.shrink_to_fit();
        for buf in self.reads.iter_mut() {
            buf.clear();
            buf.shrink_to_fit();
        }
        self.reads.clear();
        self.reads.shrink_to_fit();
        self.cursors.clear();
        self.cursors.shrink_to_fit();
        for buf in self.writes.iter_mut() {
            buf.clear();
            buf.shrink_to_fit();
        }
        self.writes.clear();
        self.writes.shrink_to_fit();
        self.keys.clear();
        self.keys.shrink_to_fit();
        self.aids.clear();
        self.aids.shrink_to_fit();
        self.streams.clear();
    }

    /// The operand `F` reports; `None` is standard input, which prints `-` (§5.4).
    pub(crate) fn set_operand(&mut self, index: Option<usize>) {
        self.operand = match index {
            Some(v) if v < SINK_ERR as usize => v as u32,
            _ => u32::MAX,
        };
    }

    /// `-i`: `out` becomes the edited file, so `/dev/stdout` needs its own buffer (§5.5).
    pub(crate) fn set_in_place(&mut self, on: bool) {
        self.in_place = on;
    }

    /// Starts a cycle on the pattern space the caller already swapped in: PC, `substituted`
    /// and the iteration counters restart (§5.4).
    pub(crate) fn start_cycle(&mut self, line_no: u64, newline: bool) {
        self.pc = 0;
        self.line_no = line_no;
        self.newline = newline;
        self.substituted = false;
        self.iterations = 0;
        self.reset_line = line_no;
    }

    /// `n`: the pattern space is already swapped in, PC and iterations continue, `substituted`
    /// is cleared (§5.4).
    pub(crate) fn replace_line(&mut self, line_no: u64, newline: bool) {
        self.line_no = line_no;
        self.newline = newline;
        self.substituted = false;
    }
}

/// `N`: appends a newline and the line just read, bounded like the pattern space (§5.7).
pub(crate) fn append_line(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    line_no: u64,
    text: &[u8],
    newline: bool,
) -> Result<(), Fail> {
    let add = (text.len() as u64).saturating_add(1);
    ensure(ctx, m.pattern.len() as u64, add)?;
    ctx.charge_work((text.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    m.pattern.try_push(b'\n')?;
    m.pattern.try_extend_from_slice(text)?;
    m.line_no = line_no;
    m.newline = newline;
    Ok(())
}

/// `N` at the end of input: autoprint the pattern once with its own newline state (§5.4).
pub(crate) fn finish_append(ctx: &mut CmdCtx<'_>, m: &mut Machine) -> Result<(), Fail> {
    if m.quiet {
        return Ok(());
    }
    emit_pattern(ctx, m)
}

/// The opening state of a stateful range (`0,/re/` can end on line 1).
fn initial(cmd: &Cmd) -> RangeState {
    match (cmd.addr.first, cmd.addr.second) {
        (Point::Line(0), Point::Re(_)) => RangeState::Re { started_at: 0, once: true },
        _ => RangeState::Inactive,
    }
}

/// One address evaluation: whether the command runs, and whether its range closes here.
struct Sel {
    hit: bool,
    closes: bool,
}

/// Runs commands until the cycle ends. `at_last` is true when the pattern is the last input line.
#[inline(never)]
pub(crate) fn run(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    p: &Program,
    rx: &mut KVec<CompiledRegex>,
    at_last: bool,
    operands: &[KBytes],
) -> Result<Step, Fail> {
    loop {
        if ctx.should_yield() {
            return Ok(Step::Yield);
        }
        let Some(cmd) = p.cmds.get(m.pc) else {
            if !m.quiet {
                emit_pattern(ctx, m)?;
            }
            m.pc = 0;
            flush(ctx, m)?;
            return Ok(Step::NeedLine(ReadNext::Cycle));
        };
        ctx.charge_work(1)?;
        let sel = selection(ctx, m, cmd, rx, at_last)?;
        if !sel.hit {
            m.pc = match cmd.op {
                Op::Group { end } => end,
                _ => m.pc.saturating_add(1),
            };
            continue;
        }
        // `{` is not an executed command for the iteration bound (§5.7).
        if !matches!(cmd.op, Op::Group { .. }) {
            m.iterations = m.iterations.saturating_add(1);
            if m.iterations > m.max_iterations {
                return Err(iteration_limit(ctx, m.max_iterations));
            }
        }
        if ctx.coverage_enabled() {
            ctx.hit_coverage(kind(&cmd.op))?;
        }
        match &cmd.op {
            Op::Sub(sub) => {
                let replaced = substitute(ctx, m, rx, p, sub)?;
                if replaced {
                    m.substituted = true;
                    if sub.print {
                        emit_pattern(ctx, m)?;
                    }
                    if sub.write != u32::MAX {
                        write_out(ctx, m, sub.write, false)?;
                    }
                }
                m.pc = m.pc.saturating_add(1);
            }
            Op::Print => {
                emit_pattern(ctx, m)?;
                m.pc = m.pc.saturating_add(1);
            }
            Op::PrintFirst => {
                emit_first(ctx, m)?;
                m.pc = m.pc.saturating_add(1);
            }
            Op::Delete => {
                m.pc = 0;
                flush(ctx, m)?;
                return Ok(Step::NeedLine(ReadNext::Cycle));
            }
            Op::DeleteFirst => {
                if let Some(step) = delete_first(ctx, m)? {
                    return Ok(step);
                }
            }
            Op::Quit { silent } => {
                if !*silent && !m.quiet {
                    emit_pattern(ctx, m)?;
                }
                flush(ctx, m)?;
                return Ok(Step::Quit);
            }
            Op::Group { .. } => m.pc = m.pc.saturating_add(1),
            Op::Exchange => {
                core::mem::swap(&mut m.pattern, &mut m.hold);
                m.pc = m.pc.saturating_add(1);
            }
            Op::HoldSet | Op::HoldAppend | Op::GetSet | Op::GetAppend => {
                hold_cmd(ctx, m, &cmd.op)?;
            }
            Op::Next => {
                if !m.quiet {
                    emit_pattern(ctx, m)?;
                    force_nl(ctx, m)?;
                }
                flush(ctx, m)?;
                m.pc = m.pc.saturating_add(1);
                return Ok(Step::NeedLine(ReadNext::Replace));
            }
            Op::NextAppend => {
                flush(ctx, m)?;
                m.pc = m.pc.saturating_add(1);
                return Ok(Step::NeedLine(ReadNext::Append));
            }
            Op::Branch { target } => {
                m.pc = *target;
            }
            Op::BranchSubst { target } => {
                if m.substituted {
                    m.substituted = false;
                    m.pc = *target;
                } else {
                    m.pc = m.pc.saturating_add(1);
                }
            }
            Op::BranchNoSubst { target } => {
                if m.substituted {
                    m.substituted = false;
                    m.pc = m.pc.saturating_add(1);
                } else {
                    m.pc = *target;
                }
            }
            Op::Label => m.pc = m.pc.saturating_add(1),
            Op::Zap => {
                m.pattern.truncate(0);
                m.pc = m.pc.saturating_add(1);
            }
            Op::Append(text) => {
                queue(ctx, m, p.slice(*text))?;
                m.pc = m.pc.saturating_add(1);
            }
            Op::Insert(text) => {
                emit_line(ctx, m, p.slice(*text))?;
                m.pc = m.pc.saturating_add(1);
            }
            Op::Change(text) => return change(ctx, m, p.slice(*text), sel.closes),
            Op::Translit(t) => {
                transliterate(ctx, m, p, t)?;
                m.pc = m.pc.saturating_add(1);
            }
            Op::Number => {
                let mut digits = [0u8; 20];
                let text = dec(m.line_no, &mut digits);
                emit_line(ctx, m, text)?;
                m.pc = m.pc.saturating_add(1);
            }
            Op::List => {
                emit_list(ctx, m)?;
                m.pc = m.pc.saturating_add(1);
            }
            Op::ReadFile { .. } | Op::WriteFile { .. } | Op::PrintFile | Op::Version => {
                file_cmd(ctx, m, &cmd.op, operands)?;
            }
        }
    }
}

/// `D`: drops the first line of the pattern space and restarts, or reads a line when only one is left.
#[inline(never)]
fn delete_first(ctx: &mut CmdCtx<'_>, m: &mut Machine) -> Result<Option<Step>, Fail> {
    let Some(at) = m.pattern.as_slice().iter().position(|&c| c == b'\n') else {
        m.pc = 0;
        flush(ctx, m)?;
        return Ok(Some(Step::NeedLine(ReadNext::Cycle)));
    };
    let len = m.pattern.len();
    charge_copy(ctx, len - at - 1)?;
    m.pattern.as_mut_slice().copy_within(at + 1..len, 0);
    m.pattern.truncate(len - at - 1);
    flush(ctx, m)?;
    m.pc = 0;
    if m.line_no != m.reset_line {
        m.iterations = 0;
        m.reset_line = m.line_no;
    }
    Ok(None)
}

/// `h H g G`: the hold space halves of §5.4; each arm only writes its buffer and advances.
#[inline(never)]
fn hold_cmd(ctx: &mut CmdCtx<'_>, m: &mut Machine, op: &Op) -> Result<(), Fail> {
    match op {
        Op::HoldSet => {
            charge_copy(ctx, m.pattern.len())?;
            m.hold = m.pattern.try_clone()?;
        }
        Op::HoldAppend => {
            let add = (m.pattern.len() as u64).saturating_add(u64::from(!m.hold.is_empty()));
            ensure(ctx, m.hold.len() as u64, add)?;
            ctx.charge_work((m.pattern.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
            if !m.hold.is_empty() {
                m.hold.try_push(b'\n')?;
            }
            m.hold.try_extend_from_slice(m.pattern.as_slice())?;
        }
        Op::GetSet => {
            charge_copy(ctx, m.hold.len())?;
            m.pattern = m.hold.try_clone()?;
        }
        _ => {
            let add = (m.hold.len() as u64).saturating_add(1);
            ensure(ctx, m.pattern.len() as u64, add)?;
            ctx.charge_work((m.hold.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
            m.pattern.try_push(b'\n')?;
            m.pattern.try_extend_from_slice(m.hold.as_slice())?;
        }
    }
    m.pc = m.pc.saturating_add(1);
    Ok(())
}

/// `c`: the text lands once, on the line that closes the range (§5.4).
#[inline(never)]
fn change(ctx: &mut CmdCtx<'_>, m: &mut Machine, text: &[u8], closes: bool) -> Result<Step, Fail> {
    if closes {
        emit_line(ctx, m, text)?;
    }
    m.pattern.truncate(0);
    m.pc = 0;
    flush(ctx, m)?;
    Ok(Step::NeedLine(ReadNext::Cycle))
}

/// `r R w W F v`: the file table arms of §5.5; each only acts and advances.
#[inline(never)]
fn file_cmd(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    op: &Op,
    operands: &[KBytes],
) -> Result<(), Fail> {
    match op {
        Op::ReadFile { file, all } => read_file(ctx, m, *file, *all)?,
        Op::WriteFile { file, first } => write_out(ctx, m, *file, *first)?,
        Op::PrintFile => {
            let name = match m.operand {
                u32::MAX => b"-".as_slice(),
                index => operands.get(index as usize).map_or(b"-".as_slice(), KBytes::as_slice),
            };
            emit_line(ctx, m, name)?;
        }
        _ => {}
    }
    m.pc = m.pc.saturating_add(1);
    Ok(())
}

#[inline(never)]
fn kind(op: &Op) -> &'static str {
    match op {
        Op::Sub(_) => "sed:cmd:substitute",
        Op::Print => "sed:cmd:print",
        Op::PrintFirst => "sed:cmd:printFirstLine",
        Op::Delete => "sed:cmd:delete",
        Op::DeleteFirst => "sed:cmd:deleteFirstLine",
        Op::Quit { silent: false } => "sed:cmd:quit",
        Op::Quit { silent: true } => "sed:cmd:quitSilent",
        Op::Group { .. } => "sed:cmd:group",
        Op::Exchange => "sed:cmd:exchange",
        Op::HoldSet => "sed:cmd:hold",
        Op::HoldAppend => "sed:cmd:holdAppend",
        Op::GetSet => "sed:cmd:get",
        Op::GetAppend => "sed:cmd:getAppend",
        Op::Next => "sed:cmd:next",
        Op::NextAppend => "sed:cmd:nextAppend",
        Op::Branch { .. } => "sed:cmd:branch",
        Op::BranchSubst { .. } => "sed:cmd:branchOnSubst",
        Op::BranchNoSubst { .. } => "sed:cmd:branchOnNoSubst",
        Op::Label => "sed:cmd:label",
        Op::Zap => "sed:cmd:zap",
        Op::Append(_) => "sed:cmd:append",
        Op::Insert(_) => "sed:cmd:insert",
        Op::Change(_) => "sed:cmd:change",
        Op::Translit(_) => "sed:cmd:transliterate",
        Op::Number => "sed:cmd:lineNumber",
        Op::List => "sed:cmd:list",
        Op::ReadFile { all: true, .. } => "sed:cmd:readFile",
        Op::ReadFile { all: false, .. } => "sed:cmd:readFileLine",
        Op::WriteFile { first: false, .. } => "sed:cmd:writeFile",
        Op::WriteFile { first: true, .. } => "sed:cmd:writeFirstLine",
        Op::PrintFile => "sed:cmd:printFilename",
        Op::Version => "sed:cmd:version",
    }
}

/// The pattern, hold or append space limit: a command limit, not a fatal one (§5.7).
fn too_long(ctx: &CmdCtx<'_>, what: &str) -> Fail {
    support::limit(ctx, "sed", what, ctx.limits().vals[I_STRING_LENGTH], true, "maxStringLength")
}

fn output_limit(ctx: &CmdCtx<'_>) -> Fail {
    support::limit(ctx, "sed", "output size", ctx.limits().vals[I_STRING_LENGTH], true, "maxStringLength")
}

/// Refuses a growth that would pass `maxStringLength` (§5.7, `S-L13-1`).
fn ensure(ctx: &CmdCtx<'_>, have: u64, add: u64) -> Result<(), Fail> {
    if have.saturating_add(add) > ctx.limits().vals[I_STRING_LENGTH] {
        return Err(too_long(ctx, "string length"));
    }
    Ok(())
}

/// Charges the bytes of a deep copy before it happens (§4.3.1).
fn charge_copy(ctx: &mut CmdCtx<'_>, bytes: usize) -> Result<(), Fail> {
    ctx.charge_work((bytes as u64).div_ceil(BYTE_CHUNK as u64).max(1))
}

/// The iteration command limit of §5.7, in the reference text.
#[inline(never)]
fn iteration_limit(ctx: &CmdCtx<'_>, max: u64) -> Fail {
    let mut text = KBytes::new_in(ctx.live_budget());
    let res = (|| -> MemResult<()> {
        text.try_extend_from_slice(b"sed: command execution exceeded maximum iterations (")?;
        text.try_extend_from_slice(dec(max, &mut [0u8; 20]))?;
        text.try_push(b')')
    })();
    match res {
        Ok(()) => Fail::CmdLimit { text, limit: "maxSedIterations" },
        Err(e) => Fail::Mem(e),
    }
}

/// Decimal digits of `n`, or `"0"`.
fn dec(mut n: u64, buf: &mut [u8; 20]) -> &[u8] {
    let mut i = buf.len();
    if n == 0 {
        i -= 1;
        buf[i] = b'0';
    }
    while n != 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    buf.get(i..).unwrap_or(b"0")
}

/// Writes the pattern space, then a newline when the line had one (§5.4).
fn emit_pattern(ctx: &mut CmdCtx<'_>, m: &mut Machine) -> Result<(), Fail> {
    let add = (m.pattern.len() as u64)
        .saturating_add(u64::from(m.newline))
        .saturating_add(u64::from(m.pending_nl));
    if m.out.len().saturating_add(add) > ctx.limits().vals[I_STRING_LENGTH] {
        return Err(output_limit(ctx));
    }
    ctx.charge_work((m.pattern.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    if m.pending_nl {
        m.out.try_append(b"\n")?;
        m.pending_nl = false;
    }
    m.out.try_append(m.pattern.as_slice())?;
    if m.newline {
        m.out.try_append(b"\n")?;
    }
    m.pending_nl = !m.newline;
    Ok(())
}

/// Writes a newline when the last emit left one out, as `n`'s autoprint does (§5.4).
fn force_nl(ctx: &mut CmdCtx<'_>, m: &mut Machine) -> Result<(), Fail> {
    if !m.pending_nl {
        return Ok(());
    }
    if m.out.len().saturating_add(1) > ctx.limits().vals[I_STRING_LENGTH] {
        return Err(output_limit(ctx));
    }
    m.out.try_append(b"\n")?;
    m.pending_nl = false;
    Ok(())
}

/// `P`: the pattern space up to and including its first newline (§5.4).
fn emit_first(ctx: &mut CmdCtx<'_>, m: &mut Machine) -> Result<(), Fail> {
    let Some(at) = m.pattern.as_slice().iter().position(|&c| c == b'\n') else {
        return emit_pattern(ctx, m);
    };
    let add = (at as u64).saturating_add(1).saturating_add(u64::from(m.pending_nl));
    if m.out.len().saturating_add(add) > ctx.limits().vals[I_STRING_LENGTH] {
        return Err(output_limit(ctx));
    }
    ctx.charge_work(((at as u64) + 1).div_ceil(BYTE_CHUNK as u64).max(1))?;
    if m.pending_nl {
        m.out.try_append(b"\n")?;
        m.pending_nl = false;
    }
    let head = m.pattern.as_slice().get(..=at).unwrap_or(b"\n");
    m.out.try_append(head)?;
    Ok(())
}

/// Writes `bytes` and a newline now, as `a`/`i`/`c` text and `=` do (§5.4).
fn emit_line(ctx: &mut CmdCtx<'_>, m: &mut Machine, bytes: &[u8]) -> Result<(), Fail> {
    let add = (bytes.len() as u64).saturating_add(1).saturating_add(u64::from(m.pending_nl));
    if m.out.len().saturating_add(add) > ctx.limits().vals[I_STRING_LENGTH] {
        return Err(output_limit(ctx));
    }
    ctx.charge_work((bytes.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    if m.pending_nl {
        m.out.try_append(b"\n")?;
        m.pending_nl = false;
    }
    m.out.try_append(bytes)?;
    m.out.try_append(b"\n")?;
    Ok(())
}

/// The end of the record a `w`, `W` or `s///w` writes: the pattern space, or its first line (§5.4).
fn record_end(pattern: &[u8], first: bool) -> usize {
    if !first {
        return pattern.len();
    }
    pattern.iter().position(|&c| c == b'\n').map_or(pattern.len(), |p| p)
}

/// Appends one `w` record: its bytes and the record newline (§5.4).
fn push_record(ctx: &mut CmdCtx<'_>, out: &mut KBytes, bytes: &[u8]) -> Result<(), Fail> {
    let add = (bytes.len() as u64).saturating_add(1);
    if (out.len() as u64).saturating_add(add) > ctx.limits().vals[I_STRING_LENGTH] {
        return Err(output_limit(ctx));
    }
    ctx.charge_work((bytes.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    out.try_extend_from_slice(bytes)?;
    Ok(out.try_push(b'\n')?)
}

/// `w`, `W` and `s///w`: one record of the pattern space to its sink (§5.5).
fn write_out(ctx: &mut CmdCtx<'_>, m: &mut Machine, file: u32, first: bool) -> Result<(), Fail> {
    let Some(&slot) = m.keys.get(file as usize) else { return Ok(()) };
    let end = record_end(m.pattern.as_slice(), first);
    if slot >= SINK_ERR {
        return stream_out(ctx, m, slot, end);
    }
    let Some(out) = m.writes.get_mut(slot as usize) else { return Ok(()) };
    let bytes = m.pattern.as_slice().get(..end).unwrap_or(b"");
    push_record(ctx, out, bytes)
}

/// `/dev/stdout` and `/dev/stderr` writes, which touch no file (§5.5, `P-L13-15`).
fn stream_out(ctx: &mut CmdCtx<'_>, m: &mut Machine, slot: u32, end: usize) -> Result<(), Fail> {
    let bytes = m.pattern.as_slice().get(..end).unwrap_or(b"");
    let newline: &[u8] = b"\n";
    if slot == SINK_ERR {
        return support::write_stderr_parts(ctx, &[bytes, newline]);
    }
    let add = (bytes.len() as u64).saturating_add(1);
    let have = match m.in_place {
        true => m.streams.len(),
        false => m.out.len().saturating_add(u64::from(m.pending_nl)),
    };
    if have.saturating_add(add) > ctx.limits().vals[I_STRING_LENGTH] {
        return Err(output_limit(ctx));
    }
    ctx.charge_work((bytes.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    let pending = !m.in_place && m.pending_nl;
    let sink = match m.in_place {
        true => &mut m.streams,
        false => &mut m.out,
    };
    if pending {
        sink.try_append(b"\n")?;
    }
    sink.try_append(bytes)?;
    sink.try_append(newline)?;
    if !m.in_place {
        m.pending_nl = false;
    }
    Ok(())
}

/// `r` queues the whole cached file, `R` its next line, shared per slot by its cursor (§5.5). A read
/// keys on its own slot, so a name that is also a stream destination still reads the volume entry.
fn read_file(ctx: &mut CmdCtx<'_>, m: &mut Machine, file: u32, all: bool) -> Result<(), Fail> {
    let Some(&slot) = m.aids.get(file as usize) else { return Ok(()) };
    if slot >= SINK_ERR {
        return Ok(());
    }
    let i = slot as usize;
    let Some(text) = m.reads.get(i) else { return Ok(()) };
    let (bytes, used) = match all {
        true => (text.as_slice(), 0),
        false => {
            let cursor = m.cursors.get(i).copied().unwrap_or(0);
            let rest = text.as_slice().get(usize::try_from(cursor).unwrap_or(usize::MAX)..).unwrap_or(b"");
            let end = rest.iter().position(|&c| c == b'\n').map_or(rest.len(), |p| p + 1);
            (rest.get(..end).unwrap_or(b""), end)
        }
    };
    let add = (bytes.len() as u64).saturating_add(u64::from(!bytes.ends_with(b"\n")));
    if bytes.is_empty() {
        // An empty or unreadable `r` file adds nothing (`P-L13-16`).
        return Ok(());
    }
    ensure(ctx, m.append.len() as u64, add)?;
    ctx.charge_work((bytes.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    m.append.try_extend_from_slice(bytes)?;
    if !bytes.ends_with(b"\n") {
        m.append.try_push(b'\n')?;
    }
    if used > 0 {
        if let Some(cell) = m.cursors.get_mut(i) {
            *cell = cell.saturating_add(used as u64);
        }
    }
    Ok(())
}

/// Queues the text of `a`, to be written at the end of the cycle (§5.4).
fn queue(ctx: &mut CmdCtx<'_>, m: &mut Machine, text: &[u8]) -> Result<(), Fail> {
    let add = (text.len() as u64).saturating_add(1);
    ensure(ctx, m.append.len() as u64, add)?;
    ctx.charge_work((text.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    m.append.try_extend_from_slice(text)?;
    m.append.try_push(b'\n')?;
    Ok(())
}

/// Writes the queued text, then clears it (§5.4).
fn flush(ctx: &mut CmdCtx<'_>, m: &mut Machine) -> Result<(), Fail> {
    if m.append.is_empty() {
        return Ok(());
    }
    let add = (m.append.len() as u64).saturating_add(u64::from(m.pending_nl));
    if m.out.len().saturating_add(add) > ctx.limits().vals[I_STRING_LENGTH] {
        return Err(output_limit(ctx));
    }
    ctx.charge_work((m.append.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    if m.pending_nl {
        m.out.try_append(b"\n")?;
        m.pending_nl = false;
    }
    m.out.try_append(m.append.as_slice())?;
    m.append.truncate(0);
    Ok(())
}

/// Escapes the pattern space for `l` and folds it at 70 columns (§5.4, `P-L13-18`).
#[inline(never)]
fn emit_list(ctx: &mut CmdCtx<'_>, m: &mut Machine) -> Result<(), Fail> {
    let mut text = KBytes::new_in(ctx.live_budget());
    let mut col = 0u64;
    for &byte in m.pattern.as_slice() {
        let mut frag = [0u8; 4];
        let size = escape(byte, &mut frag);
        let frag = frag.get(..size).unwrap_or(b"");
        if col + size as u64 > 69 {
            text.try_push(b'\\')?;
            text.try_push(b'\n')?;
            col = 0;
        }
        // §5.7: refuse the growth before it happens, with the diagnostic `emit_line` reports.
        let add = (text.len() as u64).saturating_add(size as u64).saturating_add(2)
            .saturating_add(u64::from(m.pending_nl));
        if m.out.len().saturating_add(add) > ctx.limits().vals[I_STRING_LENGTH] {
            return Err(output_limit(ctx));
        }
        text.try_extend_from_slice(frag)?;
        col += size as u64;
    }
    text.try_push(b'$')?;
    emit_line(ctx, m, text.as_slice())
}

/// One `l` escape: `\\`, the letter escapes, or `\ooo` for bytes outside `0x20..0x7e`.
fn escape(byte: u8, out: &mut [u8; 4]) -> usize {
    let letter = match byte {
        b'\\' => Some(b'\\'),
        b'\x07' => Some(b'a'),
        b'\x08' => Some(b'b'),
        b'\x0c' => Some(b'f'),
        b'\n' => Some(b'n'),
        b'\r' => Some(b'r'),
        b'\t' => Some(b't'),
        b'\x0b' => Some(b'v'),
        _ => None,
    };
    if let Some(letter) = letter {
        out[0] = b'\\';
        out[1] = letter;
        return 2;
    }
    if (0x20..0x7f).contains(&byte) {
        out[0] = byte;
        return 1;
    }
    out[0] = b'\\';
    out[1] = b'0' + (byte >> 6);
    out[2] = b'0' + ((byte >> 3) & 0o7);
    out[3] = b'0' + (byte & 0o7);
    4
}

/// `y`: maps each character of the pattern space; the first occurrence in the source wins (§5.4).
#[inline(never)]
fn transliterate(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    p: &Program,
    t: &Translit,
) -> Result<(), Fail> {
    let from = p.slice(t.from);
    let to = p.slice(t.to);
    // Each unit scans both sets (§4.3.1).
    let scan = (from.len() as u64).saturating_add(to.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1);
    m.scratch.truncate(0);
    let mut rest = m.pattern.as_slice();
    while !rest.is_empty() {
        let size = next_char_len(rest).min(rest.len()).max(1);
        let (unit, tail) = rest.split_at(size);
        let mapped = source_index(from, unit).map_or(unit, |k| to_nth(to, k));
        ctx.charge_work(scan)?;
        ensure(ctx, m.scratch.len() as u64, mapped.len() as u64)?;
        m.scratch.try_extend_from_slice(mapped)?;
        rest = tail;
    }
    ctx.charge_work((m.scratch.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    core::mem::swap(&mut m.pattern, &mut m.scratch);
    Ok(())
}

/// The rank of `unit` among the characters of a `y` source set.
fn source_index(from: &[u8], unit: &[u8]) -> Option<usize> {
    let mut rest = from;
    let mut index = 0usize;
    while !rest.is_empty() {
        let size = next_char_len(rest).min(rest.len()).max(1);
        let (candidate, tail) = rest.split_at(size);
        if candidate == unit {
            return Some(index);
        }
        index += 1;
        rest = tail;
    }
    None
}

/// The `n`-th character of a `y` destination set.
fn to_nth(to: &[u8], n: usize) -> &[u8] {
    let mut rest = to;
    let mut i = 0;
    while !rest.is_empty() {
        let size = next_char_len(rest).min(rest.len()).max(1);
        let (unit, tail) = rest.split_at(size);
        if i == n {
            return unit;
        }
        i += 1;
        rest = tail;
    }
    b""
}

#[inline(never)]
fn substitute(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    rx: &mut KVec<CompiledRegex>,
    p: &Program,
    sub: &super::Sub,
) -> Result<bool, Fail> {
    let index = effective(m, sub.re);
    m.last_re = Some(index);
    let Some(re) = rx.get_mut(index as usize) else { return Ok(false) };
    let mode = match (sub.global, sub.nth) {
        (false, None) => ReplaceMode::First,
        (false, Some(k)) => ReplaceMode::Nth(ordinal(k)),
        (true, None) => ReplaceMode::All,
        (true, Some(k)) => ReplaceMode::From(ordinal(k)),
    };
    let cap = ctx.limits().vals[I_STRING_LENGTH];
    let budget = ctx.live_budget().clone();
    let mut charge = |units| ctx.charge_work(units).map_err(|_| ());
    let replaced = re.replace_sed(
        m.pattern.as_slice(),
        p.slice(sub.rep),
        mode,
        EmptyAdvance::PosixSed,
        cap,
        &budget,
        &mut charge,
    );
    match replaced {
        Ok((bytes, changed)) => {
            m.pattern = bytes;
            Ok(changed)
        }
        Err(ReplaceFail::TooLarge) => Err(too_long(ctx, "string length")),
        Err(ReplaceFail::Match(MatchError::Mem(e))) => Err(Fail::Mem(e)),
        Err(ReplaceFail::Match(_)) => Err(Fail::Work),
    }
}

fn ordinal(n: u64) -> usize {
    match usize::try_from(n) {
        Ok(v) => v,
        Err(_) => usize::MAX,
    }
}

/// The regex a point or a substitution uses: its own, or the last one executed for the empty regex.
fn effective(m: &Machine, index: u32) -> u32 {
    if index == u32::MAX {
        m.last_re.unwrap_or(m.empty_re)
    } else {
        index
    }
}

/// The address of §5.3, with its state updated, and whether a range ends on this line.
#[inline(never)]
fn selection(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    cmd: &Cmd,
    rx: &mut KVec<CompiledRegex>,
    at_last: bool,
) -> Result<Sel, Fail> {
    let (hit, closes) = address(ctx, m, cmd, rx, at_last)?;
    Ok(if !cmd.negate {
        Sel { hit, closes }
    } else {
        // A negated range writes the text of `c` on every selected line (`P-L13-6`).
        Sel { hit: !hit, closes: !hit }
    })
}

#[inline(never)]
fn address(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    cmd: &Cmd,
    rx: &mut KVec<CompiledRegex>,
    at_last: bool,
) -> Result<(bool, bool), Fail> {
    let Addr { first, second } = cmd.addr;
    if first == Point::None {
        return Ok((true, true));
    }
    if second == Point::None {
        let hit = point_match(ctx, m, first, rx, at_last)?;
        return Ok((hit, hit));
    }
    if let (Point::Line(_) | Point::Step(_, _), Point::Line(end)) = (first, second) {
        // The stateless interval of §5.3: a numeric or step start with a fixed numeric end.
        let start = match first {
            Point::Line(n) => n,
            _ => 0,
        };
        let end = end.max(start);
        if start == 0 && end == 0 {
            // A literal 0 selects every line, while a step start selects line 1, its closing line too.
            return Ok(match first {
                Point::Line(_) => (true, m.line_no == 0),
                _ => (m.line_no == 1, m.line_no == 1),
            });
        }
        let hit = m.line_no >= start && m.line_no <= end;
        return Ok((hit, hit && m.line_no == end));
    }
    range_step(ctx, m, cmd.slot, first, second, rx, at_last)
}

#[inline(never)]
fn range_step(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    slot: u32,
    first: Point,
    second: Point,
    rx: &mut KVec<CompiledRegex>,
    at_last: bool,
) -> Result<(bool, bool), Fail> {
    let index = if slot == u32::MAX { None } else { Some(slot as usize) };
    let mut state = match index.and_then(|i| m.ranges.get(i)) {
        Some(state) => *state,
        None => RangeState::Inactive,
    };
    let select = match state {
        RangeState::Inactive => {
            if !point_match(ctx, m, first, rx, at_last)? {
                false
            } else {
                state = match second {
                    Point::Line(end) => {
                        if m.line_no == end {
                            RangeState::Inactive
                        } else {
                            RangeState::Line(end)
                        }
                    }
                    Point::Plus(n) => {
                        let close = m.line_no.saturating_add(n);
                        if m.line_no >= close {
                            RangeState::Inactive
                        } else {
                            RangeState::Plus(close)
                        }
                    }
                    Point::Last => {
                        if at_last {
                            RangeState::Inactive
                        } else {
                            RangeState::Last
                        }
                    }
                    _ => RangeState::Re { started_at: m.line_no, once: false },
                };
                true
            }
        }
        RangeState::Exhausted => false,
        RangeState::Line(end) => {
            if m.line_no == end {
                state = RangeState::Inactive;
            }
            true
        }
        RangeState::Plus(close) => {
            if m.line_no >= close {
                state = RangeState::Inactive;
            }
            true
        }
        RangeState::Last => {
            if at_last {
                state = RangeState::Inactive;
            }
            true
        }
        RangeState::Re { started_at, once } => {
            if m.line_no > started_at && point_match(ctx, m, second, rx, at_last)? {
                state = if once { RangeState::Exhausted } else { RangeState::Inactive };
            }
            true
        }
    };
    if let Some(cell) = index.and_then(|i| m.ranges.get_mut(i)) {
        *cell = state;
    }
    let closes = select && matches!(state, RangeState::Inactive | RangeState::Exhausted);
    Ok((select, closes))
}

fn point_match(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    point: Point,
    rx: &mut KVec<CompiledRegex>,
    at_last: bool,
) -> Result<bool, Fail> {
    match point {
        Point::Line(n) => Ok(m.line_no == n),
        Point::Last => Ok(at_last),
        Point::Step(first, step) => Ok(if step == 0 {
            m.line_no == first
        } else {
            m.line_no >= first && (m.line_no - first) % step == 0
        }),
        Point::Re(index) => regex_match(ctx, m, index, rx),
        Point::None | Point::Plus(_) => Ok(false),
    }
}

fn regex_match(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    index: u32,
    rx: &mut KVec<CompiledRegex>,
) -> Result<bool, Fail> {
    let index = effective(m, index);
    m.last_re = Some(index);
    let Some(re) = rx.get_mut(index as usize) else { return Ok(false) };
    let budget = ctx.live_budget().clone();
    let mut charge = |units| ctx.charge_work(units).map_err(|_| ());
    match re.is_match(m.pattern.as_slice(), &budget, &mut charge) {
        Ok(matched) => Ok(matched),
        Err(MatchError::Mem(e)) => Err(Fail::Mem(e)),
        Err(_) => Err(Fail::Work),
    }
}
