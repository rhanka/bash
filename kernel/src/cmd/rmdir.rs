use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fs::{Code, Kind};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "rmdir", kind: CommandKind::Standard, flags: &["-p", "-v"], start }];

const HELP: &str = "Usage: rmdir [-pv] DIRECTORY...\nRemove empty directories.\n\nOptions:\n  -p, --parents   Remove DIRECTORY and its ancestors\n  -v, --verbose   Output a diagnostic for every directory processed\n";
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Load, Stat, Remove }

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (ops, flags) = match super::cmd_mkdir::scan_plain(ctx, "rmdir", &args, &[(b"--parents".as_slice(), b'p'), (b"--verbose".as_slice(), b'v')], b"pv")? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    let (mut parents, mut verbose) = (false, false);
    for f in flags.iter() {
        match f { b'p' => parents = true, _ => verbose = true }
    }
    let budget = ctx.live_budget();
    if ops.is_empty() { return support::usage_error(ctx, "rmdir", b"missing operand", 1); }
    let mut frame = Rmdir { cmd: "rmdir", operands: args, dash: support::Dash::Path, idx: 0, in_flight: None, aggregate: 0, buffers: super::cmd_mkdir::new_buffers(budget)?, ops, failed: false, flags: u8::from(parents) | u8::from(verbose) << 1 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

/// The prefix end of the parent of `p` as typed, or `None` when none or `.` or `/` (section 5.21).
fn parent_end(p: &[u8]) -> Option<usize> {
    let mut end = p.len();
    while end > 1 && p.get(end - 1) == Some(&b'/') { end -= 1; }
    let t = p.get(..end)?;
    let pos = t.iter().rposition(|&b| b == b'/')?;
    if pos == 0 || t.get(..pos) == Some(b".".as_slice()) { return None; }
    Some(pos)
}

/// Same field layout as `cmd_mkdir::Mkdir` (mirrors `support::Inputs`, plus flags): shared drop glue.
#[allow(dead_code)]
struct Rmdir {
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

impl Rmdir {
    fn phase(&self) -> Phase {
        match self.flags >> 2 { 1 => Phase::Stat, 2 => Phase::Remove, _ => Phase::Load }
    }
    fn set_phase(&mut self, phase: Phase) {
        let bits = match phase { Phase::Stat => 1, Phase::Remove => 2, Phase::Load => 0 };
        self.flags = (self.flags & 3) | bits << 2;
    }
    fn advance(&mut self) {
        self.idx = self.idx.saturating_add(1);
        self.set_phase(Phase::Load);
    }

    fn word(&self) -> &[u8] {
        let oi = self.ops.get(self.idx).copied().unwrap_or(0);
        self.operands.get(oi).map_or(b"".as_slice(), KBytes::as_slice)
    }
    fn cur_end(&self) -> u32 { (self.aggregate >> 32) as u32 }
    fn set_cur_end(&mut self, end: u32) {
        self.aggregate = (self.aggregate & 0xffff_ffff) | u64::from(end) << 32;
    }
    fn fail_diag(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Fail> {
        if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
        let line = {
            let w = self.word();
            let end = (self.cur_end() as usize).min(w.len());
            super::cmd_mkdir::diag_line(self.cmd, b"failed to remove", w.get(..end).unwrap_or(b""), code, ctx.live_budget())?
        };
        if let Some(buf) = self.buffers.get_mut(1) { buf.data.try_append(line.as_slice())?; }
        self.failed = true;
        Ok(())
    }
}
impl CmdFrame for Rmdir {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some(vfs) = self.in_flight.as_mut() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(p),
                    VfsPoll::Ready(reply) => {
                        self.in_flight = None;
                        match (self.phase(), reply) {
                            (Phase::Stat, Ok(VfsReply::Info(st))) => {
                                if st.kind == Kind::Dir { self.set_phase(Phase::Remove); }
                                else { self.fail_diag(ctx, Code::NotDirectory)?; self.advance(); }
                            }
                            (Phase::Stat, Err(code)) => { self.fail_diag(ctx, code)?; self.advance(); }
                            (Phase::Remove, Ok(_)) => {
                                if self.flags & 2 != 0 {
                                    let (end, oi) = (self.cur_end() as usize, self.ops.get(self.idx).copied().unwrap_or(0));
                                    if let (Some(w), Some(buf)) = (self.operands.get(oi), self.buffers.get_mut(0)) {
                                        let p = w.as_slice().get(..end.min(w.len())).unwrap_or(b"");
                                        buf.data.try_append(b"rmdir: removing directory, '")?;
                                        buf.data.try_append(p)?;
                                        buf.data.try_append(b"'\n")?;
                                    }
                                }
                                let w = self.word();
                                let next = if self.flags & 1 != 0 { w.get(..(self.cur_end() as usize).min(w.len())).and_then(parent_end) } else { None };
                                match next {
                                    Some(end) => {
                                        self.set_cur_end(u32::try_from(end).unwrap_or(u32::MAX));
                                        self.set_phase(Phase::Stat);
                                    }
                                    _ => self.advance(),
                                }
                            }
                            (Phase::Remove, Err(code)) => { self.fail_diag(ctx, code)?; self.advance(); }
                            _ => self.advance(),
                        }
                    }
                }
                continue;
            }
            if self.idx >= self.ops.len() {
                let mut written = self.aggregate & 0xffff_ffff;
                let poll = super::cmd_mkdir::flush_buffers(ctx, &self.buffers, &mut written)?;
                self.aggregate = (self.aggregate & !0xffff_ffff) | written;
                return match poll {
                    CmdPoll::Done(_) => Ok(CmdPoll::Done(i32::from(self.failed))),
                    other => Ok(other),
                };
            }
            if self.phase() == Phase::Load {
                let oi = self.ops.get(self.idx).copied().unwrap_or(0);
                let len = self.operands.get(oi).map_or(0, KBytes::len);
                self.set_cur_end(u32::try_from(len).unwrap_or(u32::MAX));
                self.set_phase(Phase::Stat);
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let oi = self.ops.get(self.idx).copied().unwrap_or(0);
            let end = self.cur_end() as usize;
            let p = self.operands.get(oi).map_or(b"".as_slice(), |a| a.as_slice().get(..end.min(a.len())).unwrap_or(b""));
            self.in_flight = Some(match self.phase() {
                Phase::Remove => VfsAccess::remove(ctx, p, false, false)?,
                _ => VfsAccess::stat(ctx, p, false)?,
            });
        }
    }
}
