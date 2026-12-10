// `cp` (spec L9b section 5.26) and its resumable machine (section 4.3), with buffered output.
use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};
use crate::util::bytes_in;
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "cp", kind: CommandKind::Standard, flags: &["-r", "-R", "-n", "-p", "-v"], start }];

const HELP: &str = "cp - copy files and directories\n\nUsage: cp [OPTION]... SOURCE... DEST\n\nOptions:\n  -r, -R, --recursive  copy directories recursively\n  -n, --no-clobber     do not overwrite an existing file\n  -p, --preserve       preserve file attributes\n  -v, --verbose        explain what is being done\n      --help           display this help and exit\n";

pub(crate) const F_RECURSIVE: u8 = 1;
pub(crate) const F_NO_CLOBBER: u8 = 2;
pub(crate) const F_VERBOSE: u8 = 4;

const CP_SPEC: ScanSpec = ScanSpec {
    shorts: &[(b'r', F_RECURSIVE), (b'R', F_RECURSIVE), (b'n', F_NO_CLOBBER), (b'p', 0), (b'v', F_VERBOSE)],
    longs: &[(b"--recursive", F_RECURSIVE), (b"--no-clobber", F_NO_CLOBBER), (b"--preserve", 0), (b"--verbose", F_VERBOSE)],
};

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_generic(ctx, args, "cp", HELP, &CP_SPEC)
}

pub(crate) struct ScanSpec {
    pub(crate) shorts: &'static [(u8, u8)],
    pub(crate) longs: &'static [(&'static [u8], u8)],
}

pub(crate) struct Scanned {
    pub(crate) flags: u8,
    pub(crate) operands: KVec<KBytes>,
}

pub(crate) fn start_generic(
    ctx: &mut CmdCtx<'_>,
    args: KVec<KBytes>,
    cmd: &'static str,
    help: &'static str,
    spec: &ScanSpec,
) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, help);
    }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let scanned = match scan(ctx, cmd, &args, spec)? {
        Ok(s) => s,
        Err(poll) => return Ok(poll),
    };
    if scanned.operands.len() < 2 {
        return support::usage_error(ctx, cmd, b"missing destination file operand", 1);
    }
    start_loop(ctx, scanned.flags, scanned.operands)
}

/// Option scan of `cp`: options and operands mixed, first `--` ends options,
/// bundles letter by letter. Operands are copied owned.
#[inline(never)]
pub(crate) fn scan(
    ctx: &mut CmdCtx<'_>,
    cmd: &str,
    args: &[KBytes],
    spec: &ScanSpec,
) -> Result<Result<Scanned, CmdPoll>, Fail> {
    let budget = ctx.live_budget();
    let mut flags = 0u8;
    let mut operands = KVec::new_in(budget);
    let mut options_done = false;
    for arg in args {
        let w = arg.as_slice();
        if options_done || w == b"-" || !w.starts_with(b"-") {
            operands.try_push(bytes_in(w, budget)?)?;
            continue;
        }
        if w == b"--" {
            options_done = true;
            continue;
        }
        if w.starts_with(b"--") {
            let mut bit = None;
            let mut j = 0usize;
            while let Some((name, b)) = spec.longs.get(j) {
                if *name == w {
                    bit = Some(*b);
                    break;
                }
                j = j.saturating_add(1);
            }
            match bit {
                Some(b) => flags |= b,
                None => return Ok(Err(support::unknown_option(ctx, cmd, w)?)),
            }
            continue;
        }
        let mut p = 1usize;
        while let Some(&b) = w.get(p) {
            let mut bit = None;
            let mut j = 0usize;
            while let Some((ch, fb)) = spec.shorts.get(j) {
                if *ch == b {
                    bit = Some(*fb);
                    break;
                }
                j = j.saturating_add(1);
            }
            match bit {
                Some(fb) => flags |= fb,
                None => return Ok(Err(support::invalid_bundle_opt(ctx, cmd, w.get(p..).unwrap_or(b""))?)),
            }
            p = p.saturating_add(1);
        }
    }
    Ok(Ok(Scanned { flags, operands }))
}

