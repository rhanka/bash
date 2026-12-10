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
    let mut frame = Rmdir { args, ops, idx: 0, flags: u8::from(parents) | u8::from(verbose) << 1, in_flight: None, failed: false, cur: KBytes::new_in(budget), out: KBytes::new_in(budget), out_pos: 0, errs: KVec::new_in(budget) };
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

struct Rmdir {
    args: KVec<KBytes>,
    ops: KVec<usize>,
    idx: usize,
    flags: u8,
    in_flight: Option<VfsAccess>,
    failed: bool,
    cur: KBytes,
    out: KBytes,
    out_pos: usize,
    errs: KVec<KBytes>,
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

    fn fail_diag(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Fail> {
        if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
        self.errs.try_push(super::cmd_mkdir::diag_line("rmdir", b"failed to remove", &self.cur, code, ctx.live_budget())?)?;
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
                                    self.out.try_extend_from_slice(b"rmdir: removing directory, '")?;
                                    self.out.try_extend_from_slice(&self.cur)?;
                                    self.out.try_extend_from_slice(b"'\n")?;
                                }
                                match parent_end(&self.cur) {
                                    Some(end) if self.flags & 1 != 0 => {
                                        self.cur.truncate(end);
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
                return match super::cmd_mkdir::flush_out(ctx, &self.out, &mut self.out_pos, self.failed)? {
                    CmdPoll::Done(_) => { super::cmd_mkdir::emit_errs(ctx, &self.errs)?; Ok(CmdPoll::Done(i32::from(self.failed))) }
                    other => Ok(other),
                };
            }
            if self.phase() == Phase::Load {
                let oi = self.ops.get(self.idx).copied().unwrap_or(0);
                self.cur.clear();
                if let Some(a) = self.args.get(oi) { self.cur.try_extend_from_slice(a.as_slice())?; }
                self.set_phase(Phase::Stat);
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            self.in_flight = Some(match self.phase() {
                Phase::Remove => VfsAccess::remove(ctx, &self.cur, false, false)?,
                _ => VfsAccess::stat(ctx, &self.cur, false)?,
            });
        }
    }
}
