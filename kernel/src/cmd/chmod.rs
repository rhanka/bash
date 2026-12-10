use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};
use crate::mem::{Budget, MemError};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "chmod", kind: CommandKind::Standard, flags: &["-R", "-v"], start }];

const HELP: &str = "chmod - change file mode bits\n\nUsage: chmod [OPTIONS] MODE FILE...\n\nOptions:\n  -R      change files recursively\n  -v      output a diagnostic for every file processed\n      --help display this help and exit\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Load, StatOp, RealPath, Walk, Act, StatOne, ChmodOne }

#[derive(Clone, Copy)]
struct Clause { who: u8, op: u8, perm: u8 }

enum Parsed { Oct(u32), Sym(KVec<Clause>) }

struct Target { path: KBytes, disp: KBytes, mode: Option<u32>, dir: bool }

fn parse_clause(seg: &[u8]) -> Option<Clause> {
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
    Some(Clause { who, op, perm })
}

fn parse_mode(w: &[u8], budget: &Budget) -> Result<Option<Parsed>, MemError> {
    if !w.is_empty() && w.iter().all(|b| b.is_ascii_digit()) {
        if w.iter().any(|&b| (b'8'..=b'9').contains(&b)) { return Ok(None); }
        let mut v: u64 = 0;
        for &b in w {
            v = v * 8 + u64::from(b - b'0');
            if v > u64::from(u32::MAX) { return Ok(None); }
        }
        return Ok(Some(Parsed::Oct(v as u32)));
    }
    let mut clauses = KVec::<Clause>::new_in(budget);
    let mut i = 0usize;
    loop {
        let start = i;
        while matches!(w.get(i), Some(&b) if b != b',') { i = i.saturating_add(1); }
        let seg = match w.get(start..i) { Some(s) => s, None => return Ok(None) };
        if seg.is_empty() { return Ok(None); }
        match parse_clause(seg) {
            Some(c) => clauses.try_push(c)?,
            None => return Ok(None),
        }
        if i >= w.len() { break; }
        i = i.saturating_add(1);
    }
    Ok(Some(Parsed::Sym(clauses)))
}

fn apply_sym(clauses: &[Clause], cur: u32, is_dir: bool) -> u32 {
    let mut mode = cur;
    for c in clauses {
        let x_ok = is_dir || mode & 0o111 != 0;
        let mut bits = 0u32;
        if c.perm & 1 != 0 { bits |= 4; }
        if c.perm & 2 != 0 { bits |= 2; }
        if c.perm & 4 != 0 || (c.perm & 8 != 0 && x_ok) { bits |= 1; }
        for (class, shift) in [(1u8, 6u32), (2, 3), (4, 0)] {
            if c.who & class == 0 { continue; }
            match c.op {
                b'+' => mode |= bits << shift,
                b'-' => mode &= !(bits << shift),
                _ => mode = (mode & !(7 << shift)) | (bits << shift),
            }
        }
        let mut sb = 0u32;
        if c.perm & 16 != 0 {
            if c.who & 1 != 0 { sb |= 0o4000; }
            if c.who & 2 != 0 { sb |= 0o2000; }
        }
        if c.perm & 32 != 0 { sb |= 0o1000; }
        match c.op {
            b'-' => mode &= !sb,
            _ => mode |= sb,
        }
    }
    mode
}

fn mode_error(ctx: &mut CmdCtx<'_>, pre: &[u8], word: &[u8]) -> Result<CmdPoll, Fail> {
    let mut m = KBytes::new_in(ctx.live_budget());
    m.try_extend_from_slice(pre)?;
    m.try_extend_from_slice(word)?;
    m.try_push(b'\'')?;
    support::usage_error(ctx, "chmod", &m, 1)
}

fn limit_u32(ctx: &CmdCtx<'_>, name: &str, fallback: u32) -> u32 {
    let lim = ctx.limits();
    crate::limits::index_of(name).and_then(|i| lim.vals.get(i)).map_or(fallback, |&v| v.min(u64::from(u32::MAX)) as u32)
}

