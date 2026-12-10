use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fs::{Code, Kind};
use crate::mem::{Budget, MemError};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "chmod", kind: CommandKind::Standard, flags: &["-R", "-v"], start }];

const HELP: &str = "chmod - change file mode bits\n\nUsage: chmod [OPTIONS] MODE FILE...\n\nOptions:\n  -R      change files recursively\n  -v      output a diagnostic for every file processed\n      --help display this help and exit\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Load, StatRoot, Walk, StatOne, ChmodOne }

#[derive(Clone, Copy)]
struct Clause { who: u8, op: u8, perm: u8 }

enum Parsed { Oct(u32), Sym(KVec<Clause>) }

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

struct Chmod {
    ops: KVec<KBytes>,
    parsed: Parsed,
    idx: usize,
    phase: Phase,
    in_flight: Option<VfsAccess>,
    failed: bool,
    targets: KVec<KBytes>,
    t_idx: usize,
    pending: u32,
    max_depth: u32,
    max_entries: u32,
    recursive: bool,
    verbose: bool,
    tail: KVec<KBytes>,
}

impl Chmod {
    fn operand(&self) -> &[u8] { self.ops.get(self.idx).map_or(b"", KBytes::as_slice) }
    fn target(&self) -> &[u8] { self.targets.get(self.t_idx).map_or(b"", KBytes::as_slice) }
    fn enter_target(&mut self) {
        match &self.parsed {
            Parsed::Oct(v) => { self.pending = *v; self.phase = Phase::ChmodOne; }
            Parsed::Sym(_) => self.phase = Phase::StatOne,
        }
    }
    fn next_target(&mut self) {
        self.t_idx = self.t_idx.saturating_add(1);
        if self.t_idx >= self.targets.len() {
            self.idx = self.idx.saturating_add(1);
            self.phase = Phase::Load;
        } else {
            self.enter_target();
        }
    }
    fn skip_operand(&mut self) {
        self.idx = self.idx.saturating_add(1);
        self.phase = Phase::Load;
    }
}

impl CmdFrame for Chmod {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some(mut vfs) = self.in_flight.take() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => { self.in_flight = Some(vfs); return Ok(p); }
                    VfsPoll::Ready(reply) => {
                        match (self.phase, reply) {
                            (Phase::StatRoot, Ok(VfsReply::Info(st))) => {
                                if self.recursive && st.kind == Kind::Dir {
                                    self.phase = Phase::Walk;
                                } else {
                                    self.t_idx = 0;
                                    self.enter_target();
                                }
                            }
                            (Phase::StatRoot, Err(code)) => {
                                let p = owned(self.operand(), ctx)?;
                                diag(ctx, &mut self.tail, &p, code)?;
                                self.failed = true;
                                self.skip_operand();
                            }
                            (Phase::Walk, Ok(VfsReply::EntriesPlus(entries))) => {
                                self.targets.clear();
                                let root = owned(self.operand(), ctx)?;
                                self.targets.try_push(root)?;
                                for e in entries.iter() { self.targets.try_push(owned(e.0.as_slice(), ctx)?)?; }
                                self.t_idx = 0;
                                self.enter_target();
                            }
                            (Phase::Walk, Err(Code::TooLarge)) => {
                                let ix = crate::limits::index_of("maxTraversalEntries").unwrap_or(0);
                                return Err(MemError::Limit(crate::limits::id_of_index(ix)).into());
                            }
                            (Phase::Walk, Err(code)) => {
                                let p = owned(self.operand(), ctx)?;
                                diag(ctx, &mut self.tail, &p, code)?;
                                self.failed = true;
                                self.skip_operand();
                            }
                            (Phase::StatOne, Ok(VfsReply::Info(st))) => {
                                self.pending = match &self.parsed {
                                    Parsed::Sym(clauses) => apply_sym(clauses, st.mode, st.kind == Kind::Dir),
                                    Parsed::Oct(v) => *v,
                                };
                                self.phase = Phase::ChmodOne;
                            }
                            (Phase::StatOne, Err(code)) => {
                                let p = owned(self.target(), ctx)?;
                                diag(ctx, &mut self.tail, &p, code)?;
                                self.failed = true;
                                self.next_target();
                            }
                            (Phase::ChmodOne, Ok(_)) => {
                                if self.verbose {
                                    let line = verbose_line(ctx, self.target(), self.pending)?;
                                    self.tail.try_push(line)?;
                                }
                                self.next_target();
                            }
                            (Phase::ChmodOne, Err(code)) => {
                                let p = owned(self.target(), ctx)?;
                                diag(ctx, &mut self.tail, &p, code)?;
                                self.failed = true;
                                self.next_target();
                            }
                            _ => self.next_target(),
                        }
                    }
                }
                continue;
            }
            if self.phase == Phase::Load {
                if self.idx >= self.ops.len() {
                    super::cmd_mkdir::flush_tail(ctx, &self.tail, b"mode of '")?;
                    return Ok(CmdPoll::Done(i32::from(self.failed)));
                }
                self.targets.clear();
                let first = owned(self.operand(), ctx)?;
                self.targets.try_push(first)?;
                self.t_idx = 0;
                if self.recursive { self.phase = Phase::StatRoot; } else { self.enter_target(); }
                continue;
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            self.in_flight = Some(match self.phase {
                Phase::StatRoot => { let p = owned(self.operand(), ctx)?; VfsAccess::stat(ctx, &p, true)? }
                Phase::Walk => { let p = owned(self.operand(), ctx)?; VfsAccess::walk(ctx, &p, self.max_depth, self.max_entries)? }
                Phase::StatOne => { let p = owned(self.target(), ctx)?; VfsAccess::stat(ctx, &p, true)? }
                _ => { let p = owned(self.target(), ctx)?; VfsAccess::chmod(ctx, &p, self.pending)? }
            });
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
    let parsed = match parse_mode(mode_word, budget)? {
        Some(p) => p,
        None => return mode_error(ctx, mode_word),
    };
    if mi.saturating_add(1) >= args.len() { return support::usage_error(ctx, "chmod", b"missing operand", 1); }
    let mut ops = KVec::<KBytes>::new_in(budget);
    let mut j = mi.saturating_add(1);
    while j < args.len() {
        if let Some(w) = args.get(j) { let o = crate::util::bytes_in(w.as_slice(), budget)?; ops.try_push(o)?; }
        j = j.saturating_add(1);
    }
    let mut frame = Chmod {
        ops, parsed, idx: 0, phase: Phase::Load, in_flight: None, failed: false,
        targets: KVec::new_in(budget), t_idx: 0, pending: 0,
        max_depth: limit_u32(ctx, "maxTraversalDepth", u32::MAX),
        max_entries: limit_u32(ctx, "maxTraversalEntries", u32::MAX),
        recursive, verbose, tail: KVec::new_in(budget),
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}
