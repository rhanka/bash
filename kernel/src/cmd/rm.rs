use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fs::{Code, Kind};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "rm", kind: CommandKind::Standard, flags: &["-r", "-f", "-v"], start }];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Load, Stat, Remove }

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (ops, flags) = match super::cmd_mkdir::scan_plain(ctx, "rm", &args, &[(b"--recursive".as_slice(), b'r'), (b"--force".as_slice(), b'f'), (b"--verbose".as_slice(), b'v')], b"rRfv")? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    let (mut recursive, mut force, mut verbose) = (false, false, false);
    for f in flags.iter() {
        match f { b'r' | b'R' => recursive = true, b'f' => force = true, _ => verbose = true }
    }
    let budget = ctx.live_budget();
    if ops.is_empty() {
        if force { return Ok(CmdPoll::Done(0)); }
        return support::usage_error(ctx, "rm", b"missing operand", 1);
    }
    let mut frame = Rm { cmd: "rm", operands: args, dash: support::Dash::Path, idx: 0, in_flight: None, aggregate: 0, buffers: super::cmd_mkdir::new_buffers(budget)?, ops, failed: false, flags: u8::from(recursive) | u8::from(force) << 1 | u8::from(verbose) << 2 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

/// Same field layout as `cmd_mkdir::Mkdir` (mirrors `support::Inputs`, plus flags): shared drop glue.
#[allow(dead_code)]
struct Rm {
    cmd: &'static str,
    operands: KVec<KBytes>,
    dash: support::Dash,
    idx: usize,
    in_flight: Option<VfsAccess>,
    aggregate: u64,
    buffers: KVec<support::Input>,
    ops: KVec<usize>,
    failed: bool,
    flags: u8,
}
impl Rm {
    fn phase(&self) -> Phase {
        match self.flags >> 3 { 1 => Phase::Stat, 2 => Phase::Remove, _ => Phase::Load }
    }
    fn set_phase(&mut self, phase: Phase) {
        let bits = match phase { Phase::Stat => 1, Phase::Remove => 2, Phase::Load => 0 };
        self.flags = (self.flags & 7) | bits << 3;
    }
    fn advance(&mut self) {
        self.idx = self.idx.saturating_add(1);
        self.set_phase(Phase::Load);
    }
    fn word(&self) -> &[u8] {
        let oi = self.ops.get(self.idx).copied().unwrap_or(0);
        self.operands.get(oi).map_or(b"".as_slice(), KBytes::as_slice)
    }
    fn fail_diag(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Fail> {
        if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
        let line = {
            let w = self.word();
            super::cmd_mkdir::diag_line(self.cmd, b"cannot remove", w, code, ctx.live_budget())?
        };
        if let Some(buf) = self.buffers.get_mut(1) { buf.data.try_append(line.as_slice())?; }
        self.failed = true;
        Ok(())
    }
}
impl CmdFrame for Rm {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some(vfs) = self.in_flight.as_mut() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(p),
                    VfsPoll::Ready(reply) => {
                        self.in_flight = None;
                        match (self.phase(), reply) {
                            (Phase::Stat, Ok(VfsReply::Info(st))) => {
                                if st.kind == Kind::Dir && self.flags & 1 == 0 {
                                    self.fail_diag(ctx, Code::IsDirectory)?;
                                    self.advance();
                                } else { self.set_phase(Phase::Remove); }
                            }
                            (Phase::Stat, Err(Code::NotFound)) if self.flags & 2 != 0 => self.advance(),
                            (Phase::Stat, Err(code)) => { self.fail_diag(ctx, code)?; self.advance(); }
                            (Phase::Remove, Ok(_)) => {
                                if self.flags & 4 != 0 {
                                    let oi = self.ops.get(self.idx).copied().unwrap_or(0);
                                    if let (Some(w), Some(buf)) = (self.operands.get(oi), self.buffers.get_mut(0)) {
                                        buf.data.try_append(b"removed '")?;
                                        buf.data.try_append(w.as_slice())?;
                                        buf.data.try_append(b"'\n")?;
                                    }
                                }
                                self.advance();
                            }
                            (Phase::Remove, Err(code)) => { self.fail_diag(ctx, code)?; self.advance(); }
                            _ => self.advance(),
                        }
                    }
                }
                continue;
            }
            if self.idx >= self.ops.len() {
                return match super::cmd_mkdir::flush_buffers(ctx, &self.buffers, &mut self.aggregate)? {
                    CmdPoll::Done(_) => Ok(CmdPoll::Done(i32::from(self.failed))),
                    other => Ok(other),
                };
            }
            if self.phase() == Phase::Load { self.set_phase(Phase::Stat); }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let oi = self.ops.get(self.idx).copied().unwrap_or(0);
            let w = self.operands.get(oi).map_or(b"".as_slice(), KBytes::as_slice);
            self.in_flight = Some(match self.phase() {
                Phase::Remove => VfsAccess::remove(ctx, w, self.flags & 1 != 0, self.flags & 2 != 0)?,
                _ => VfsAccess::stat(ctx, w, false)?,
            });
        }
    }
}
