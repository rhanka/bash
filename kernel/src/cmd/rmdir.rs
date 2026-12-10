use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "rmdir", kind: CommandKind::Standard, flags: &["-p", "-v"], start }];

const HELP: &str = "Usage: rmdir [-pv] DIRECTORY...\nRemove empty directories.\n\nOptions:\n  -p, --parents   Remove DIRECTORY and its ancestors\n  -v, --verbose   Output a diagnostic for every directory processed\n";
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Load, Stat, Remove }

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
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
        else if w.starts_with(b"--") { return support::unknown_option(ctx, "rmdir", w); }
        else if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'p' => parents = true,
                    b'v' => verbose = true,
                    _ => return support::invalid_bundle_opt(ctx, "rmdir", w.get(p..).unwrap_or(b"")),
                }
                p = p.saturating_add(1);
            }
        } else { ops.try_push(i)?; }
        i = i.saturating_add(1);
    }
    if ops.is_empty() { return support::usage_error(ctx, "rmdir", b"missing operand", 1); }
    let mut frame = Rmdir { args, ops, idx: 0, parents, verbose, phase: Phase::Load, in_flight: None, failed: false, cur: KBytes::new_in(budget), out: KBytes::new_in(budget), out_pos: 0 };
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
struct Rmdir {
    args: KVec<KBytes>,
    ops: KVec<usize>,
    idx: usize,
    parents: bool,
    verbose: bool,
    phase: Phase,
    in_flight: Option<VfsAccess>,
    failed: bool,
    cur: KBytes,
    out: KBytes,
    out_pos: usize,
}

impl Rmdir {
    fn advance(&mut self) {
        self.idx = self.idx.saturating_add(1);
        self.phase = Phase::Load;
    }

    fn fail_diag(&mut self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<(), Fail> {
        if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
        support::write_stderr_parts(ctx, &[b"rmdir: failed to remove '", &self.cur, b"': ", fs_err::reason(code).as_bytes(), b"\n"])?;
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
                        match (self.phase, reply) {
                            (Phase::Stat, Ok(VfsReply::Info(st))) => {
                                if st.kind == Kind::Dir { self.phase = Phase::Remove; }
                                else { self.fail_diag(ctx, Code::NotDirectory)?; self.advance(); }
                            }
                            (Phase::Stat, Err(code)) => { self.fail_diag(ctx, code)?; self.advance(); }
                            (Phase::Remove, Ok(_)) => {
                                if self.verbose {
                                    self.out.try_extend_from_slice(b"rmdir: removing directory, '")?;
                                    self.out.try_extend_from_slice(&self.cur)?;
                                    self.out.try_extend_from_slice(b"'\n")?;
                                }
                                match parent_end(&self.cur) {
                                    Some(end) if self.parents => {
                                        self.cur.truncate(end);
                                        self.phase = Phase::Stat;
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
                Phase::Remove => VfsAccess::remove(ctx, &self.cur, false, false)?,
                _ => VfsAccess::stat(ctx, &self.cur, false)?,
            });
        }
    }
}
