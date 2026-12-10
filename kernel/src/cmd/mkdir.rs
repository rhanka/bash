use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "mkdir", kind: CommandKind::Standard, flags: &["-p", "-v"], start }];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget();
    let (mut parents, mut verbose, mut seen_dd) = (false, false, false);
    let mut ops = KVec::<usize>::new_in(budget);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if seen_dd { ops.try_push(i)?; i = i.saturating_add(1); continue; }
        if w == b"--" { seen_dd = true; }
        else if w == b"-p" || w == b"--parents" { parents = true; }
        else if w == b"-v" || w == b"--verbose" { verbose = true; }
        else if w.starts_with(b"--") { return support::unknown_option(ctx, "mkdir", w); }
        else if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'p' => parents = true,
                    b'v' => verbose = true,
                    _ => return support::invalid_bundle_opt(ctx, "mkdir", w.get(p..).unwrap_or(b"")),
                }
                p = p.saturating_add(1);
            }
        } else { ops.try_push(i)?; }
        i = i.saturating_add(1);
    }
    if ops.is_empty() { return support::usage_error(ctx, "mkdir", b"missing operand", 1); }
    let mut frame = Mkdir { args, ops, idx: 0, parents, verbose, in_flight: None, failed: false, cur: KBytes::new_in(budget), out: KBytes::new_in(budget), out_pos: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

/// Flushes the buffered verbose lines to stdout; `Done(status)` when the buffer is empty.
fn flush_out(ctx: &mut CmdCtx<'_>, out: &KBytes, pos: &mut usize, failed: bool) -> Result<CmdPoll, Fail> {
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
                                fs_err::diag(ctx, "mkdir", "create directory", &self.cur, code)?;
                                self.failed = true;
                            }
                        }
                        self.idx = self.idx.saturating_add(1);
                    }
                }
                continue;
            }
            if self.idx >= self.ops.len() { return flush_out(ctx, &self.out, &mut self.out_pos, self.failed); }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let oi = self.ops.get(self.idx).copied().unwrap_or(0);
            self.cur.clear();
            if let Some(a) = self.args.get(oi) { self.cur.try_extend_from_slice(a.as_slice())?; }
            self.in_flight = Some(VfsAccess::mkdir(ctx, &self.cur, self.parents, None)?);
        }
    }
}
