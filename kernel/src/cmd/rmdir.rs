use super::cmd_mkdir::{Phase, Task};
use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fs::{Code, Kind};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "rmdir", kind: CommandKind::Standard, flags: &["-p", "-v"], start }];

const HELP: &str = "Usage: rmdir [-pv] DIRECTORY...\nRemove empty directories.\n\nOptions:\n  -p, --parents   Remove DIRECTORY and its ancestors\n  -v, --verbose   Output a diagnostic for every directory processed\n";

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
    let mut operands = KVec::<KBytes>::new_in(budget);
    for oi in ops.iter() {
        if let Some(w) = args.get(*oi) { operands.try_push(crate::util::bytes_in(w.as_slice(), budget)?)?; }
    }
    let mut tasks = KVec::<Task>::new_in(budget);
    for _ in operands.iter() { tasks.try_push(Task::Not)?; }
    let mut vals = KVec::<bool>::new_in(budget);
    vals.try_push(parents)?;
    vals.try_push(verbose)?;
    let mut frame = Rmdir { args: operands, tasks, vals, probe: None };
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

/// Same layout as `cmd_mkdir::Mkdir` (mirrors the `test` builtin's frame, rule R10).
struct Rmdir {
    args: KVec<KBytes>,
    tasks: KVec<Task>,
    vals: KVec<bool>,
    probe: Option<(Phase, VfsAccess)>,
}
impl Rmdir {
    fn cursor(&self) -> usize { self.vals.len().saturating_sub(2) }
    fn flag(&self, i: usize) -> bool { self.vals.get(i).copied().unwrap_or(false) }
    fn advance(&mut self, failed: bool) -> Result<(), Fail> {
        self.vals.try_push(failed)?;
        Ok(())
    }
    fn fail_diag(&mut self, ctx: &mut CmdCtx<'_>, code: Code, end: u32) -> Result<bool, Fail> {
        if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
        let ci = self.cursor();
        let line = {
            let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
            let p = w.get(..(end as usize).min(w.len())).unwrap_or(b"");
            super::cmd_mkdir::diag_line("rmdir", b"failed to remove", p, code, ctx.live_budget())?
        };
        self.args.try_push(line)?;
        Ok(true)
    }
}
impl CmdFrame for Rmdir {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some((phase, mut vfs)) = self.probe.take() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => { self.probe = Some((phase, vfs)); return Ok(p); }
                    VfsPoll::Ready(reply) => {
                        match (phase, reply) {
                            (Phase::Stat(end), Ok(VfsReply::Info(st))) => {
                                if st.kind == Kind::Dir {
                                    let ci = self.cursor();
                                    let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
                                    let p = w.get(..(end as usize).min(w.len())).unwrap_or(b"");
                                    self.probe = Some((Phase::Remove(end), VfsAccess::remove(ctx, p, false, false)?));
                                } else {
                                    let failed = self.fail_diag(ctx, Code::NotDirectory, end)?;
                                    self.advance(failed)?;
                                }
                            }
                            (Phase::Stat(end), Err(code)) => { let f = self.fail_diag(ctx, code, end)?; self.advance(f)?; }
                            (Phase::Remove(end), Ok(_)) => {
                                if self.flag(1) {
                                    let ci = self.cursor();
                                    let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
                                    let p = w.get(..(end as usize).min(w.len())).unwrap_or(b"");
                                    ctx.stdout(b"rmdir: removing directory, '")?;
                                    ctx.stdout(p)?;
                                    ctx.stdout(b"'\n")?;
                                }
                                let next = {
                                    let ci = self.cursor();
                                    let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
                                    let p = w.get(..(end as usize).min(w.len())).unwrap_or(b"");
                                    if self.flag(0) { parent_end(p) } else { None }
                                };
                                match next {
                                    Some(next_end) => {
                                        let ci = self.cursor();
                                        let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
                                        let p = w.get(..next_end).unwrap_or(b"");
                                        self.probe = Some((Phase::Stat(u32::try_from(next_end).unwrap_or(u32::MAX)), VfsAccess::stat(ctx, p, false)?));
                                    }
                                    None => self.advance(false)?,
                                }
                            }
                            (Phase::Remove(end), Err(code)) => { let f = self.fail_diag(ctx, code, end)?; self.advance(f)?; }
                            _ => self.advance(false)?,
                        }
                    }
                }
                continue;
            }
            if self.cursor() >= self.tasks.len() {
                let failed = self.vals.iter().skip(2).any(|b| *b);
                let start = self.cursor();
                if let Some(errs) = self.args.get(start..) { super::cmd_mkdir::emit_errs(ctx, errs)?; }
                return Ok(CmdPoll::Done(i32::from(failed)));
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let ci = self.cursor();
            let end = self.args.get(ci).map_or(0, KBytes::len);
            let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
            self.probe = Some((Phase::Stat(u32::try_from(end).unwrap_or(u32::MAX)), VfsAccess::stat(ctx, w, false)?));
        }
    }
}