/// Appends `parts` to a buffered output, charging one work unit per chunk (section 4.1 rule 5).
#[inline(never)]
pub(crate) fn buf_to(buf: &mut KVec<u8>, ctx: &mut CmdCtx<'_>, parts: &[&[u8]]) -> Result<(), Fail> {
    let mut total = 0u64;
    for part in parts {
        total = total.checked_add(part.len() as u64).ok_or(Fail::Output)?;
    }
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    for part in parts {
        buf.try_extend_from_slice(part)?;
    }
    Ok(())
}

pub(crate) const P_SRC_STAT: u8 = 1;
pub(crate) const P_WALK1: u8 = 2;
pub(crate) const P_WALK2: u8 = 3;
pub(crate) const P_ACT: u8 = 4;
pub(crate) const P_DONE: u8 = 10;
pub(crate) const P_FLUSH_OUT: u8 = 11;
pub(crate) const P_FLUSH_ERR: u8 = 12;

#[inline(never)]
fn local_kind(ctx: &mut CmdCtx<'_>, path: &[u8], follow: bool) -> Option<Kind> {
    let abs = ctx.vfs().resolve(ctx.cwd(), path).ok()?;
    let op = if follow { crate::fs::Op::Stat(&abs) } else { crate::fs::Op::Lstat(&abs) };
    match ctx.vfs().op(op) {
        Ok(crate::fs::Ok_::Info(info)) => Some(info.kind),
        _ => None,
    }
}

/// A traversal limit value read from the profile, saturated into `u32` (section 5.32 row 12).
#[inline(never)]
fn limit_u32(ctx: &CmdCtx<'_>, name: &str) -> u32 {
    match crate::limits::index_of(name) {
        Some(i) => ctx.limits().vals.get(i).map_or(u32::MAX, |&v| u32::try_from(v).unwrap_or(u32::MAX)),
        None => u32::MAX,
    }
}

/// The traversal failure of section 5.32 row 12: `Fail::Mem` of the exceeded limit's id.
#[inline(never)]
fn traversal_fail(name: &str) -> Fail {
    let ix = crate::limits::index_of(name).unwrap_or(0);
    crate::mem::MemError::Limit(crate::limits::id_of_index(ix)).into()
}

/// The resumable machine of `cp` (spec section 4.3): one in-flight `VfsAccess` at a
/// time, stdout and diagnostics buffered until the last operand. Owned fields sit in
/// `ManuallyDrop` so the frame needs no drop glue of its own (size rule r10 counts a
/// new `drop_in_place` instantiation per frame type); they are dropped explicitly at
/// every terminal resume outcome (`drop_fields`). A frame abandoned mid-suspension
/// by the fiber leaks its buffers, bounded by the live budget of that exec.
pub(crate) struct Loop {
    pub(crate) flags: u8,
    pub(crate) args: ManuallyDrop<KVec<KBytes>>,
    pub(crate) i: usize,
    pub(crate) phase: u8,
    pub(crate) access: ManuallyDrop<Option<VfsAccess>>,
    pub(crate) failed: bool,
    pub(crate) dest_is_dir: bool,
    pub(crate) src_kind: Kind,
    pub(crate) cur_dest: ManuallyDrop<KBytes>,
    pub(crate) dst_real: ManuallyDrop<Option<KBytes>>,
    pub(crate) out: ManuallyDrop<KVec<u8>>,
    pub(crate) err: ManuallyDrop<KVec<u8>>,
    pub(crate) walk_n: usize,
    pub(crate) fail_name: Option<&'static str>,
}

