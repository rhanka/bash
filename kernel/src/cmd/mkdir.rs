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
    let mut frame = Mkdir { cmd: "mkdir", operands: args, dash: support::Dash::Path, idx: 0, in_flight: None, aggregate: 0, buffers: new_buffers(budget)?, ops, failed: false, flags: u8::from(parents) | u8::from(verbose) << 1 };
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

/// The two frame buffers of mkdir, rmdir and rm: verbose stdout first, buffered diagnostics second.
pub(crate) fn new_buffers(budget: &crate::mem::Budget) -> Result<KVec<support::Input>, crate::mem::MemError> {
    let mut buffers = KVec::<support::Input>::new_in(budget);
    buffers.try_push(support::Input { operand: None, data: crate::mem::KChunks::new_in(budget) })?;
    buffers.try_push(support::Input { operand: None, data: crate::mem::KChunks::new_in(budget) })?;
    Ok(buffers)
}

/// Writes buffered diagnostics after stdout is flushed, so a shared sink keeps operand order.
#[inline(always)]
pub(crate) fn emit_errs(ctx: &mut CmdCtx<'_>, data: &crate::mem::KChunks) -> Result<(), Fail> {
    let total = data.len();
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }
    let (mut pos, mut buf) = (0u64, [0u8; BYTE_CHUNK]);
    while pos < total {
        let n = data.read_at(pos, &mut buf);
        if n == 0 { break; }
        ctx.stderr(buf.get(..n).unwrap_or(b""))?;
        pos = pos.saturating_add(n as u64);
    }
    Ok(())
}

/// Flushes buffered verbose stdout, then writes buffered diagnostics on `Done`.
pub(crate) fn flush_buffers(ctx: &mut CmdCtx<'_>, buffers: &KVec<support::Input>, written: &mut u64) -> Result<CmdPoll, Fail> {
    let Some(out) = buffers.get(0) else { return Ok(CmdPoll::Done(0)); };
    let poll = support::flush_chunks(ctx, &out.data, written)?;
    if matches!(poll, CmdPoll::Done(_)) {
        if let Some(errs) = buffers.get(1) { emit_errs(ctx, &errs.data)?; }
    }
    Ok(poll)
}

/// Field layout mirrors `support::Inputs` (plus the trailing flags byte) so this frame
/// shares its drop glue instead of adding a new one (size rule R10).
#[allow(dead_code)]
struct Mkdir {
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
                                if self.flags & 2 != 0 {
                                    let oi = self.ops.get(self.idx).copied().unwrap_or(0);
                                    if let (Some(w), Some(buf)) = (self.operands.get(oi), self.buffers.get_mut(0)) {
                                        buf.data.try_append(b"mkdir: created directory '")?;
                                        buf.data.try_append(w.as_slice())?;
                                        buf.data.try_append(b"'\n")?;
                                    }
                                }
                            }
                            Err(code) => {
                                if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
                                let oi = self.ops.get(self.idx).copied().unwrap_or(0);
                                let w = self.operands.get(oi).map_or(b"".as_slice(), KBytes::as_slice);
                                let line = diag_line(self.cmd, b"cannot create directory", w, code, ctx.live_budget())?;
                                if let Some(buf) = self.buffers.get_mut(1) { buf.data.try_append(line.as_slice())?; }
                                self.failed = true;
                            }
                        }
                        self.idx = self.idx.saturating_add(1);
                    }
                }
                continue;
            }
            if self.idx >= self.ops.len() {
                return match flush_buffers(ctx, &self.buffers, &mut self.aggregate)? {
                    CmdPoll::Done(_) => Ok(CmdPoll::Done(i32::from(self.failed))),
                    other => Ok(other),
                };
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let oi = self.ops.get(self.idx).copied().unwrap_or(0);
            let w = self.operands.get(oi).map_or(b"".as_slice(), KBytes::as_slice);
            self.in_flight = Some(VfsAccess::mkdir(ctx, w, self.flags & 1 != 0, None)?);
        }
    }
}
