// `cp` (spec L9b section 5.26) and its resumable machine (section 4.3), with buffered output.
use super::support::{cp_frame, fs_err, SliceFrame};
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::BYTE_CHUNK;
use crate::fs::{Code, Kind};
use crate::limits::{I_TRAVERSAL_DEPTH, I_TRAVERSAL_ENTRIES};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "cp", kind: CommandKind::Standard, flags: &["-r", "-R", "-n", "-p", "-v"], start }];

const HELP: &str = "cp - copy files and directories\n\nUsage: cp [OPTION]... SOURCE... DEST\n\nOptions:\n  -r, -R, --recursive  copy directories recursively\n  -n, --no-clobber     do not overwrite an existing file\n  -p, --preserve       preserve file attributes\n  -v, --verbose        explain what is being done\n      --help           display this help and exit\n";

pub(crate) const F_RECURSIVE: u8 = 1;
pub(crate) const F_NO_CLOBBER: u8 = 2;
pub(crate) const F_VERBOSE: u8 = 4;
/// `readlink -f` bit on the shared frame (per-command flag namespace, like `cp` bits).
pub(crate) const F_CANON: u8 = 1;

/// Option scan and entry point of `cp` alone (spec section 5.26): options and operands
/// mixed, first `--` ends options, bundles letter by letter. Operands are copied owned.
/// The generic table-driven scan returns with `mv`/`ln` in the follow-up patch.
#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, HELP);
    }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget();
    let mut flags = 0u8;
    let mut operands = KVec::new_in(budget);
    let mut options_done = false;
    for arg in &args {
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
            let bit = match w {
                b"--recursive" => F_RECURSIVE,
                b"--no-clobber" => F_NO_CLOBBER,
                b"--preserve" => 0,
                b"--verbose" => F_VERBOSE,
                _ => return support::unknown_option(ctx, "cp", w),
            };
            flags |= bit;
            continue;
        }
        let mut p = 1usize;
        while let Some(&b) = w.get(p) {
            let bit = match b {
                b'r' | b'R' => F_RECURSIVE,
                b'n' => F_NO_CLOBBER,
                b'p' => 0,
                b'v' => F_VERBOSE,
                _ => return support::invalid_bundle_opt(ctx, "cp", w.get(p..).unwrap_or(b"")),
            };
            flags |= bit;
            p = p.saturating_add(1);
        }
    }
    if operands.len() < 2 {
        return support::usage_error(ctx, "cp", b"missing destination file operand", 1);
    }
    start_loop(ctx, flags, operands)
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
fn limit_u32(ctx: &CmdCtx<'_>, ix: usize) -> u32 {
    u32::try_from(ctx.limits().vals[ix]).unwrap_or(u32::MAX)
}

/// The resumable machine of `cp` (spec section 4.3): one in-flight `VfsAccess` at a
/// time, stdout and diagnostics buffered until the last operand. Its state is the
/// folded `support::SliceFrame` (BR109-EX1): plain fields on an existing frame type,
/// so dropping the boxed frame on any path (Done, error, or a fiber cancel or
/// deadline that discards `active`) releases every buffer and its live-budget
/// credit, with no new `drop_in_place` instantiation (rule r10).
pub(crate) type Loop = SliceFrame;