#[inline(never)]
pub(crate) fn start_loop(
    ctx: &mut CmdCtx<'_>,
    flags: u8,
    operands: KVec<KBytes>,
) -> Result<CmdPoll, Fail> {
    let budget = ctx.live_budget().clone();
    let dest = operands.last().map_or(b"".as_slice(), KBytes::as_slice);
    let dest_is_dir = local_kind(ctx, dest, true) == Some(Kind::Dir);
    if operands.len() > 2 && !dest_is_dir {
        support::write_stderr_parts(ctx, &[b"cp", b": target '", dest, b"' is not a directory\n"])?;
        return Ok(CmdPoll::Done(1));
    }
    let mut frame = Loop {
        flags,
        args: ManuallyDrop::new(operands),
        i: 0,
        phase: P_SRC_STAT,
        access: ManuallyDrop::new(None),
        failed: false,
        dest_is_dir,
        src_kind: Kind::File,
        cur_dest: ManuallyDrop::new(KBytes::new_in(&budget)),
        dst_real: ManuallyDrop::new(None),
        out: ManuallyDrop::new(KVec::new_in(&budget)),
        err: ManuallyDrop::new(KVec::new_in(&budget)),
        walk_n: 0,
        fail_name: None,
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn constructed_dest(dest: &[u8], src: &[u8], budget: &crate::mem::Budget) -> Result<KBytes, Fail> {
    let mut trimmed = src;
    while let Some(rest) = trimmed.strip_suffix(b"/") {
        trimmed = rest;
    }
    let base = match trimmed.iter().rposition(|&b| b == b'/') {
        Some(pos) => trimmed.get(pos.saturating_add(1)..).unwrap_or(b""),
        None => trimmed,
    };
    let mut out = bytes_in(dest, budget)?;
    if base.is_empty() {
        return Ok(out);
    }
    out.try_extend_from_slice(b"/")?;
    out.try_extend_from_slice(base)?;
    Ok(out)
}

fn inside(src_real: &[u8], dst_real: &[u8]) -> bool {
    if src_real == b"/" {
        return dst_real.len() > 1 && dst_real.starts_with(b"/");
    }
    dst_real.len() > src_real.len()
        && dst_real.starts_with(src_real)
        && dst_real.get(src_real.len()) == Some(&b'/')
}

impl Loop {
    #[inline(never)]
    pub(crate) fn src(&self) -> &[u8] {
        self.args.get(self.i).map_or(b"".as_slice(), KBytes::as_slice)
    }
    #[inline(never)]
    pub(crate) fn dest(&self) -> &[u8] {
        self.args.last().map_or(b"".as_slice(), KBytes::as_slice)
    }
    #[inline(never)]
    pub(crate) fn next_src(&mut self) {
        self.i = self.i.saturating_add(1);
        *self.dst_real = None;
        self.phase = if self.i.saturating_add(1) >= self.args.len() { P_DONE } else { P_SRC_STAT };
    }
#[inline(never)]
    fn build(&mut self, ctx: &mut CmdCtx<'_>) -> Result<VfsAccess, Fail> {
        Ok(match self.phase {
            P_SRC_STAT => VfsAccess::stat(ctx, self.src(), true)?,
            P_WALK1 | P_WALK2 => VfsAccess::walk(ctx, self.src(), limit_u32(ctx, "maxTraversalDepth").saturating_add(u32::from(self.phase - P_WALK1)), limit_u32(ctx, "maxTraversalEntries"))?,
            _ => VfsAccess::copy(ctx, self.src(), &self.cur_dest, self.flags & F_RECURSIVE != 0)?,
        })
    }
    /// cp diagnostics (section 5.26 rows), appended to the error buffer: 0 stat
    /// (the `fs_err::diag` shape), 1 omit, 2 same file, 3 into itself, 4 cannot
    /// copy, 6 EEXIST mkdir leak.
    #[inline(never)]
    fn diag_cp(&mut self, ctx: &mut CmdCtx<'_>, what: u8, code: Code) -> Result<(), Fail> {
        self.failed = true;
        let src = self.args.get(self.i).map_or(b"".as_slice(), KBytes::as_slice);
        let dst = self.cur_dest.as_slice();
        match what {
            0 => {
                let before = self.err.len();
                fs_err::diag_to(&mut self.err, "cp", "stat", src, code)?;
                ctx.charge_work(((self.err.len() - before) as u64).div_ceil(BYTE_CHUNK as u64).max(1))
            }
            1 => buf_to(&mut self.err, ctx, &[b"cp: -r not specified; omitting directory '", src, b"'\n"]),
            2 => buf_to(&mut self.err, ctx, &[b"cp: '", src, b"' and '", dst, b"' are the same file\n"]),
            3 => buf_to(&mut self.err, ctx, &[b"cp: cannot copy a directory, '", src, b"', into itself, '", dst, b"'\n"]),
            6 => {
                let real = self.dst_real.as_ref().map_or(dst, KBytes::as_slice);
                buf_to(&mut self.err, ctx, &[b"cp: cannot copy '", src, b"': EEXIST: file already exists, mkdir '", real, b"'\n"])
            }
            _ => buf_to(&mut self.err, ctx, &[b"cp: cannot copy '", src, b"' to '", dst, b"': ", fs_err::reason(code).as_bytes(), b"\n"]),
        }
    }
    /// Same-file and into-itself checks on lexically canonical paths, then the act phase.
    #[inline(never)]
    fn cp_checks(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let src_lex = match ctx.vfs().resolve(ctx.cwd(), self.src()) {
            Ok(p) => p,
            Err(c) => return Err(fs_err::fail_of(c)),
        };
        let dst_lex = match ctx.vfs().resolve(ctx.cwd(), self.cur_dest.as_slice()) {
            Ok(p) => p,
            Err(c) => return Err(fs_err::fail_of(c)),
        };
        if src_lex.as_slice() == dst_lex.as_slice() {
            self.diag_cp(ctx, 2, Code::Invalid)?;
            self.next_src();
            return Ok(());
        }
        let dir_check = self.flags & F_RECURSIVE != 0 && self.src_kind == Kind::Dir;
        if dir_check && inside(src_lex.as_slice(), dst_lex.as_slice()) {
            self.diag_cp(ctx, 3, Code::Invalid)?;
            self.next_src();
            return Ok(());
        }
        if self.flags & F_NO_CLOBBER != 0 && matches!(ctx.vfs().op(crate::fs::Op::Exists(&dst_lex)), Ok(crate::fs::Ok_::Flag(true))) {
            self.next_src();
            return Ok(());
        }
        // Row 7 pre-flight (section 5.32 row 12) applies to a literal directory source only.
        let literal_dir = self.src_kind == Kind::Dir && local_kind(ctx, self.src(), false) == Some(Kind::Dir);
        *self.dst_real = Some(dst_lex);
        self.phase = if literal_dir { P_WALK1 } else { P_ACT };
        Ok(())
    }
    /// Flush phases (section 4.1 rules 5-6): the whole stdout first, its length checked
    /// before the first write, then the diagnostics in operand order.
    #[inline(never)]
    fn flush_step(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        if self.phase == P_FLUSH_OUT {
            if ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            if !ctx.fiber.out_len_ok(self.out.len() as u64) {
                return Err(Fail::Output);
            }
            ctx.stdout(&self.out)?;
            self.phase = P_FLUSH_ERR;
        }
        if ctx.should_yield() {
            return Ok(CmdPoll::Yield);
        }
        if !ctx.fiber.out_len_ok(self.err.len() as u64) {
            return Err(Fail::Output);
        }
        ctx.stderr(&self.err)?;
        if let Some(name) = self.fail_name {
            return Err(traversal_fail(name));
        }
        Ok(CmdPoll::Done(if self.failed { 1 } else { 0 }))
    }
}

impl Loop {
    /// Drops the owned fields exactly once, at a terminal resume outcome.
    fn drop_fields(&mut self) {
        // SAFETY: the CmdFrame wrapper calls this once, when the outcome is terminal
        // (Done or Err), and the frame is never resumed afterwards.
        unsafe {
            ManuallyDrop::drop(&mut self.args);
            ManuallyDrop::drop(&mut self.access);
            ManuallyDrop::drop(&mut self.cur_dest);
            ManuallyDrop::drop(&mut self.dst_real);
            ManuallyDrop::drop(&mut self.out);
            ManuallyDrop::drop(&mut self.err);
        }
    }
    fn run_once(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if self.phase == P_DONE {
                self.phase = P_FLUSH_OUT;
            }
            if self.phase >= P_FLUSH_OUT {
                return self.flush_step(ctx);
            }
            if let Some(access) = self.access.as_mut() {
                let phase = self.phase;
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(reply) => {
                        *self.access = None;
                        match reply {
                            Err(Code::NoSpace) => return Err(fs_err::fail_of(Code::NoSpace)),
                            ready => self.reply_cp(ctx, phase, ready)?,
                        }
                    }
                }
                continue;
            }
            if ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            ctx.charge_work(1)?;
            *self.access = Some(self.build(ctx)?);
        }
    }
}

