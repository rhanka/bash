/// `awk` (spec L14a): CLI parsing, metered operand streaming, resumable rule phases and flush.
#[path = "awk/mod.rs"]
pub(crate) mod core;

use self::core::eval::{rel_bytes, RunLimits, RunOut, Runner, State, WQ_APPEND};
use self::core::{intern_var_name, parse_program, raw_limit, Caps, Program, VAR_FS};
use super::support;
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;
use crate::limits::{I_INPUT_BYTES, I_STRING_LENGTH};
use crate::mem::{Budget, KBytes, KChunks, KVec, MemError};
use ::core::mem::{replace, ManuallyDrop};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "awk", kind: CommandKind::Standard, flags: &["-F", "-v"], start }];
const HELP: &str = "awk - pattern scanning and text processing language\n\nUsage: awk [OPTIONS] 'PROGRAM' [FILE...]\n\nOptions:\n  -F FS      use FS as field separator\n  -v VAR=VAL assign VAL to variable VAR\n      --help display this help and exit\n";

#[derive(Clone, Copy)]
enum Phase { Begin, Open, Records, End, Flush }

struct Owned {
    args: KVec<KBytes>, v_ixs: KVec<u32>, opt_buf: KBytes, line_buf: KBytes,
    read: Option<VfsAccess>, wfile: Option<VfsAccess>, prog: Program, st: State,
}

struct Frame {
    owned: ManuallyDrop<Owned>, phase: Phase, op_ix: usize, gread: Option<VfsAccess>,
    rem_input: u64, max_input: u64, max_str: u64, written: usize, wq_ix: usize, code: i32, err_sent: bool, pend_err: Option<Fail>,
}

impl Frame {
    #[inline(never)]
    fn release_all(&mut self) {
        let o = &mut *self.owned;
        o.args.clear(); o.args.shrink_to_fit(); o.v_ixs.clear(); o.v_ixs.shrink_to_fit();
        for b in [&mut o.opt_buf, &mut o.line_buf] { rel_bytes(b); }
        o.read = None; o.wfile = None; self.gread = None; o.prog.release(); o.st.release();
    }
}

impl CmdFrame for Frame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let mut res = self.step(ctx, outcome);
        if matches!(&res, Err(Fail::RawLimit { .. } | Fail::Work)) && self.pend_err.is_none() && self.wq_ix < self.owned.st.wq.len() {
            // Completed writes stay visible on a typed-limit failure: drain the queue
            // through Phase::Flush first, then re-raise the stored failure.
            self.pend_err = if let Err(e) = res { Some(e) } else { None };
            self.phase = Phase::Flush;
            match self.flush_writes(ctx, None) {
                Ok(Some(p)) => return Ok(p),
                Ok(None) => res = Err(self.pend_err.take().unwrap_or(Fail::Work)),
                Err(e) => { self.pend_err = None; res = Err(e); }
            }
        }
        match res {
            Ok(ref p) if !matches!(p, CmdPoll::Done(_)) => res,
            _ => {
                if matches!(&res, Err(Fail::RawLimit { .. } | Fail::Work)) && !self.err_sent {
                    let o = &*self.owned;
                    if !o.st.out.is_empty() {
                        if !ctx.fiber.out_len_ok(o.st.out.len() as u64) { self.release_all(); return Err(Fail::Output); }
                        if let Err(e) = ctx.stdout(o.st.out.as_slice()) { self.release_all(); return Err(e); }
                    }
                }
                self.release_all();
                res
            }
        }
    }
    fn release(&mut self) { self.release_all(); }
}

fn decode_opt(src: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    out.clear();
    let mut i = 0;
    while i < src.len() {
        if src[i] == b'\\' && i + 1 < src.len() {
            if let Some(c) = match src[i + 1] { b'n' => Some(b'\n'), b't' => Some(b'\t'), b'r' => Some(b'\r'), b'\\' => Some(b'\\'), _ => None } {
                out.try_push(c).map_err(Fail::Mem)?; i += 2; continue;
            }
        }
        out.try_push(src[i]).map_err(Fail::Mem)?; i += 1;
    }
    Ok(())
}

#[inline(never)]
fn err_done(ctx: &mut CmdCtx<'_>, parts: &[&[u8]]) -> Result<CmdPoll, Fail> {
    support::write_stderr_parts(ctx, parts)?;
    Ok(CmdPoll::Done(1))
}

