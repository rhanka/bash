use super::cmd_mkdir::{Phase, Task};
use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fs::{Code, Kind, Stat};
use crate::mem::{Budget, MemError};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "chmod", kind: CommandKind::Standard, flags: &["-R", "-v"], start }];

const HELP: &str = "chmod - change file mode bits\n\nUsage: chmod [OPTIONS] MODE FILE...\n\nOptions:\n  -R      change files recursively\n  -v      output a diagnostic for every file processed\n      --help display this help and exit\n";

/// Frame stages, carried in the probe phase payload and in the second state task:
/// 0 load the next operand, 1 stat the recursive root, 2 walk it at the depth
/// limit, 5 walk it again past the depth limit (the depth probe of section
/// 5.32 row 12), 3 fresh stat of one symbolic target, 4 chmod one target.
const S_LOAD: u32 = 0;
const S_ROOT: u32 = 1;
const S_WALK: u32 = 2;
const S_STAT: u32 = 3;
const S_CHMOD: u32 = 4;
const S_PROBE: u32 = 5;

fn parse_clause(seg: &[u8]) -> Option<(u8, u8, u8)> {
    let (mut p, mut who) = (0usize, 0u8);
    while let Some(&b) = seg.get(p) {
        match b {
            b'u' => who |= 1,
            b'g' => who |= 2,
            b'o' => who |= 4,
            b'a' => who |= 7,
            _ => break,
        }
        p = p.saturating_add(1);
    }
    let op = *seg.get(p)?;
    if op != b'+' && op != b'-' && op != b'=' { return None; }
    p = p.saturating_add(1);
    if who == 0 { who = 7; }
    let mut perm = 0u8;
    while let Some(&b) = seg.get(p) {
        match b {
            b'r' => perm |= 1,
            b'w' => perm |= 2,
            b'x' => perm |= 4,
            b'X' => perm |= 8,
            b's' => perm |= 16,
            b't' => perm |= 32,
            _ => return None,
        }
        p = p.saturating_add(1);
    }
    Some((who, op, perm))
}

/// Parses a MODE word (spec section 5.24): `(1, value)` octal, `(2, 0)` symbolic with the
/// clauses packed as `(who, op, perm)` triples in `out`, `(0, 0)` invalid.
fn parse_packed(w: &[u8], budget: &Budget, out: &mut KVec<u8>) -> Result<(u8, u32), MemError> {
    if !w.is_empty() && w.iter().all(|b| b.is_ascii_digit()) {
        if w.iter().any(|&b| (b'8'..=b'9').contains(&b)) { return Ok((0, 0)); }
        let mut v: u64 = 0;
        for &b in w {
            v = v * 8 + u64::from(b - b'0');
            if v > u64::from(u32::MAX) { return Ok((0, 0)); }
        }
        return Ok((1, v as u32));
    }
    let mut i = 0usize;
    loop {
        let start = i;
        while matches!(w.get(i), Some(&b) if b != b',') { i = i.saturating_add(1); }
        let seg = match w.get(start..i) { Some(s) => s, None => return Ok((0, 0)) };
        if seg.is_empty() { return Ok((0, 0)); }
        let (who, op, perm) = match parse_clause(seg) { Some(c) => c, None => return Ok((0, 0)) };
        out.try_push(who)?;
        out.try_push(op)?;
        out.try_push(perm)?;
        if i >= w.len() { break; }
        i = i.saturating_add(1);
    }
    Ok((2, 0))
}