#[inline(never)]
pub(crate) fn start_loop(
    ctx: &mut CmdCtx<'_>,
    flags: u8,
    operands: KVec<KBytes>,
) -> Result<CmdPoll, Fail> {
    let dest = operands.last().map_or(b"".as_slice(), KBytes::as_slice);
    let dest_is_dir = local_kind(ctx, dest, true) == Some(Kind::Dir);
    if operands.len() > 2 && !dest_is_dir {
        support::write_stderr_parts(ctx, &[b"cp", b": target '", dest, b"' is not a directory\n"])?;
        return Ok(CmdPoll::Done(1));
    }
    let mut frame = cp_frame(ctx, "cp", flags, operands, dest_is_dir, P_SRC_STAT, None)?;
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn constructed_dest(dest: &[u8], src: &[u8], budget: &crate::mem::Budget) -> Result<KBytes, Fail> {
    let base = super::cmd_basename::compute_basename(src, b"");
    let mut out = bytes_in(dest, budget)?;
    if base.is_empty() || base == b"/" {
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
        self.inputs.operands().get(self.inputs.index()).map_or(b"".as_slice(), KBytes::as_slice)
    }
    #[inline(never)]
    pub(crate) fn dest(&self) -> &[u8] {
        self.inputs.operands().last().map_or(b"".as_slice(), KBytes::as_slice)
    }
    #[inline(never)]
    pub(crate) fn next_src(&mut self) {
        self.inputs.advance();
        self.dst_real = None;
        self.cphase = if self.inputs.index().saturating_add(1) >= self.inputs.operands().len() { P_DONE } else { P_SRC_STAT };
    }
    fn build(&mut self, ctx: &mut CmdCtx<'_>) -> Result<VfsAccess, Fail> {
        if self.cmd == "stat" {
            return Ok(VfsAccess::stat(ctx, self.src(), true)?);
        }
        if self.cmd == "readlink" {
            let path = if self.flags & F_CANON != 0 { self.cur_dest.as_slice() } else { self.src() };
            return Ok(VfsAccess::read_link(ctx, path)?);
        }
        Ok(match self.cphase {
            P_SRC_STAT => VfsAccess::stat(ctx, self.src(), true)?,
            P_WALK1 | P_WALK2 => VfsAccess::walk(ctx, self.src(), limit_u32(ctx, I_TRAVERSAL_DEPTH).saturating_add(u32::from(self.cphase - P_WALK1)), limit_u32(ctx, I_TRAVERSAL_ENTRIES))?,
            _ => VfsAccess::copy(ctx, self.src(), &self.cur_dest, self.flags & F_RECURSIVE != 0)?,
        })
    }
    /// cp diagnostics (section 5.26 rows), appended to the error buffer: 0 stat
    /// (the `fs_err::diag` shape), 1 omit, 2 same file, 3 into itself, 4 cannot
    /// copy, 6 EEXIST mkdir leak.
    #[inline(never)]
    fn diag_cp(&mut self, ctx: &mut CmdCtx<'_>, what: u8, code: Code) -> Result<(), Fail> {
        self.failed = true;
        let src = self.inputs.operands().get(self.inputs.index()).map_or(b"".as_slice(), KBytes::as_slice);
        let dst = self.cur_dest.as_slice();
        match what {
            0 => buf_to(&mut self.err, ctx, &[b"cp: cannot stat '", src, b"': ", fs_err::reason(code).as_bytes(), b"\n"]),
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
        self.dst_real = Some(dst_lex);
        self.cphase = if literal_dir { P_WALK1 } else { P_ACT };
        Ok(())
    }
    /// Flush phases (section 4.1 rules 5-6): the whole stdout first, its length checked
    /// before the first write, then the diagnostics in operand order. Each buffer is
    /// written in `BYTE_CHUNK` pieces with a yield check per piece; the `fpos`/`fchecked`
    /// cursor rides the frame, so a yield suspends the flush and the next resume
    /// continues at the chunk boundary instead of rewriting (or spinning here while
    /// the yield condition can only clear once control returns to the host). A pending
    /// traversal-limit failure (`count.from_start`) is raised only after both buffers
    /// have been flushed.
    fn flush_step(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        loop {
            let err = self.cphase == P_FLUSH_ERR;
            let len = if err { self.err.len() } else { self.out.len() };
            if !self.fchecked {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                if !ctx.fiber.out_len_ok(len as u64) {
                    return Err(Fail::Output);
                }
                self.fchecked = true;
            }
            if self.fpos < len {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                let end = self.fpos.saturating_add(BYTE_CHUNK).min(len);
                let chunk = if err { self.err.get(self.fpos..end) } else { self.out.get(self.fpos..end) };
                if let Some(chunk) = chunk {
                    if err {
                        ctx.stderr(chunk)?;
                    } else {
                        ctx.stdout(chunk)?;
                    }
                }
                self.fpos = end;
                continue;
            }
            if !err {
                self.cphase = P_FLUSH_ERR;
                self.fpos = 0;
                self.fchecked = false;
                continue;
            }
            if self.count.from_start {
                return Err(crate::mem::MemError::Limit(crate::limits::id_of_index(self.count.value as usize)).into());
            }
            return Ok(CmdPoll::Done(if self.failed { 1 } else { 0 }));
        }
    }
}

impl Loop {
    pub(crate) fn run_once(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if self.cphase == P_DONE {
                self.cphase = P_FLUSH_OUT;
            }
            if self.cphase >= P_FLUSH_OUT {
                return self.flush_step(ctx);
            }
            if let Some(access) = self.inputs.access().as_mut() {
                let phase = self.cphase;
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(reply) => {
                        *self.inputs.access() = None;
                        match reply {
                            Err(Code::NoSpace) => return Err(fs_err::fail_of(Code::NoSpace)),
                            ready => match self.cmd {
                                "stat" => self.reply_stat(ctx, ready)?,
                                "readlink" => self.reply_readlink(ctx, ready)?,
                                _ => self.reply_cp(ctx, phase, ready)?,
                            },
                        }
                    }
                }
                continue;
            }
            if ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            ctx.charge_work(1)?;
            let access = self.build(ctx)?;
            *self.inputs.access() = Some(access);
        }
    }
}

impl Loop {
    /// Traversal pre-flight replies (section 5.32 row 12): entries judged before depth,
    /// one work unit per base entry, and no mutation of the current operand on failure.
    fn reply_walk(&mut self, ctx: &mut CmdCtx<'_>, phase: u8, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match reply {
            Ok(VfsReply::EntriesPlus(entries)) => {
                if phase == P_WALK1 {
                    self.count.value = entries.len() as u64;
                    if limit_u32(ctx, I_TRAVERSAL_DEPTH) == u32::MAX {
                        ctx.charge_work(self.count.value)?;
                        self.cphase = P_ACT;
                    } else {
                        self.cphase = P_WALK2;
                    }
                } else if (entries.len() as u64) > self.count.value {
                    // Flush earlier operands' output, then fail (section 5.32 row 12).
                    self.count.value = I_TRAVERSAL_DEPTH as u64;
                    self.count.from_start = true;
                    self.cphase = P_FLUSH_OUT;
                } else {
                    ctx.charge_work(self.count.value)?;
                    self.cphase = P_ACT;
                }
                Ok(())
            }
            Ok(_) => {
                self.cphase = P_ACT;
                Ok(())
            }
            Err(Code::TooLarge) => {
                self.count.value = I_TRAVERSAL_ENTRIES as u64;
                self.count.from_start = true;
                self.cphase = P_FLUSH_OUT;
                Ok(())
            }
            Err(code) => {
                self.diag_cp(ctx, 4, code)?;
                self.next_src();
                Ok(())
            }
        }
    }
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
                self.cur_dest = if self.inputs.operands().len() > 2 || self.dest_is_dir {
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
                            let src = self.inputs.operands().get(self.inputs.index()).map_or(b"".as_slice(), KBytes::as_slice);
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



