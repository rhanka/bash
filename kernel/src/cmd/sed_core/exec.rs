//! `sed` cycle executor (spec L13 §5.3, §5.4): one flat program, no VFS access, no line splitting.
use super::{Addr, Cmd, Op, Point, Program, RangeState};
use crate::cmd::support;
use crate::cmd::CmdCtx;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::I_STRING_LENGTH;
use crate::mem::{KBytes, KChunks, KVec};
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
    pub(crate) fn new(ctx: &CmdCtx<'_>, p: &Program, empty_re: u32) -> Result<Self, Fail> {
        let budget = ctx.live_budget().clone();
        let mut ranges = KVec::new_in(&budget);
        for cmd in p.cmds.iter() {
            if cmd.slot == u32::MAX {
                continue;
            }
            let state = match (cmd.addr.first, cmd.addr.second) {
                (Point::Line(0), Point::Re(_)) => RangeState::Re { started_at: 0, once: true },
                _ => RangeState::Inactive,
            };
            ranges.try_push(state)?;
        }
        Ok(Self {
            pc: 0,
            line_no: 0,
            pattern: KBytes::new_in(&budget),
            newline: false,
            hold: KBytes::new_in(&budget),
            out: KChunks::new_in(&budget),
            ranges,
            last_re: None,
            empty_re,
            quiet: p.quiet,
            pending_nl: false,
        })
    }

    /// Starts a cycle on the line just read, which the command limits already accepted.
    pub(crate) fn start_cycle(&mut self, line_no: u64, text: KBytes, newline: bool) {
        self.line_no = line_no;
        self.pattern = text;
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
                let replaced = substitute(ctx, m, rx, sub)?;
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