fn apply_packed(packed: &[u8], cur: u32, is_dir: bool) -> u32 {
    let mut mode = cur;
    let mut i = 0usize;
    while let Some(&who) = packed.get(i) {
        let op = packed.get(i.saturating_add(1)).copied().unwrap_or(b'+');
        let perm = packed.get(i.saturating_add(2)).copied().unwrap_or(0);
        let x_ok = is_dir || mode & 0o111 != 0;
        let mut bits = 0u32;
        if perm & 1 != 0 { bits |= 4; }
        if perm & 2 != 0 { bits |= 2; }
        if perm & 4 != 0 || (perm & 8 != 0 && x_ok) { bits |= 1; }
        for (class, shift) in [(1u8, 6u32), (2, 3), (4, 0)] {
            if who & class == 0 { continue; }
            match op {
                b'+' => mode |= bits << shift,
                b'-' => mode &= !(bits << shift),
                _ => mode = (mode & !(7 << shift)) | (bits << shift),
            }
        }
        let mut sb = 0u32;
        if perm & 16 != 0 {
            if who & 1 != 0 { sb |= 0o4000; }
            if who & 2 != 0 { sb |= 0o2000; }
        }
        if perm & 32 != 0 { sb |= 0o1000; }
        match op {
            b'-' => mode &= !sb,
            // `=` replaces the special bits it governs (oracle case 24): setuid
            // follows `s` for `u`, setgid follows `s` for `g`, sticky follows
            // `t` for `o`; ungoverned bits keep their current value.
            b'=' => {
                let mut clear = 0u32;
                if who & 1 != 0 { clear |= 0o4000; }
                if who & 2 != 0 { clear |= 0o2000; }
                if who & 4 != 0 { clear |= 0o1000; }
                mode = (mode & !clear) | sb;
            }
            _ => mode |= sb,
        }
        i = i.saturating_add(3);
    }
    mode
}

fn mode_error(ctx: &mut CmdCtx<'_>, word: &[u8]) -> Result<CmdPoll, Fail> {
    support::write_stderr_parts(ctx, &[b"chmod: invalid mode: '", word, b"'\n"])?;
    Ok(CmdPoll::Done(1))
}

/// Buffers one `cannot access` diagnostic for emission after stdout; `NoSpace` is a `Fail`.
fn diag(ctx: &CmdCtx<'_>, tail: &mut KVec<KBytes>, path: &[u8], code: Code) -> Result<(), Fail> {
    if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
    let line = super::cmd_mkdir::diag_line("chmod", b"cannot access", path, code, ctx.live_budget())?;
    tail.try_push(line)?;
    Ok(())
}

fn limit_u32(ctx: &CmdCtx<'_>, name: &str, fallback: u32) -> u32 {
    let lim = ctx.limits();
    crate::limits::index_of(name).and_then(|i| lim.vals.get(i)).map_or(fallback, |&v| v.min(u64::from(u32::MAX)) as u32)
}

fn push_octal(out: &mut KBytes, mode: u32) -> Result<(), MemError> {
    let mut buf = [0u8; 12];
    let (mut n, mut i) = (mode, buf.len());
    loop {
        i = i.saturating_sub(1);
        if let Some(slot) = buf.get_mut(i) { *slot = b'0' + (n & 7) as u8; }
        n >>= 3;
        if n == 0 { break; }
    }
    let digits = buf.get(i..).unwrap_or(b"0");
    for _ in digits.len()..4 { out.try_push(b'0')?; }
    out.try_extend_from_slice(digits)
}

fn verbose_line(ctx: &CmdCtx<'_>, path: &[u8], mode: u32) -> Result<KBytes, MemError> {
    let mut line = KBytes::new_in(ctx.live_budget());
    line.try_extend_from_slice(b"mode of '")?;
    line.try_extend_from_slice(path)?;
    line.try_extend_from_slice(b"' changed to ")?;
    push_octal(&mut line, mode)?;
    line.try_push(b'\n')?;
    Ok(line)
}

fn owned(slice: &[u8], ctx: &CmdCtx<'_>) -> Result<KBytes, MemError> {
    crate::util::bytes_in(slice, ctx.live_budget())
}

/// Same layout as `cmd_mkdir::Mkdir` (mirrors the `test` builtin's frame, rule R10):
/// `args` holds the packed clauses, the operands as typed, the current walk pack
/// (descendant keys joined by NUL bytes — walk keys never contain one) and the buffered
/// tail lines; `tasks` holds one marker per operand plus two state slots
/// (`Eval(pending, octal)` and `Eval(stage, aux))`, where `aux` is the base-walk
/// entry count while the depth probe runs and the walk-pack cursor afterwards;
/// `vals` holds the flags
/// `[recursive, verbose, symbolic, root_done, op_failed, root_base]` plus one outcome
/// bool per settled operand; `probe` the in-flight access, its phase payload the stage.
/// `root_base` marks a symbolic `-R` root whose pending mode was computed from the
/// followed root stat (section 5.24: no mutation intervenes before its chmod).
struct Chmod {
    args: KVec<KBytes>,
    tasks: KVec<Task>,
    vals: KVec<bool>,
    probe: Option<(Phase, VfsAccess)>,
}