impl CmdFrame for Loop {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.run_once(ctx, outcome) {
            Ok(CmdPoll::Done(status)) => {
                self.drop_fields();
                Ok(CmdPoll::Done(status))
            }
            Err(e) => {
                self.drop_fields();
                Err(e)
            }
            other => other,
        }
    }
}

impl Loop {
    /// Traversal pre-flight replies (section 5.32 row 12): entries judged before depth,
    /// one work unit per base entry, and no mutation of the current operand on failure.
    #[inline(never)]
    fn reply_walk(&mut self, ctx: &mut CmdCtx<'_>, phase: u8, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match reply {
            Ok(VfsReply::EntriesPlus(entries)) => {
                if phase == P_WALK1 {
                    self.walk_n = entries.len();
                    if limit_u32(ctx, "maxTraversalDepth") == u32::MAX {
                        ctx.charge_work(self.walk_n as u64)?;
                        self.phase = P_ACT;
                    } else {
                        self.phase = P_WALK2;
                    }
                } else if entries.len() > self.walk_n {
                    // Flush earlier operands' output, then fail (section 5.32 row 12).
                    self.fail_name = Some("maxTraversalDepth");
                    self.phase = P_FLUSH_OUT;
                } else {
                    ctx.charge_work(self.walk_n as u64)?;
                    self.phase = P_ACT;
                }
                Ok(())
            }
            Ok(_) => {
                self.phase = P_ACT;
                Ok(())
            }
            Err(Code::TooLarge) => {
                self.fail_name = Some("maxTraversalEntries");
                self.phase = P_FLUSH_OUT;
                Ok(())
            }
            Err(code) => {
                self.diag_cp(ctx, 4, code)?;
                self.next_src();
                Ok(())
            }
        }
    }
