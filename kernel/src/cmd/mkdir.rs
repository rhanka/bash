use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll};
use crate::fs::Code;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "mkdir", kind: CommandKind::Standard, flags: &["-p", "-v"], start }];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let (ops, flags) = match scan_plain(ctx, "mkdir", &args, &[(b"--parents".as_slice(), b'p'), (b"--verbose".as_slice(), b'v')], b"pv")? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    let (mut parents, mut verbose) = (false, false);
    for f in flags.iter() {
        match f { b'p' => parents = true, _ => verbose = true }
    }
    if ops.is_empty() { return support::usage_error(ctx, "mkdir", b"missing operand", 1); }
    let (operands, tasks, vals) = begin(ctx, &args, &ops, &[parents, verbose])?;
    let mut frame = Mkdir { args: operands, tasks, vals, probe: None };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

/// Copies the operand words, one `Not` task per operand and the flag bools: the shared
/// start of mkdir, rmdir and rm.
pub(crate) fn begin(ctx: &mut CmdCtx<'_>, args: &KVec<KBytes>, ops: &[usize], flags: &[bool]) -> Result<(KVec<KBytes>, KVec<Task>, KVec<bool>), Fail> {
    let budget = ctx.live_budget();
    let mut operands = KVec::<KBytes>::new_in(budget);
    for oi in ops {
        if let Some(w) = args.get(*oi) { operands.try_push(crate::util::bytes_in(w.as_slice(), budget)?)?; }
    }
    let mut tasks = KVec::<Task>::new_in(budget);
    for _ in operands.iter() { tasks.try_push(Task::Not)?; }
    let mut vals = KVec::<bool>::new_in(budget);
    for f in flags { vals.try_push(*f)?; }
    Ok((operands, tasks, vals))
}

/// The one plain mixed scan of mkdir, rmdir and rm: operand indices and canonical flag
/// letters. `Err` carries the `Done(1)` poll of an unknown or invalid option.
pub(crate) fn scan_plain(ctx: &mut CmdCtx<'_>, cmd: &str, args: &KVec<KBytes>, longs: &[(&[u8], u8)], shorts: &[u8]) -> Result<Result<(KVec<usize>, KVec<u8>), CmdPoll>, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget().clone();
    let (mut ops, mut flags, mut seen_dd) = (KVec::<usize>::new_in(&budget), KVec::<u8>::new_in(&budget), false);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if seen_dd { ops.try_push(i)?; }
        else if w == b"--" { seen_dd = true; }
        else if w.starts_with(b"--") {
            match longs.iter().find(|(word, _)| *word == w) {
                Some((_, letter)) => flags.try_push(*letter)?,
                None => return Ok(Err(support::unknown_option(ctx, cmd, w)?)),
            }
        } else if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                if shorts.contains(&b) { flags.try_push(b)?; }
                else { return Ok(Err(support::invalid_bundle_opt(ctx, cmd, w.get(p..).unwrap_or(b""))?)); }
                p = p.saturating_add(1);
            }
        } else { ops.try_push(i)?; }
        i = i.saturating_add(1);
    }
    Ok(Ok((ops, flags)))
}

/// One buffered diagnostic line: `<cmd>: <prefix> '<operand>': <reason>\n`.
pub(crate) fn diag_line(cmd: &str, prefix: &[u8], operand: &[u8], code: Code, budget: &crate::mem::Budget) -> Result<KBytes, crate::mem::MemError> {
    let mut line = KBytes::new_in(budget);
    for part in [cmd.as_bytes(), b": ".as_slice(), prefix, b" '", operand, b"': ", fs_err::reason(code).as_bytes(), b"\n"] {
        line.try_extend_from_slice(part)?;
    }
    Ok(line)
}

/// One buffered verbose line: `<prefix><operand>'\n`.
pub(crate) fn vline(prefix: &[u8], operand: &[u8], budget: &crate::mem::Budget) -> Result<KBytes, crate::mem::MemError> {
    let mut line = KBytes::new_in(budget);
    for part in [prefix, operand, b"'\n".as_slice()] { line.try_extend_from_slice(part)?; }
    Ok(line)
}

/// Writes the buffered tail at the end of a run: the verbose lines (those starting with
/// `vpre`) to stdout first, after their total passes the output cap check, then the
/// buffered diagnostics to stderr, so a shared sink keeps operand order and a limit
/// row writes no stdout at all.
pub(crate) fn flush_tail(ctx: &mut CmdCtx<'_>, tail: &[KBytes], vpre: &[u8]) -> Result<(), Fail> {
    let mut total = 0u64;
    for l in tail { if l.as_slice().starts_with(vpre) { total = total.saturating_add(l.len() as u64); } }
    if total > 0 && !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }
    for l in tail { if l.as_slice().starts_with(vpre) { ctx.stdout(l.as_slice())?; } }
    for l in tail { if !l.as_slice().starts_with(vpre) { support::write_stderr_parts(ctx, &[l.as_slice()])?; } }
    Ok(())
}

/// In-flight phase of mkdir, rmdir and rm; the payload carries rmdir's current prefix end.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase { Load(u32), Stat(u32), Remove(u32) }

/// One marker per operand in `tasks` (its length is the operand count); layout parity
/// with the `test` builtin's task list so the frames share one drop glue (rule R10).
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub(crate) enum Task { Eval(usize, usize), Not, Logic { and: bool, rhs: (usize, usize) } }

/// Field layout mirrors the `test` builtin's frame (size rule R10): `args` holds the
/// operand words followed by buffered diagnostic lines, `vals` holds the flag bools
/// followed by one outcome bool per settled operand, `probe` the in-flight access.
struct Mkdir {
    args: KVec<KBytes>,
    tasks: KVec<Task>,
    vals: KVec<bool>,
    probe: Option<(Phase, VfsAccess)>,
}

impl Mkdir {
    fn cursor(&self) -> usize { self.vals.len().saturating_sub(2) }
    fn flag(&self, i: usize) -> bool { self.vals.get(i).copied().unwrap_or(false) }
}

impl CmdFrame for Mkdir {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some((phase, mut vfs)) = self.probe.take() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => { self.probe = Some((phase, vfs)); return Ok(p); }
                    VfsPoll::Ready(reply) => {
                        let mut failed = false;
                        match reply {
                            Ok(_) => {
                                if self.flag(1) {
                                    let line = {
                                        let ci = self.cursor();
                                        let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
                                        vline(b"mkdir: created directory '", w, ctx.live_budget())?
                                    };
                                    self.args.try_push(line)?;
                                }
                            }
                            Err(code) => {
                                if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
                                let ci = self.cursor();
                                let line = {
                                    let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
                                    diag_line("mkdir", b"cannot create directory", w, code, ctx.live_budget())?
                                };
                                self.args.try_push(line)?;
                                failed = true;
                            }
                        }
                        self.vals.try_push(failed)?;
                    }
                }
                continue;
            }
            if self.cursor() >= self.tasks.len() {
                let failed = self.vals.iter().skip(2).any(|b| *b);
                let start = self.cursor();
                if let Some(tail) = self.args.get(start..) { flush_tail(ctx, tail, b"mkdir: created directory '")?; }
                return Ok(CmdPoll::Done(i32::from(failed)));
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let ci = self.cursor();
            let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
            self.probe = Some((Phase::Stat(0), VfsAccess::mkdir(ctx, w, self.flag(0), None)?));
        }
    }
}
