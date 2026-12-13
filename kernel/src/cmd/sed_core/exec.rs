//! `sed` cycle executor (spec L13 §5.3, §5.4): one flat program, no VFS access, no line splitting.
use super::{Addr, Cmd, Op, Point, Program, RangeState};
use crate::cmd::support;
use crate::cmd::CmdCtx;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::I_STRING_LENGTH;
use crate::mem::{Budget, KBytes, KChunks, KVec};
use crate::regex::{CompiledRegex, EmptyAdvance, MatchError, ReplaceFail, ReplaceMode};

/// What the frame must do when `run` returns.
pub(crate) enum Step {
    /// The cycle ended: read a line, or finish at end of input.
    NeedLine,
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
}

impl Machine {
    /// A machine before the program exists, filled in `prepare`.
    pub(crate) fn idle(b: &Budget) -> Self {
        Self {
            pc: 0, line_no: 0, pattern: KBytes::new_in(b), newline: false, hold: KBytes::new_in(b),
            out: KChunks::new_in(b), ranges: KVec::new_in(b), last_re: None, empty_re: u32::MAX,
            quiet: false, pending_nl: false,
        }
    }

    /// Fills `idle` for `p`: the frame keeps one machine for its whole life, so no cycle run
    /// ever drops a whole machine (rule R10 counts one drop glue per owned type).
    pub(crate) fn fill(&mut self, p: &Program, empty_re: u32) -> Result<(), Fail> {
        for cmd in p.cmds.iter() {
            if cmd.slot == u32::MAX {
                continue;
            }
            let state = match (cmd.addr.first, cmd.addr.second) {
                (Point::Line(0), Point::Re(_)) => RangeState::Re { started_at: 0, once: true },
                _ => RangeState::Inactive,
            };
            self.ranges.try_push(state)?;
        }
        self.empty_re = empty_re;
        self.quiet = p.quiet;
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
    }

    /// Starts a cycle on the pattern space the caller already swapped in.
    pub(crate) fn start_cycle(&mut self, line_no: u64, newline: bool) {
        self.line_no = line_no;
        self.newline = newline;
    }
}

/// Runs commands until the cycle ends. `at_last` is true when the pattern is the last input line.
pub(crate) fn run(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    p: &Program,
    rx: &mut KVec<CompiledRegex>,
    at_last: bool,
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
            return Ok(Step::NeedLine);
        };
        ctx.charge_work(1)?;
        if !selected(ctx, m, cmd, rx, at_last)? {
            m.pc = match cmd.op {
                Op::Group { end } => end,
                _ => m.pc.saturating_add(1),
            };
            continue;
        }
        if ctx.coverage_enabled() {
            ctx.hit_coverage(kind(&cmd.op))?;
        }
        match &cmd.op {
            Op::Sub(sub) => {
                let replaced = substitute(ctx, m, rx, p, sub)?;
                if replaced && sub.print {
                    emit_pattern(ctx, m)?;
                }
                m.pc = m.pc.saturating_add(1);
            }
            Op::Print => {
                emit_pattern(ctx, m)?;
                m.pc = m.pc.saturating_add(1);
            }
            Op::Delete => {
                m.pc = 0;
                return Ok(Step::NeedLine);
            }
            Op::Quit { silent } => {
                if !*silent && !m.quiet {
                    emit_pattern(ctx, m)?;
                }
                return Ok(Step::Quit);
            }
            Op::Group { .. } => m.pc = m.pc.saturating_add(1),
            Op::Exchange => {
                core::mem::swap(&mut m.pattern, &mut m.hold);
                m.pc = m.pc.saturating_add(1);
            }
        }
    }
}

fn kind(op: &Op) -> &'static str {
    match op {
        Op::Sub(_) => "sed:cmd:substitute",
        Op::Print => "sed:cmd:print",
        Op::Delete => "sed:cmd:delete",
        Op::Quit { silent: false } => "sed:cmd:quit",
        Op::Quit { silent: true } => "sed:cmd:quitSilent",
        Op::Group { .. } => "sed:cmd:group",
        Op::Exchange => "sed:cmd:exchange",
    }
}

/// The pattern space limit: a command limit, not a fatal one (§5.7).
fn too_long(ctx: &CmdCtx<'_>, what: &str) -> Fail {
    support::limit(ctx, "sed", what, ctx.limits().vals[I_STRING_LENGTH], true, "maxStringLength")
}

fn emit_pattern(ctx: &mut CmdCtx<'_>, m: &mut Machine) -> Result<(), Fail> {
    let cap = ctx.limits().vals[I_STRING_LENGTH];
    let add = (m.pattern.len() as u64)
        .saturating_add(u64::from(m.newline))
        .saturating_add(u64::from(m.pending_nl));
    if m.out.len().saturating_add(add) > cap {
        return Err(support::limit(ctx, "sed", "output size", cap, true, "maxStringLength"));
    }
    ctx.charge_work((m.pattern.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    if m.pending_nl {
        m.out.try_append(b"\n")?;
    }
    m.out.try_append(m.pattern.as_slice())?;
    if m.newline {
        m.out.try_append(b"\n")?;
    }
    m.pending_nl = !m.newline;
    Ok(())
}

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
        p.rep(sub.rep),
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

fn selected(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    cmd: &Cmd,
    rx: &mut KVec<CompiledRegex>,
    at_last: bool,
) -> Result<bool, Fail> {
    Ok(address(ctx, m, cmd, rx, at_last)? != cmd.negate)
}

fn address(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    cmd: &Cmd,
    rx: &mut KVec<CompiledRegex>,
    at_last: bool,
) -> Result<bool, Fail> {
    let Addr { first, second } = cmd.addr;
    if first == Point::None {
        return Ok(true);
    }
    if second == Point::None {
        return point_match(ctx, m, first, rx, at_last);
    }
    if let (Point::Line(_) | Point::Step(_, _), Point::Line(end)) = (first, second) {
        // The stateless interval of §5.3: a numeric or step start with a fixed numeric end.
        let start = match first {
            Point::Line(n) => n,
            _ => 0,
        };
        let end = end.max(start);
        return Ok(match (start, end) {
            (0, 0) => match first {
                Point::Line(_) => true,
                _ => m.line_no == 1,
            },
            _ => m.line_no >= start && m.line_no <= end,
        });
    }
    range_step(ctx, m, cmd.slot, first, second, rx, at_last)
}

fn range_step(
    ctx: &mut CmdCtx<'_>,
    m: &mut Machine,
    slot: u32,
    first: Point,
    second: Point,
    rx: &mut KVec<CompiledRegex>,
    at_last: bool,
) -> Result<bool, Fail> {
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
    Ok(select)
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