#[inline(never)]
fn parse_cli(
    ctx: &mut CmdCtx<'_>, args: &[KBytes], v_ixs: &mut KVec<u32>,
    fs_arg: &mut Option<(usize, usize)>, prog_ix: &mut usize,
) -> Result<Option<CmdPoll>, Fail> {
    let mut i = 0usize;
    while i < args.len() {
        let w = args[i].as_slice();
        if w == b"-F" || w == b"-v" {
            i += 1; if i >= args.len() { break; }
            if w == b"-F" { *fs_arg = Some((i, 0)); } else { v_ixs.try_push(i as u32).map_err(Fail::Mem)?; }
            i += 1;
        } else if w.starts_with(b"-F") { *fs_arg = Some((i, 2)); i += 1; }
        else if w.starts_with(b"-v") { i += 1; }
        else if w.starts_with(b"--") { return support::unknown_option(ctx, "awk", w).map(Some); }
        else if w.starts_with(b"-") && w.len() > 1 { return support::invalid_bundle_opt(ctx, "awk", &w[1..]).map(Some); }
        else { *prog_ix = i; return Ok(None); }
    }
    support::usage_error(ctx, "awk", b"missing program", 1).map(Some)
}

impl Runner for CmdCtx<'_> {
    fn work(&mut self, u: u64) -> Result<(), Fail> { self.charge_work(u) }
    fn cov(&mut self, f: &str) -> Result<(), Fail> { self.hit_coverage(f) }
    fn norm(&mut self, path: &[u8], out: &mut KBytes) -> Result<(), Fail> {
        let p = self.vfs().resolve(self.cwd(), path).map_err(|_| Fail::Mem(MemError::Ceiling))?;
        out.clear();
        out.try_extend_from_slice(&p).map_err(Fail::Mem)
    }
    fn poll_yield(&mut self) -> bool { CmdCtx::should_yield(self) }
    #[inline(never)]
    fn read_file_sync(&mut self, path: &[u8], max: u64, cap: u64) -> Result<Option<KChunks>, Fail> {
        let mut acc = VfsAccess::read_all_metered(self, path, max).map_err(Fail::Mem)?;
        loop {
            match acc.poll(self, None)? {
                VfsPoll::Pending(CmdPoll::Yield) => continue,
                VfsPoll::Pending(CmdPoll::Host(_)) => return Err(Fail::Work),
                VfsPoll::Pending(_) => return Err(Fail::Work),
                VfsPoll::Ready(Err(Code::TooLarge)) => {
                    return Err(raw_limit(self.live_budget(), b"awk: aggregate input size", cap, true, "maxInputBytes"));
                }
                VfsPoll::Ready(Err(_)) => return Ok(None),
                VfsPoll::Ready(Ok(VfsReply::Bytes(chunks))) => return Ok(Some(chunks)),
                VfsPoll::Ready(Ok(_)) => return Ok(None),
            }
        }
    }
}

#[inline(never)]
fn parse_and_init(ctx: &mut CmdCtx<'_>, b: &Budget, f: &mut Frame, pix: usize, fs_arg: Option<(usize, usize)>) -> Result<Option<CmdPoll>, Fail> {
    let caps = Caps::from_limits(ctx.limits());
    let o = &mut *f.owned;
    if let Err(e) = parse_program(o.args[pix].as_slice(), b, &caps, &mut o.prog, &mut |u| ctx.charge_work(u)) {
        return if let Fail::Arith(m) = e { Ok(Some(err_done(ctx, &[m.as_slice(), b"\n"])?)) } else { Err(e) };
    }
    init_vars(ctx, b, o, pix, fs_arg)?;
    Ok(None)
}

