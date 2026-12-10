use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fs::Code;
pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "touch", kind: CommandKind::Standard, flags: &["-a", "-c", "-d", "-m"], start }];
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Load, RefStat, Stat, Utimes, Write }
#[derive(Clone, Copy)]
enum TimeSel { Date(usize, usize), Stamp(usize, usize), Ref(usize, usize) }
fn requires_arg(ctx: &mut CmdCtx<'_>, letter: u8) -> Result<CmdPoll, Fail> {
    let text: &[u8] = match letter {
        b'd' => b"option requires an argument -- 'd'",
        b't' => b"option requires an argument -- 't'",
        _ => b"option requires an argument -- 'r'",
    };
    support::usage_error(ctx, "touch", text, 1)
}
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget();
    let (mut a_flag, mut m_flag, mut nocreate, mut seen_dd) = (false, false, false, false);
    let mut sel: Option<TimeSel> = None;
    let mut ops = KVec::<usize>::new_in(budget);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if seen_dd { ops.try_push(i)?; i = i.saturating_add(1); continue; }
        if w == b"--" { seen_dd = true; i = i.saturating_add(1); continue; }
        if w.starts_with(b"--") {
            if w == b"--no-create" { nocreate = true; }
            else if w == b"--date" {
                if i.saturating_add(1) >= args.len() { return requires_arg(ctx, b'd'); }
                i = i.saturating_add(1);
                sel = Some(TimeSel::Date(i, 0));
            } else if w.starts_with(b"--date=") { sel = Some(TimeSel::Date(i, 7)); }
            else { return support::unknown_option(ctx, "touch", w); }
            i = i.saturating_add(1);
            continue;
        }
        if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'a' => a_flag = true,
                    b'm' => m_flag = true,
                    b'c' => nocreate = true,
                    b'd' | b't' | b'r' => {
                        let loc = if p.saturating_add(1) < w.len() { (i, p.saturating_add(1)) }
                            else if i.saturating_add(1) < args.len() { i = i.saturating_add(1); (i, 0) }
                            else { return requires_arg(ctx, b); };
                        sel = Some(match b {
                            b'd' => TimeSel::Date(loc.0, loc.1),
                            b't' => TimeSel::Stamp(loc.0, loc.1),
                            _ => TimeSel::Ref(loc.0, loc.1),
                        });
                        break;
                    }
                    _ => return support::invalid_bundle_opt(ctx, "touch", w.get(p..).unwrap_or(b"")),
                }
                p = p.saturating_add(1);
            }
            i = i.saturating_add(1);
            continue;
        }
        ops.try_push(i)?;
        i = i.saturating_add(1);
    }
    if ops.is_empty() { return support::usage_error(ctx, "touch", b"missing operand", 1); }
    let now_ms = i64::try_from(ctx.fiber.shell.virt_ms.get()).unwrap_or(i64::MAX);
    let t = now_ms;
    let phase = Phase::Load;
    let cur = KBytes::new_in(budget);
    let _ = sel;
    let neither = !a_flag && !m_flag;
    let mut frame = Touch { args, ops, idx: 0, phase, in_flight: None, failed: false, cur, t, change_a: a_flag || neither, change_m: m_flag || neither, nocreate, atime: 0, mtime: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}
struct Touch {
    args: KVec<KBytes>,
    ops: KVec<usize>,
    idx: usize,
    phase: Phase,
    in_flight: Option<VfsAccess>,
    failed: bool,
    cur: KBytes,
    t: i64,
    change_a: bool,
    change_m: bool,
    nocreate: bool,
    atime: i64,
    mtime: i64,
}
impl Touch {
    fn advance(&mut self) {
        self.idx = self.idx.saturating_add(1);
        self.phase = Phase::Load;
    }
    fn fail_diag(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Fail> {
        if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
        fs_err::diag(ctx, "touch", "touch", &self.cur, code)?;
        self.failed = true;
        Ok(())
    }
}
impl CmdFrame for Touch {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some(vfs) = self.in_flight.as_mut() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(p),
                    VfsPoll::Ready(reply) => {
                        self.in_flight = None;
                        match (self.phase, reply) {
                            (Phase::Stat, Ok(VfsReply::Info(_))) => self.advance(),
                            (Phase::Stat, Err(Code::NotFound)) => {
                                if self.nocreate { self.advance(); } else { self.phase = Phase::Write; }
                            }
                            (Phase::Stat, Err(code)) => { self.fail_diag(ctx, code)?; self.advance(); }
                            (Phase::Utimes | Phase::Write, Ok(_)) => self.advance(),
                            (Phase::Utimes | Phase::Write, Err(code)) => { self.fail_diag(ctx, code)?; self.advance(); }
                            _ => self.advance(),
                        }
                    }
                }
                continue;
            }
            if self.idx >= self.ops.len() { return Ok(CmdPoll::Done(i32::from(self.failed))); }
            if self.phase == Phase::Load {
                let oi = self.ops.get(self.idx).copied().unwrap_or(0);
                self.cur.clear();
                if let Some(a) = self.args.get(oi) { self.cur.try_extend_from_slice(a.as_slice())?; }
                self.phase = Phase::Stat;
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            self.in_flight = Some(match self.phase {
                Phase::Utimes => VfsAccess::utimes(ctx, &self.cur, self.atime, self.mtime)?,
                Phase::Write => VfsAccess::write_all(ctx, &self.cur, b"", false, true, None, Some(self.t))?,
                _ => VfsAccess::stat(ctx, &self.cur, true)?,
            });
        }
    }
}
