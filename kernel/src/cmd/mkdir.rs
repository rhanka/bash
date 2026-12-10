use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "mkdir", kind: CommandKind::Standard, flags: &["-p", "-v"], start }];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (ops, flags) = match scan_plain(ctx, "mkdir", &args, &[(b"--parents".as_slice(), b'p'), (b"--verbose".as_slice(), b'v')], b"pv")? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    let (mut parents, mut verbose) = (false, false);
    for f in flags.iter() {
        match f { b'p' => parents = true, _ => verbose = true }
    }
    let budget = ctx.live_budget();
    if ops.is_empty() { return support::usage_error(ctx, "mkdir", b"missing operand", 1); }
    let mut operands = KVec::<KBytes>::new_in(budget);
    for oi in ops.iter() {
        if let Some(w) = args.get(*oi) { operands.try_push(crate::util::bytes_in(w.as_slice(), budget)?)?; }
    }
    let mut tasks = KVec::<Task>::new_in(budget);
    for _ in operands.iter() { tasks.try_push(Task::Not)?; }
    let mut vals = KVec::<bool>::new_in(budget);
    vals.try_push(parents)?;
    vals.try_push(verbose)?;
    let mut frame = Mkdir { args: operands, tasks, vals, probe: None };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

/// The one plain mixed scan of mkdir, rmdir and rm: operand indices and canonical flag
/// letters. `Err` carries the `Done(1)` poll of an unknown or invalid option.
pub(crate) fn scan_plain(ctx: &mut CmdCtx<'_>, cmd: &str, args: &KVec<KBytes>, longs: &[(&[u8], u8)], shorts: &[u8]) -> Result<Result<(KVec<usize>, KVec<u8>), CmdPoll>, Fail> {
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
#[inline(always)]
pub(crate) fn diag_line(cmd: &str, prefix: &[u8], operand: &[u8], code: Code, budget: &crate::mem::Budget) -> Result<KBytes, crate::mem::MemError> {
    let mut line = KBytes::new_in(budget);
    for part in [cmd.as_bytes(), b": ".as_slice(), prefix, b" '", operand, b"': ", fs_err::reason(code).as_bytes(), b"\n"] {
        line.try_extend_from_slice(part)?;
    }
    Ok(line)
}

/// Writes buffered diagnostics after stdout is flushed, so a shared sink keeps operand order.
#[inline(always)]
pub(crate) fn emit_errs(ctx: &mut CmdCtx<'_>, errs: &[KBytes]) -> Result<(), Fail> {
    for line in errs {
        support::write_stderr_parts(ctx, &[line])?;
    }
    Ok(())
}

/// Flushes the buffered verbose lines to stdout; `Done(status)` when the buffer is empty.
/// Kept for the chmod follow-up patch, which still buffers its verbose lines.
#[allow(dead_code)]
#[inline(always)]
pub(crate) fn flush_out(ctx: &mut CmdCtx<'_>, out: &KBytes, pos: &mut usize, failed: bool) -> Result<CmdPoll, Fail> {
    if *pos == 0 && !out.is_empty() && !ctx.fiber.out_len_ok(out.len() as u64) { return Err(Fail::Output); }
    while *pos < out.len() {
        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
        let end = pos.saturating_add(BYTE_CHUNK).min(out.len());
        let chunk = out.get(*pos..end).unwrap_or(b"");
        if chunk.is_empty() { break; }
        ctx.stdout(chunk)?;
        *pos = end;
    }
    Ok(CmdPoll::Done(i32::from(failed)))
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
                                    let ci = self.cursor();
                                    let w = self.args.get(ci).map_or(b"".as_slice(), KBytes::as_slice);
                                    ctx.stdout(b"mkdir: created directory '")?;
                                    ctx.stdout(w)?;
                                    ctx.stdout(b"'\n")?;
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
                if let Some(errs) = self.args.get(start..) { emit_errs(ctx, errs)?; }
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
