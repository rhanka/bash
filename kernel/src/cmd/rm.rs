use super::cmd_mkdir::{Phase, Task};
use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fs::{Code, Kind};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "rm", kind: CommandKind::Standard, flags: &["-r", "-f", "-v"], start }];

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
    let mut operands = KVec::<KBytes>::new_in(budget);
    for oi in ops.iter() {
        if let Some(w) = args.get(*oi) { operands.try_push(crate::util::bytes_in(w.as_slice(), budget)?)?; }
    }
    let mut tasks = KVec::<Task>::new_in(budget);
    for _ in operands.iter() { tasks.try_push(Task::Not)?; }
    let mut vals = KVec::<bool>::new_in(budget);
    vals.try_push(recursive)?;
    vals.try_push(force)?;
    vals.try_push(verbose)?;
    let mut frame = Rm { args: operands, tasks, vals, probe: None };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

/// Same layout as `cmd_mkdir::Mkdir` (mirrors the `test` builtin's frame, rule R10).
struct Rm {
    args: KVec<KBytes>,
    tasks: KVec<Task>,
    vals: KVec<bool>,
    probe: Option<(Phase, VfsAccess)>,
}
impl Rm {
    fn cursor(&self) -> usize { self.vals.len().saturating_sub(3) }
    fn flag(&self, i: usize) -> bool { self.vals.get(i).copied().unwrap_or(false) }
    fn advance(&mut self, failed: bool) -> Result<(), Fail> {
        self.vals.try_push(failed)?;
        Ok(())
    }
    fn fail_diag(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<bool, Fail> {
        if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
        let ci = self.cursor();
        let line = {
            let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
            super::cmd_mkdir::diag_line("rm", b"cannot remove", w, code, ctx.live_budget())?
        };
        self.args.try_push(line)?;
        Ok(true)
    }
}
impl CmdFrame for Rm {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some((phase, mut vfs)) = self.probe.take() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => { self.probe = Some((phase, vfs)); return Ok(p); }
                    VfsPoll::Ready(reply) => {
                        match (phase, reply) {
                            (Phase::Stat(_), Ok(VfsReply::Info(st))) => {
                                if st.kind == Kind::Dir && !self.flag(0) {
                                    let failed = self.fail_diag(ctx, Code::IsDirectory)?;
                                    self.advance(failed)?;
                                } else {
                                    let ci = self.cursor();
                                    let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
                                    self.probe = Some((Phase::Remove(0), VfsAccess::remove(ctx, w, self.flag(0), self.flag(1))?));
                                }
                            }
                            (Phase::Stat(_), Err(Code::NotFound)) if self.flag(1) => self.advance(false)?,
                            (Phase::Stat(_), Err(code)) => { let f = self.fail_diag(ctx, code)?; self.advance(f)?; }
                            (Phase::Remove(_), Ok(_)) => {
                                if self.flag(2) {
                                    let ci = self.cursor();
                                    let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
                                    ctx.stdout(b"removed '")?;
                                    ctx.stdout(w)?;
                                    ctx.stdout(b"'\n")?;
                                }
                                self.advance(false)?;
                            }
                            (Phase::Remove(_), Err(code)) => { let f = self.fail_diag(ctx, code)?; self.advance(f)?; }
                            _ => self.advance(false)?,
                        }
                    }
                }
                continue;
            }
            if self.cursor() >= self.tasks.len() {
                let failed = self.vals.iter().skip(3).any(|b| *b);
                let start = self.cursor();
                if let Some(errs) = self.args.get(start..) { super::cmd_mkdir::emit_errs(ctx, errs)?; }
                return Ok(CmdPoll::Done(i32::from(failed)));
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let ci = self.cursor();
            let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
            self.probe = Some((Phase::Stat(0), VfsAccess::stat(ctx, w, false)?));
        }
    }
}