impl Chmod {
    fn nops(&self) -> usize { self.tasks.len().saturating_sub(2) }
    fn flag(&self, i: usize) -> bool { self.vals.get(i).copied().unwrap_or(false) }
    fn put_flag(&mut self, i: usize, v: bool) {
        if let Some(slot) = self.vals.as_mut_slice().get_mut(i) { *slot = v; }
    }
    fn settled(&self) -> usize { self.vals.len().saturating_sub(6) }
    fn state(&self, slot: usize) -> (usize, usize) {
        match self.tasks.get(self.nops().saturating_add(slot)) {
            Some(Task::Eval(a, b)) => (*a, *b),
            _ => (0, 0),
        }
    }
    fn put_state(&mut self, slot: usize, a: usize, b: usize) {
        let idx = self.nops().saturating_add(slot);
        if let Some(s) = self.tasks.as_mut_slice().get_mut(idx) { *s = Task::Eval(a, b); }
    }
    fn stage(&self) -> u32 { self.state(1).0 as u32 }
    fn clauses(&self) -> &[u8] { self.args.get(0).map_or(b"", KBytes::as_slice) }
    fn operand(&self, i: usize) -> &[u8] { self.args.get(i.saturating_add(1)).map_or(b"", KBytes::as_slice) }
    fn pack(&self) -> &[u8] { self.args.get(self.nops().saturating_add(1)).map_or(b"", KBytes::as_slice) }
    fn set_pack(&mut self, bytes: KBytes) {
        let idx = self.nops().saturating_add(1);
        if let Some(s) = self.args.as_mut_slice().get_mut(idx) { *s = bytes; }
    }
    fn target(&self) -> &[u8] {
        if self.flag(3) {
            let p = self.pack();
            let cur = self.state(1).1.min(p.len());
            let rest = p.get(cur..).unwrap_or(b"");
            let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
            rest.get(..end).unwrap_or(b"")
        } else {
            self.operand(self.settled())
        }
    }
    fn enter_target(&mut self) {
        let aux = self.state(1).1;
        if self.flag(2) && !self.flag(5) {
            self.put_state(1, S_STAT as usize, aux);
        } else if self.flag(2) {
            self.put_state(1, S_CHMOD as usize, aux);
        } else {
            let (_, oct) = self.state(0);
            self.put_state(0, oct, oct);
            self.put_state(1, S_CHMOD as usize, aux);
        }
    }
    fn settle(&mut self) -> Result<(), Fail> {
        let failed = self.flag(4);
        self.vals.try_push(failed)?;
        self.put_flag(4, false);
        self.put_state(1, S_LOAD as usize, 0);
        Ok(())
    }
    fn advance(&mut self, _ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        if self.flag(3) {
            let next = {
                let p = self.pack();
                let cur = self.state(1).1.min(p.len());
                p.get(cur..).unwrap_or(b"").iter().position(|&b| b == 0).map_or(p.len(), |e| cur.saturating_add(e).saturating_add(1))
            };
            self.put_state(1, self.stage() as usize, next);
        } else {
            self.put_flag(3, true);
            self.put_flag(5, false);
            self.put_state(1, self.stage() as usize, 0);
        }
        if self.flag(3) && self.state(1).1 < self.pack().len() {
            self.enter_target();
        } else {
            self.settle()?;
        }
        Ok(())
    }