#[inline(never)]
    fn reply_cp(&mut self, ctx: &mut CmdCtx<'_>, phase: u8, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match phase {
            P_SRC_STAT => {
                let info = match reply {
                    Ok(VfsReply::Info(info)) => info,
                    Ok(_) => return self.cp_checks(ctx),
                    Err(code) => {
                        self.diag_cp(ctx, 0, code)?;
                        self.next_src();
                        return Ok(());
                    }
                };
                self.src_kind = info.kind;
                *self.cur_dest = if self.args.len() > 2 || self.dest_is_dir {
                    constructed_dest(self.dest(), self.src(), ctx.live_budget())?
                } else {
                    bytes_in(self.dest(), ctx.live_budget())?
                };
                if info.kind == Kind::Dir && self.flags & F_RECURSIVE == 0 {
                    self.diag_cp(ctx, 1, Code::Invalid)?;
                    self.next_src();
                    return Ok(());
                }
                self.cp_checks(ctx)
            }
            P_WALK1 | P_WALK2 => self.reply_walk(ctx, phase, reply),
            _ => {
                match reply {
                    Ok(_) => {
                        if self.flags & F_VERBOSE != 0 {
                            let src = self.args.get(self.i).map_or(b"".as_slice(), KBytes::as_slice);
                            let dst = self.cur_dest.as_slice();
                            buf_to(&mut self.out, ctx, &[b"'", src, b"' -> '", dst, b"'\n"])?;
                        }
                        self.next_src();
                    }
                    Err(code) => {
                        if code == Code::Exists && self.src_kind == Kind::Dir {
                            self.diag_cp(ctx, 6, code)?;
                        } else {
                            self.diag_cp(ctx, 4, code)?;
                        }
                        self.next_src();
                    }
                }
                Ok(())
            }
        }
    }
}



