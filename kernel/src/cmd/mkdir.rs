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
    let mut frame = Mkdir { args, ops, idx: 0, parents, verbose, in_flight: None, failed: false, cur: KBytes::new_in(budget), out: KBytes::new_in(budget), out_pos: 0, errs: KVec::new_in(budget) };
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
pub(crate) fn emit_errs(ctx: &mut CmdCtx<'_>, errs: &KVec<KBytes>) -> Result<(), Fail> {
    for line in errs.iter() {
        support::write_stderr_parts(ctx, &[line])?;
    }
    Ok(())
}

/// Flushes the buffered verbose lines to stdout; `Done(status)` when the buffer is empty.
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

struct Mkdir {
    args: KVec<KBytes>,
    ops: KVec<usize>,
    idx: usize,
    parents: bool,
    verbose: bool,
    in_flight: Option<VfsAccess>,
    failed: bool,
    cur: KBytes,
    out: KBytes,
    out_pos: usize,
    errs: KVec<KBytes>,
}

impl CmdFrame for Mkdir {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some(vfs) = self.in_flight.as_mut() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(p),
                    VfsPoll::Ready(reply) => {
                        self.in_flight = None;
                        match reply {
                            Ok(_) => {
                                if self.verbose {
                                    self.out.try_extend_from_slice(b"mkdir: created directory '")?;
                                    self.out.try_extend_from_slice(&self.cur)?;
                                    self.out.try_extend_from_slice(b"'\n")?;
                                }
                            }
                            Err(code) => {
                                if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
                                self.errs.try_push(diag_line("mkdir", b"cannot create directory", &self.cur, code, ctx.live_budget())?)?;
                                self.failed = true;
                            }
                        }
                        self.idx = self.idx.saturating_add(1);
                    }
                }
                continue;
            }
            if self.idx >= self.ops.len() {
                return match flush_out(ctx, &self.out, &mut self.out_pos, self.failed)? {
                    CmdPoll::Done(_) => { emit_errs(ctx, &self.errs)?; Ok(CmdPoll::Done(i32::from(self.failed))) }
                    other => Ok(other),
                };
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let oi = self.ops.get(self.idx).copied().unwrap_or(0);
            self.cur.clear();
            if let Some(a) = self.args.get(oi) { self.cur.try_extend_from_slice(a.as_slice())?; }
            self.in_flight = Some(VfsAccess::mkdir(ctx, &self.cur, self.parents, None)?);
        }
    }
}