    /// Cold arms of `resume` for a loaded walk listing (`S_WALK` packs the
    /// entry keys and enters the first target or starts the depth probe;
    /// `S_PROBE` enforces the depth limit, then enters the first target).
    #[inline(never)]
    fn entries_reply(&mut self, ctx: &mut CmdCtx<'_>, stage: u32, entries: KVec<(KBytes, Stat)>) -> Result<(), Fail> {
        if stage == S_WALK {
            let mut pack = KBytes::new_in(ctx.live_budget());
            for e in entries.iter() {
                pack.try_extend_from_slice(e.0.as_slice())?;
                pack.try_push(0)?;
            }
            let base_len = entries.len();
            self.set_pack(pack);
            if limit_u32(ctx, "maxTraversalDepth", u32::MAX) == u32::MAX {
                ctx.charge_work(base_len as u64)?;
                self.enter_target();
            } else {
                self.put_state(1, S_PROBE as usize, base_len);
            }
        } else {
            if entries.len() > self.state(1).1 {
                let ix = crate::limits::index_of("maxTraversalDepth").unwrap_or(0);
                return Err(MemError::Limit(crate::limits::id_of_index(ix)).into());
            }
            ctx.charge_work(self.state(1).1 as u64)?;
            self.enter_target();
        }
        Ok(())
    }
}