#[inline(never)]
pub(crate) fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(args.as_slice()) { return support::help(ctx, HELP); }
    let b = ctx.live_budget().clone();
    let (mut v_ixs, mut fs_arg, mut pix) = (KVec::new_in(&b), None, 0usize);
    if let Some(p) = parse_cli(ctx, args.as_slice(), &mut v_ixs, &mut fs_arg, &mut pix)? { return Ok(p); }
    let max_input = ctx.limits().vals[I_INPUT_BYTES];
    let mut frame = Frame {
        owned: ManuallyDrop::new(Owned {
            args, v_ixs, opt_buf: KBytes::new_in(&b), line_buf: KBytes::new_in(&b),
            read: None, wfile: None, prog: Program::empty(&b), st: State::idle(&b),
        }),
        phase: Phase::Begin, op_ix: pix + 1, gread: None,
        rem_input: max_input, max_input, max_str: ctx.limits().vals[I_STRING_LENGTH], written: 0, wq_ix: 0, code: 0, err_sent: false, pend_err: None,
    };
    match parse_and_init(ctx, &b, &mut frame, pix, fs_arg) {
        Ok(Some(p)) => { frame.release_all(); Ok(p) }
        Ok(None) => finish_frame(ctx, frame),
        Err(e) => { frame.release_all(); Err(e) }
    }
}

#[inline(never)]
fn init_vars(ctx: &mut CmdCtx<'_>, b: &Budget, o: &mut Owned, pix: usize, fs_arg: Option<(usize, usize)>) -> Result<(), Fail> {
    let op_args = o.args.as_slice().get(pix + 1..).unwrap_or(&[]);
    let lim = RunLimits::from_limits(ctx.limits());
    o.st.init(&o.prog, op_args, ctx.env(), lim)?;
    for &vi in o.v_ixs.as_slice() {
        let raw = o.args[vi as usize].as_slice();
        if let Some(eq) = raw.iter().position(|&c| c == b'=') {
            decode_opt(&raw[eq + 1..], &mut o.opt_buf)?;
            let vid = intern_var_name(&mut o.prog, &raw[..eq], b)?;
            o.st.set_var_bytes(vid as usize, o.opt_buf.as_slice())?;
        }
    }
    if let Some((fi, off)) = fs_arg {
        decode_opt(&o.args[fi].as_slice()[off..], &mut o.opt_buf)?;
        o.st.set_var_bytes(VAR_FS, o.opt_buf.as_slice())?;
    }
    Ok(())
}

