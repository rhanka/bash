use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "rm", kind: CommandKind::Standard, flags: &["-r", "-f", "-v"], start }];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Load, Stat, Remove }

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget();
    let (mut recursive, mut force, mut verbose, mut seen_dd) = (false, false, false, false);
    let mut ops = KVec::<usize>::new_in(budget);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if seen_dd { ops.try_push(i)?; i = i.saturating_add(1); continue; }
        if w == b"--" { seen_dd = true; }
        else if w == b"-r" || w == b"-R" || w == b"--recursive" { recursive = true; }
        else if w == b"-f" || w == b"--force" { force = true; }
        else if w == b"-v" || w == b"--verbose" { verbose = true; }
        else if w.starts_with(b"--") { return support::unknown_option(ctx, "rm", w); }
        else if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'r' | b'R' => recursive = true,
                    b'f' => force = true,
                    b'v' => verbose = true,
                    _ => return support::invalid_bundle_opt(ctx, "rm", w.get(p..).unwrap_or(b"")),
                }
                p = p.saturating_add(1);
            }
        } else { ops.try_push(i)?; }
        i = i.saturating_add(1);
    }
    if ops.is_empty() {
        if force { return Ok(CmdPoll::Done(0)); }
        return support::usage_error(ctx, "rm", b"missing operand", 1);
    }
    let mut frame = Rm { args, ops, idx: 0, recursive, force, verbose, phase: Phase::Load, in_flight: None, failed: false, cur: KBytes::new_in(budget), out: KBytes::new_in(budget), out_pos: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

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
struct Rm {
    args: KVec<KBytes>,
    ops: KVec<usize>,
    idx: usize,
    recursive: bool,
    force: bool,
    verbose: bool,
    phase: Phase,
    in_flight: Option<VfsAccess>,
    failed: bool,
    cur: KBytes,
    out: KBytes,
    out_pos: usize,
}
impl Rm {
    fn advance(&mut self) {
        self.idx = self.idx.saturating_add(1);
        self.phase = Phase::Load;
    }
    fn fail_diag(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Fail> {
        if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
        fs_err::diag(ctx, "rm", "remove", &self.cur, code)?;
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
                        match (self.phase, reply) {
                            (Phase::Stat, Ok(VfsReply::Info(st))) => {
                                if st.kind == Kind::Dir && !self.recursive {
                                    self.fail_diag(ctx, Code::IsDirectory)?;
                                    self.advance();
                                } else { self.phase = Phase::Remove; }
                            }
                            (Phase::Stat, Err(Code::NotFound)) if self.force => self.advance(),
                            (Phase::Stat, Err(code)) => { self.fail_diag(ctx, code)?; self.advance(); }
                            (Phase::Remove, Ok(_)) => {
                                if self.verbose {
                                    self.out.try_extend_from_slice(b"removed '")?;
                                    self.out.try_extend_from_slice(&self.cur)?;
                                    self.out.try_extend_from_slice(b"'\n")?;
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
            if self.idx >= self.ops.len() { return flush_out(ctx, &self.out, &mut self.out_pos, self.failed); }
            if self.phase == Phase::Load {
                let oi = self.ops.get(self.idx).copied().unwrap_or(0);
                self.cur.clear();
                if let Some(a) = self.args.get(oi) { self.cur.try_extend_from_slice(a.as_slice())?; }
                self.phase = Phase::Stat;
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            self.in_flight = Some(match self.phase {
                Phase::Remove => VfsAccess::remove(ctx, &self.cur, self.recursive, self.force)?,
                _ => VfsAccess::stat(ctx, &self.cur, false)?,
            });
        }
    }
}