impl CmdFrame for Chmod {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some((phase, mut vfs)) = self.probe.take() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => { self.probe = Some((phase, vfs)); return Ok(p); }
                    VfsPoll::Ready(reply) => {
                        match (phase, reply) {
                            (Phase::Load(S_ROOT), Ok(VfsReply::Info(st))) => {
                                if self.flag(0) && st.kind == Kind::Dir {
                                    if self.flag(2) {
                                        let pending = apply_packed(self.clauses(), st.mode, true);
                                        let (_, oct) = self.state(0);
                                        self.put_state(0, pending as usize, oct);
                                        self.put_flag(5, true);
                                    }
                                    self.put_state(1, S_WALK as usize, 0);
                                } else {
                                    self.enter_target();
                                }
                            }
                            (Phase::Load(S_ROOT), Err(code)) => {
                                let p = owned(self.operand(self.settled()), ctx)?;
                                self.put_flag(4, true);
                                diag(ctx, &mut self.args, &p, code)?;
                                self.settle()?;
                            }
                            (Phase::Load(S_WALK), Ok(VfsReply::EntriesPlus(entries))) => self.entries_reply(ctx, S_WALK, entries)?,
                            (Phase::Load(S_PROBE), Ok(VfsReply::EntriesPlus(entries))) => self.entries_reply(ctx, S_PROBE, entries)?,
                            (Phase::Load(S_WALK) | Phase::Load(S_PROBE), Err(Code::TooLarge)) => {
                                let ix = crate::limits::index_of("maxTraversalEntries").unwrap_or(0);
                                return Err(MemError::Limit(crate::limits::id_of_index(ix)).into());
                            }
                            (Phase::Load(S_WALK) | Phase::Load(S_PROBE), Err(code)) => {
                                let p = owned(self.operand(self.settled()), ctx)?;
                                self.put_flag(4, true);
                                diag(ctx, &mut self.args, &p, code)?;
                                self.settle()?;
                            }
                            (Phase::Load(S_STAT), Ok(VfsReply::Info(st))) => {
                                let pending = apply_packed(self.clauses(), st.mode, st.kind == Kind::Dir);
                                let (_, oct) = self.state(0);
                                self.put_state(0, pending as usize, oct);
                                self.put_state(1, S_CHMOD as usize, self.state(1).1);
                            }
                            (Phase::Load(S_STAT), Err(code)) => {
                                let p = owned(self.target(), ctx)?;
                                self.put_flag(4, true);
                                diag(ctx, &mut self.args, &p, code)?;
                                self.advance(ctx)?;
                            }
                            (Phase::Load(S_CHMOD), Ok(_)) => {
                                if self.flag(1) {
                                    let pending = self.state(0).0 as u32;
                                    let line = verbose_line(ctx, self.target(), pending)?;
                                    self.args.try_push(line)?;
                                }
                                self.advance(ctx)?;
                            }
                            (Phase::Load(S_CHMOD), Err(code)) => {
                                let p = owned(self.target(), ctx)?;
                                self.put_flag(4, true);
                                diag(ctx, &mut self.args, &p, code)?;
                                self.advance(ctx)?;
                            }
                            _ => self.advance(ctx)?,
                        }
                    }
                }
                continue;
            }
            if self.stage() == S_LOAD {
                if self.settled() >= self.nops() {
                    let failed = self.vals.iter().skip(6).any(|b| *b);
                    let start = self.nops().saturating_add(2);
                    if let Some(tail) = self.args.get(start..) { super::cmd_mkdir::flush_tail(ctx, tail, b"mode of '")?; }
                    return Ok(CmdPoll::Done(i32::from(failed)));
                }
                let empty = KBytes::new_in(ctx.live_budget());
                self.set_pack(empty);
                self.put_flag(3, false);
                self.put_flag(5, false);
                if self.flag(0) { self.put_state(1, S_ROOT as usize, 0); } else { self.enter_target(); }
                continue;
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let stage = self.stage();
            let pending = self.state(0).0 as u32;
            let access = match stage {
                S_ROOT => VfsAccess::stat(ctx, self.operand(self.settled()), true)?,
                S_WALK => VfsAccess::walk(ctx, self.operand(self.settled()), limit_u32(ctx, "maxTraversalDepth", u32::MAX), limit_u32(ctx, "maxTraversalEntries", u32::MAX))?,
                S_PROBE => VfsAccess::walk(ctx, self.operand(self.settled()), limit_u32(ctx, "maxTraversalDepth", u32::MAX).saturating_add(1), limit_u32(ctx, "maxTraversalEntries", u32::MAX))?,
                S_STAT => VfsAccess::stat(ctx, self.target(), true)?,
                _ => VfsAccess::chmod(ctx, self.target(), pending)?,
            };
            self.probe = Some((Phase::Load(stage), access));
        }
    }
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget();
    let (mut recursive, mut verbose, mut seen_dd) = (false, false, false);
    let mut mode_i: Option<usize> = None;
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if seen_dd { mode_i = Some(i); break; }
        if w == b"--" { seen_dd = true; i = i.saturating_add(1); continue; }
        if w == b"-R" || w == b"--recursive" { recursive = true; i = i.saturating_add(1); continue; }
        if w == b"-v" || w == b"--verbose" { verbose = true; i = i.saturating_add(1); continue; }
        if w.starts_with(b"--") { return support::unknown_option(ctx, "chmod", w); }
        if w.len() > 1 && w.starts_with(b"-") && w.get(1..).is_some_and(|r| r.iter().all(|&b| b == b'R' || b == b'v')) {
            for &b in w.get(1..).unwrap_or(b"") {
                if b == b'R' { recursive = true; } else { verbose = true; }
            }
            i = i.saturating_add(1);
            continue;
        }
        mode_i = Some(i);
        break;
    }
    let mi = match mode_i {
        Some(v) => v,
        None => return support::usage_error(ctx, "chmod", b"missing operand", 1),
    };
    let mode_word: &[u8] = args.get(mi).map_or(b"", KBytes::as_slice);
    let mut packed = KVec::<u8>::new_in(budget);
    let (code, oct) = parse_packed(mode_word, budget, &mut packed)?;
    let symbolic = match code {
        1 => false,
        2 => true,
        _ => return mode_error(ctx, mode_word),
    };
    if mi.saturating_add(1) >= args.len() { return support::usage_error(ctx, "chmod", b"missing operand", 1); }
    let mut new_args = KVec::<KBytes>::new_in(budget);
    new_args.try_push(packed)?;
    let mut tasks = KVec::<Task>::new_in(budget);
    let mut j = mi.saturating_add(1);
    while j < args.len() {
        if let Some(w) = args.get(j) { let o = crate::util::bytes_in(w.as_slice(), budget)?; new_args.try_push(o)?; tasks.try_push(Task::Not)?; }
        j = j.saturating_add(1);
    }
    let empty_pack = KBytes::new_in(budget);
    new_args.try_push(empty_pack)?;
    tasks.try_push(Task::Eval(oct as usize, oct as usize))?;
    tasks.try_push(Task::Eval(S_LOAD as usize, 0))?;
    let mut vals = KVec::<bool>::new_in(budget);
    for f in [recursive, verbose, symbolic, false, false, false] { vals.try_push(f)?; }
    let mut frame = Chmod { args: new_args, tasks, vals, probe: None };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}