/// The display path of a walk descendant: the operand as typed joined with the part below the
/// operand's canonical path, or the walk key itself when that does not apply (section 5.24).
fn make_disp(operand: &[u8], real: &[u8], key: &[u8], budget: &Budget) -> Result<KBytes, MemError> {
    if real.len() > 1 {
        if let Some(suffix) = key.strip_prefix(real) {
            let mut end = operand.len();
            while end > 1 && operand.get(end - 1) == Some(&b'/') { end -= 1; }
            if let Some(base) = operand.get(..end) {
                let mut d = KBytes::new_in(budget);
                d.try_extend_from_slice(base)?;
                d.try_extend_from_slice(suffix)?;
                return Ok(d);
            }
        }
    }
    crate::util::bytes_in(key, budget)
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

fn push_octal(out: &mut KBytes, mode: u32) -> Result<(), MemError> {
    let mut buf = [0u8; 12];
    let (mut n, mut i) = (mode, buf.len());
    loop {
        i -= 1;
        buf[i] = b'0' + (n & 7) as u8;
        n >>= 3;
        if n == 0 { break; }
    }
    let digits = buf.get(i..).unwrap_or(b"0");
    for _ in digits.len()..4 { out.try_push(b'0')?; }
    out.try_extend_from_slice(digits)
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
    let parsed = match parse_mode(mode_word, budget)? {
        Some(p) => p,
        None => return mode_error(ctx, b"invalid mode: '", mode_word),
    };
    if mi.saturating_add(1) >= args.len() { return mode_error(ctx, b"missing operand after '", mode_word); }
    let mut ops = KVec::<usize>::new_in(budget);
    let mut j = mi.saturating_add(1);
    while j < args.len() { ops.try_push(j)?; j = j.saturating_add(1); }
    let max_depth = limit_u32(ctx, "maxTraversalDepth", 256);
    let max_entries = limit_u32(ctx, "maxTraversalEntries", 100000);
    let mut frame = Chmod { args, ops, idx: 0, phase: Phase::Load, in_flight: None, failed: false, cur: KBytes::new_in(budget), real: KBytes::new_in(budget), op_mode: 0, targets: KVec::new_in(budget), t_idx: 0, mode: parsed, recursive, verbose, pending: 0, max_depth, max_entries, out: KBytes::new_in(budget), out_pos: 0 };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}
struct Chmod {
    args: KVec<KBytes>,
    ops: KVec<usize>,
    idx: usize,
    phase: Phase,
    in_flight: Option<VfsAccess>,
    failed: bool,
    cur: KBytes,
    real: KBytes,
    op_mode: u32,
    targets: KVec<Target>,
    t_idx: usize,
    mode: Parsed,
    recursive: bool,
    verbose: bool,
    pending: u32,
    max_depth: u32,
    max_entries: u32,
    out: KBytes,
    out_pos: usize,
}
impl Chmod {
    fn next_target(&mut self) {
        self.t_idx = self.t_idx.saturating_add(1);
        if self.t_idx >= self.targets.len() {
            self.idx = self.idx.saturating_add(1);
            self.phase = Phase::Load;
        } else {
            self.phase = Phase::Act;
        }
    }
    fn diag(&mut self, ctx: &mut CmdCtx<'_>, disp: &[u8], code: Code) -> Result<(), Fail> {
        if code == Code::NoSpace { return Err(fs_err::fail_of(code)); }
        fs_err::diag(ctx, "chmod", "access", disp, code)?;
        self.failed = true;
        Ok(())
    }
}
impl CmdFrame for Chmod {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some(vfs) = self.in_flight.as_mut() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(p),
                    VfsPoll::Ready(reply) => {
                        self.in_flight = None;
                        match (self.phase, reply) {
                            (Phase::StatOp, Ok(VfsReply::Info(st))) => {
                                if self.recursive && st.kind == Kind::Dir {
                                    self.op_mode = st.mode;
                                    self.phase = Phase::RealPath;
                                } else {
                                    if let Some(tg) = self.targets.get_mut(0) {
                                        tg.mode = Some(st.mode);
                                        tg.dir = st.kind == Kind::Dir;
                                    }
                                    self.phase = Phase::Act;
                                }
                            }
                            (Phase::StatOp, Err(code)) => { let cur = crate::util::bytes_in(&self.cur, ctx.live_budget())?; self.diag(ctx, &cur, code)?; self.idx = self.idx.saturating_add(1); self.phase = Phase::Load; }
                            (Phase::RealPath, Ok(VfsReply::Path(p))) => { self.real = p; self.phase = Phase::Walk; }
                            (Phase::RealPath, Err(Code::NoSpace)) => return Err(fs_err::fail_of(Code::NoSpace)),
                            (Phase::RealPath, _) => { self.real.clear(); self.phase = Phase::Walk; }
                            (Phase::Walk, Ok(VfsReply::EntriesPlus(entries))) => {
                                let budget = ctx.live_budget().clone();
                                let mut nt = KVec::<Target>::new_in(&budget);
                                nt.try_push(Target { path: crate::util::bytes_in(&self.cur, &budget)?, disp: crate::util::bytes_in(&self.cur, &budget)?, mode: Some(self.op_mode), dir: true })?;
                                for ei in 0..entries.len() {
                                    let (key, st) = match entries.get(ei) { Some(pair) => pair, None => continue };
                                    let disp = make_disp(&self.cur, &self.real, key, &budget)?;
                                    nt.try_push(Target { path: crate::util::bytes_in(key, &budget)?, disp, mode: Some(st.mode), dir: st.kind == Kind::Dir })?;
                                }
                                self.targets = nt;
                                self.t_idx = 0;
                                self.phase = Phase::Act;
                            }
                            (Phase::Walk, Err(code)) => { let cur = crate::util::bytes_in(&self.cur, ctx.live_budget())?; self.diag(ctx, &cur, code)?; self.idx = self.idx.saturating_add(1); self.phase = Phase::Load; }
                            (Phase::StatOne, Ok(VfsReply::Info(st))) => {
                                match &self.mode {
                                    Parsed::Sym(clauses) => self.pending = apply_sym(clauses, st.mode, st.kind == Kind::Dir),
                                    Parsed::Oct(v) => self.pending = *v,
                                }
                                self.phase = Phase::ChmodOne;
                            }
                            (Phase::StatOne, Err(code)) => { let d = match self.targets.get(self.t_idx) { Some(tg) => crate::util::bytes_in(&tg.disp, ctx.live_budget())?, None => crate::util::bytes_in(&self.cur, ctx.live_budget())? }; self.diag(ctx, &d, code)?; self.next_target(); }
                            (Phase::ChmodOne, Ok(_)) => {
                                if self.verbose {
                                    let d = match self.targets.get(self.t_idx) { Some(tg) => crate::util::bytes_in(&tg.disp, ctx.live_budget())?, None => crate::util::bytes_in(&self.cur, ctx.live_budget())? };
                                    self.out.try_extend_from_slice(b"mode of '")?;
                                    self.out.try_extend_from_slice(&d)?;
                                    self.out.try_extend_from_slice(b"' changed to ")?;
                                    push_octal(&mut self.out, self.pending)?;
                                    self.out.try_push(b'\n')?;
                                }
                                self.next_target();
                            }
                            (Phase::ChmodOne, Err(code)) => { let d = match self.targets.get(self.t_idx) { Some(tg) => crate::util::bytes_in(&tg.disp, ctx.live_budget())?, None => crate::util::bytes_in(&self.cur, ctx.live_budget())? }; self.diag(ctx, &d, code)?; self.next_target(); }
                            _ => self.next_target(),
                        }
                    }
                }
                continue;
            }
            if self.phase == Phase::Load {
                if self.idx >= self.ops.len() { return flush_out(ctx, &self.out, &mut self.out_pos, self.failed); }
                let oi = self.ops.get(self.idx).copied().unwrap_or(0);
                self.cur.clear();
                if let Some(a) = self.args.get(oi) { self.cur.try_extend_from_slice(a.as_slice())?; }
                let budget = ctx.live_budget().clone();
                self.targets.clear();
                self.targets.try_push(Target { path: crate::util::bytes_in(&self.cur, &budget)?, disp: crate::util::bytes_in(&self.cur, &budget)?, mode: None, dir: false })?;
                self.t_idx = 0;
                let symbolic = matches!(self.mode, Parsed::Sym(_));
                self.phase = if symbolic || self.recursive { Phase::StatOp } else { Phase::Act };
                continue;
            }
            if self.phase == Phase::Act {
                if self.t_idx >= self.targets.len() {
                    self.idx = self.idx.saturating_add(1);
                    self.phase = Phase::Load;
                    continue;
                }
                match &self.mode {
                    Parsed::Oct(v) => { self.pending = *v; self.phase = Phase::ChmodOne; }
                    Parsed::Sym(clauses) => {
                        match self.targets.get(self.t_idx).and_then(|tg| tg.mode) {
                            Some(m) => {
                                let is_dir = self.targets.get(self.t_idx).map_or(false, |tg| tg.dir);
                                self.pending = apply_sym(clauses, m, is_dir);
                                self.phase = Phase::ChmodOne;
                            }
                            None => self.phase = Phase::StatOne,
                        }
                    }
                }
                continue;
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            self.in_flight = Some(match self.phase {
                Phase::StatOp => VfsAccess::stat(ctx, &self.cur, true)?,
                Phase::RealPath => VfsAccess::real_path(ctx, &self.cur)?,
                Phase::Walk => VfsAccess::walk(ctx, &self.cur, self.max_depth, self.max_entries)?,
                Phase::StatOne => {
                    let ti = self.t_idx;
                    match self.targets.get(ti) {
                        Some(tg) => VfsAccess::stat(ctx, &tg.path, true)?,
                        None => VfsAccess::stat(ctx, &self.cur, true)?,
                    }
                }
                _ => {
                    let ti = self.t_idx;
                    match self.targets.get(ti) {
                        Some(tg) => VfsAccess::chmod(ctx, &tg.path, self.pending)?,
                        None => VfsAccess::chmod(ctx, &self.cur, self.pending)?,
                    }
                }
            });
        }
    }
}