impl Frame {
    #[inline(never)]
    fn input_limit(&self, b: &Budget) -> Fail {
        raw_limit(b, b"awk: aggregate input size", self.max_input, true, "maxInputBytes")
    }
    #[inline(never)]
    fn open_step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
        let o = &mut *self.owned;
        if self.op_ix >= o.args.len() { o.st.blk_ix = 0; self.phase = Phase::End; return Ok(None); }
        let r = match o.read.as_mut() {
            Some(r) => r,
            None => {
                if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
                o.read.insert(VfsAccess::read_all_metered(ctx, o.args[self.op_ix].as_slice(), self.rem_input).map_err(Fail::Mem)?)
            }
        };
        match r.poll(ctx, outcome.take())? {
            VfsPoll::Pending(p) => Ok(Some(p)),
            VfsPoll::Ready(res) => {
                o.read = None;
                match res {
                    Ok(VfsReply::Bytes(chunks)) => {
                        self.rem_input = self.rem_input.saturating_sub(chunks.len());
                        o.st.set_main_source(chunks);
                        o.st.set_filename(o.args[self.op_ix].as_slice())?;
                        self.op_ix += 1; self.phase = Phase::Records;
                        Ok(None)
                    }
                    Err(Code::TooLarge) => Err(self.input_limit(&ctx.live_budget())),
                    Err(_) => {
                        // Keep the writes this run already queued, drop the AWK stdout.
                        let parts = [b"awk: ".as_slice(), o.args[self.op_ix].as_slice(), b": No such file or directory\n"];
                        o.st.out.clear(); o.st.err_msg.clear();
                        for s in parts { o.st.err_msg.try_extend_from_slice(s).map_err(Fail::Mem)?; }
                        self.code = 1; self.phase = Phase::Flush;
                        Ok(None)
                    }
                    _ => Ok(Some(CmdPoll::Done(1))),
                }
            }
        }
    }
    #[inline(never)]
    fn records_step(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Fail> {
        let (b, max_s, cov_on) = (ctx.live_budget().clone(), self.max_str, ctx.coverage_enabled());
        let o = &mut *self.owned;
        o.st.rem_input = self.rem_input;
        let res = (|| -> Result<bool, Fail> {
            if o.st.mid_record {
                if matches!(o.st.resume_record(&o.prog, ctx, cov_on)?, RunOut::Yield) { return Ok(false); }
                if o.st.err_code != 0 || o.st.exiting { return Ok(true); }
                if o.st.next_file { o.st.next_file = false; return Ok(true); }
            }
            loop {
                if ctx.should_yield() { return Ok(false); }
                if !o.st.main_next(&mut o.line_buf, ctx)? { return Ok(true); }
                if (o.line_buf.len() as u64) > max_s {
                    return Err(raw_limit(&b, b"awk: string length", max_s, true, "maxStringLength"));
                }
                let out = o.st.step_record(&o.prog, o.line_buf.as_slice(), ctx, cov_on)?;
                o.line_buf.clear();
                if matches!(out, RunOut::Yield) { return Ok(false); }
                if o.st.err_code != 0 || o.st.exiting { return Ok(true); }
                if o.st.next_file { o.st.next_file = false; return Ok(true); }
            }
        })();
        let done = match res {
            Ok(false) => Ok(false),
            Ok(true) => {
                if o.st.err_code != 0 { self.code = o.st.err_code; self.phase = Phase::Flush; }
                else if o.st.exiting { self.code = o.st.exit_code; o.st.exiting = false; o.st.blk_ix = 0; self.phase = Phase::End; }
                else if self.op_ix <= o.args.len() { self.phase = Phase::Open; }
                else { o.st.blk_ix = 0; self.phase = Phase::End; }
                Ok(true)
            }
            Err(e) => Err(e),
        };
        self.rem_input = o.st.rem_input;
        done
    }
    /// Polls one suspended explicit-file open. Queued writes drain first so the read
    /// sees them; the accepted bytes debit the shared input budget before decoding.
    #[inline(never)]
    fn pend_step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
        if self.owned.wfile.is_some() || self.wq_ix < self.owned.st.wq.len() {
            if let Some(p) = self.flush_writes(ctx, outcome.take())? { return Ok(Some(p)); }
        }
        if self.gread.is_none() {
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            let path = self.owned.st.gl_norm.as_slice();
            self.gread = Some(VfsAccess::read_all_metered(ctx, path, self.rem_input).map_err(Fail::Mem)?);
        }
        let b = ctx.live_budget().clone();
        match self.gread.as_mut().map_or(Ok(VfsPoll::Ready(Err(Code::Io))), |r| r.poll(ctx, outcome.take()))? {
            VfsPoll::Pending(p) => Ok(Some(p)),
            VfsPoll::Ready(res) => {
                self.gread = None;
                let o = &mut *self.owned;
                o.st.pend_open = false;
                match res {
                    Ok(VfsReply::Bytes(chunks)) => {
                        self.rem_input = self.rem_input.saturating_sub(chunks.len());
                        let norm = replace(&mut o.st.gl_norm, KBytes::new_in(&b));
                        let r = o.st.install_cursor(norm.as_slice(), chunks);
                        o.st.gl_norm = norm;
                        r?;
                        o.st.open_failed = false;
                        Ok(None)
                    }
                    Err(Code::TooLarge) => Err(self.input_limit(&b)),
                    _ => { o.st.open_failed = true; Ok(None) }
                }
            }
        }
    }
    /// Applies the queued redirect writes, one `VfsAccess` at a time. A write that the
    /// VFS refuses is dropped: the statement itself has already succeeded.
    #[inline(never)]
    fn flush_writes(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<Option<CmdPoll>, Fail> {
        loop {
            if self.owned.wfile.is_none() {
                let access = {
                    let o = &*self.owned;
                    let Some(&entry) = o.st.wq.get(self.wq_ix) else { return Ok(None) };
                    let start = (entry as u32 & !WQ_APPEND) as usize;
                    // Writes are queued in one append-only buffer, so each slice ends
                    // where the next one starts.
                    let end = o.st.wq.get(self.wq_ix + 1).map_or(o.st.wbuf.len(), |n| (*n as u32 & !WQ_APPEND) as usize);
                    let data = o.st.wbuf.as_slice().get(start..end).unwrap_or_default();
                    let path = o.st.targets[(entry >> 32) as usize].as_slice();
                    VfsAccess::write_all(ctx, path, data, entry as u32 & WQ_APPEND != 0, true, None, None).map_err(Fail::Mem)?
                };
                self.owned.wfile = Some(access);
            }
            let Some(r) = self.owned.wfile.as_mut() else { return Ok(None) };
            match r.poll(ctx, outcome.take())? {
                VfsPoll::Pending(p) => return Ok(Some(p)),
                VfsPoll::Ready(reply) => { self.owned.wfile = None; self.wq_ix += 1; drop(reply); }
            }
        }
    }
    #[inline(never)]
    fn step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let (b, cov_on) = (ctx.live_budget().clone(), ctx.coverage_enabled());
        loop {
            if self.owned.st.pend_open {
                if let Some(p) = self.pend_step(ctx, outcome.take())? { return Ok(p); }
                continue;
            }
            match self.phase {
                Phase::Begin => {
                    let o = &mut *self.owned;
                    o.st.rem_input = self.rem_input;
                    if matches!(o.st.run_blocks(&o.prog, o.prog.begins.as_slice(), ctx, cov_on)?, RunOut::Yield) {
                        self.rem_input = o.st.rem_input;
                        if o.st.pend_open { continue; }
                        return Ok(CmdPoll::Yield);
                    }
                    self.rem_input = o.st.rem_input;
                    if o.st.err_code != 0 { self.code = o.st.err_code; self.phase = Phase::Flush; }
                    else if o.st.exiting {
                        self.code = o.st.exit_code;
                        if o.prog.ends.is_empty() { self.phase = Phase::Flush; }
                        else { o.st.exiting = false; o.st.blk_ix = 0; self.phase = Phase::End; }
                    } else if o.prog.rules.is_empty() && o.prog.ends.is_empty() { self.code = 0; self.phase = Phase::Flush; }
                    else if self.op_ix < o.args.len() { self.phase = Phase::Open; }
                    else {
                        let mut cur = replace(ctx.stdin(), KChunks::new_in(&b));
                        if cur.len() > self.rem_input { drop(cur); return Err(self.input_limit(&b)); }
                        self.rem_input -= cur.len(); o.st.set_main_source(cur); self.phase = Phase::Records;
                    }
                }
                Phase::Open => {
                    // Source reads see completed writes: drain queued redirects first.
                    if self.owned.wfile.is_some() || self.wq_ix < self.owned.st.wq.len() {
                        if let Some(p) = self.flush_writes(ctx, outcome.take())? { return Ok(p); }
                    }
                    if let Some(p) = self.open_step(ctx, outcome.take())? { return Ok(p); }
                }
                Phase::Records => if !self.records_step(ctx)? {
                    if self.owned.st.pend_open { continue; }
                    return Ok(CmdPoll::Yield);
                },
                Phase::End => {
                    let o = &mut *self.owned;
                    o.st.rem_input = self.rem_input;
                    if matches!(o.st.run_blocks(&o.prog, o.prog.ends.as_slice(), ctx, cov_on)?, RunOut::Yield) {
                        self.rem_input = o.st.rem_input;
                        if o.st.pend_open { continue; }
                        return Ok(CmdPoll::Yield);
                    }
                    self.rem_input = o.st.rem_input;
                    self.code = if o.st.err_code != 0 { o.st.err_code } else { o.st.exit_code };
                    self.phase = Phase::Flush;
                }
                Phase::Flush => {
                    if let Some(p) = self.flush_writes(ctx, outcome.take())? { return Ok(p); }
                    let o = &*self.owned;
                    if !self.err_sent {
                        if !ctx.fiber.out_len_ok(o.st.out.len() as u64) || !ctx.fiber.out_len_ok(o.st.err_msg.len() as u64) { return Err(Fail::Output); }
                        if !o.st.err_msg.is_empty() { ctx.stderr(o.st.err_msg.as_slice())?; }
                        self.err_sent = true;
                    }
                    while self.written < o.st.out.len() {
                        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                        let end = self.written.saturating_add(BYTE_CHUNK).min(o.st.out.len());
                        ctx.stdout(&o.st.out.as_slice()[self.written..end])?;
                        self.written = end;
                    }
                    return match self.pend_err.take() { Some(e) => Err(e), None => Ok(CmdPoll::Done(self.code)) };
                }
            }
        }
    }
}
