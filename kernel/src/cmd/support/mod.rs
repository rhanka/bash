//! Shared support helpers and resumable input acquisition for leaf commands (spec L9b-1 §4.2).
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::fs::Code;
use crate::mem::{KBox, KBytes, KChunks, MemError};

mod count;
pub(crate) mod cut_list;
pub(crate) mod fields;
pub(crate) mod cut_ops;
pub(crate) mod date_parse;
pub(crate) mod fs_err;
pub(crate) mod hashsum_line;
pub(crate) mod hashsum_digest;
pub(crate) mod hashsum_verify;
pub(crate) mod hashsum_check;
pub(crate) mod hashsum_data;
mod inputs;
pub(crate) mod lines;
pub(crate) mod mode_fmt;
pub(crate) mod slice;
mod slice_opts;
mod slice_scan;
pub(crate) mod tabs;
pub(crate) mod utf8;
pub(crate) mod wc_fmt;
#[allow(unused_imports)]
pub(crate) use count::{parse_count, Count};
#[allow(unused_imports)]
pub(crate) use inputs::{Dash, Input, Inputs};
pub(crate) use slice::{cp_frame, run_slice, SliceFrame};

/// `true` when one argument is exactly `--help`.
pub(crate) fn wants_help(args: &[KBytes]) -> bool {
    args.iter().any(|arg| arg.as_slice() == b"--help")
}

struct HelpFrame { text: &'static [u8], written: usize }
impl CmdFrame for HelpFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> { flush_slice(ctx, self.text, &mut self.written) }
}

fn flush_slice(ctx: &mut CmdCtx<'_>, data: &[u8], written: &mut usize) -> Result<CmdPoll, Fail> {
    while *written < data.len() {
        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
        let end = written.saturating_add(BYTE_CHUNK).min(data.len());
        if let Some(chunk) = data.get(*written..end) { ctx.stdout(chunk)?; }
        *written = end;
    }
    Ok(CmdPoll::Done(0))
}

/// Flushes `data` to stdout in `BYTE_CHUNK` pieces, yielding on `ctx.should_yield()`.
pub(crate) fn flush_chunks(ctx: &mut CmdCtx<'_>, data: &KChunks, written: &mut u64) -> Result<CmdPoll, Fail> {
    let mut buf = [0u8; BYTE_CHUNK];
    while *written < data.len() {
        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
        let n = data.read_at(*written, &mut buf);
        if n == 0 { break; }
        if let Some(chunk) = buf.get(..n) { ctx.stdout(chunk)?; }
        *written = written.saturating_add(n as u64);
    }
    Ok(CmdPoll::Done(0))
}

pub(crate) fn slice_loc(args: &[KBytes], loc: Option<(usize, usize)>) -> &[u8] {
    loc.and_then(|(si, so)| args.get(si).and_then(|a| a.get(so..))).unwrap_or(b"")
}

pub(crate) fn fmt_u64(mut n: u64, buf: &mut [u8; 20]) -> &[u8] {
    let mut i = buf.len();
    loop {
        i = i.saturating_sub(1);
        if let Some(slot) = buf.get_mut(i) { *slot = b'0' + (n % 10) as u8; }
        n /= 10;
        if n == 0 { break; }
    }
    buf.get(i..).unwrap_or(b"0")
}

/// Writes a help text of section 5.9 to stdout under rule 5 and returns `CmdPoll::Done(0)`.
pub(crate) fn help(ctx: &mut CmdCtx<'_>, text: &'static str) -> Result<CmdPoll, Fail> {
    let bytes = text.as_bytes();
    ctx.charge_work((bytes.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(bytes.len() as u64) { return Err(Fail::Output); }
    let mut written = 0;
    let poll = flush_slice(ctx, bytes, &mut written)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let frame = KBox::try_new_in(HelpFrame { text: bytes, written }, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(frame));
    }
    Ok(poll)
}

pub(crate) fn write_stderr_parts(ctx: &mut CmdCtx<'_>, parts: &[&[u8]]) -> Result<(), Fail> {
    let total = parts.iter().try_fold(0u64, |acc, p| acc.checked_add(p.len() as u64)).ok_or(Fail::Output)?;
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }
    for part in parts { ctx.stderr(part)?; }
    Ok(())
}

fn invalid_short(ctx: &mut CmdCtx<'_>, cmd: &str, opt: &[u8]) -> Result<CmdPoll, Fail> {
    write_stderr_parts(ctx, &[cmd.as_bytes(), b": invalid option -- '", opt, b"'\n"])?;
    Ok(CmdPoll::Done(1))
}

/// Status 1 with `<cmd>: unrecognized option '<word>'\n` when `word` starts with `--`, else with
/// `<cmd>: invalid option -- '<word without its first byte>'\n` (a bundle scanner passes `[b'-', ..X]`).
pub(crate) fn unknown_option(ctx: &mut CmdCtx<'_>, cmd: &str, word: &[u8]) -> Result<CmdPoll, Fail> {
    if word.starts_with(b"--") {
        write_stderr_parts(ctx, &[cmd.as_bytes(), b": unrecognized option '", word, b"'\n"])?;
        Ok(CmdPoll::Done(1))
    } else {
        invalid_short(ctx, cmd, word.get(1..).unwrap_or(b""))
    }
}

/// Reports the offending UTF-8 scalar or single invalid byte `X` at the head of `rest` in a short-option bundle.
pub(crate) fn invalid_bundle_opt(ctx: &mut CmdCtx<'_>, cmd: &str, rest: &[u8]) -> Result<CmdPoll, Fail> {
    let len = utf8::next_char_len(rest);
    invalid_short(ctx, cmd, rest.get(..len).unwrap_or(rest))
}

/// Status 1 for an unreadable operand: `<cmd>: EISDIR: illegal operation on a directory, read '<path>'\n`
/// for a directory, else `<cmd>: ENOENT: no such file or directory, open '<path>'\n`, where
/// `<path>` is `operand` resolved against the cwd (or the operand itself when resolution fails).
pub(crate) fn input_error(ctx: &mut CmdCtx<'_>, cmd: &str, operand: &[u8], code: Code) -> Result<CmdPoll, Fail> {
    let resolved = ctx.vfs().resolve(ctx.cwd(), operand).unwrap_or_else(|_| {
        let mut v = KBytes::new_in(ctx.live_budget());
        let _ = v.try_extend_from_slice(operand);
        v
    });
    let head: &[u8] = if code == Code::IsDirectory {
        b": EISDIR: illegal operation on a directory, read '"
    } else {
        b": ENOENT: no such file or directory, open '"
    };
    write_stderr_parts(ctx, &[cmd.as_bytes(), head, resolved.as_slice(), b"'\n"])?;
    Ok(CmdPoll::Done(1))
}

/// Fails with the output-size limit when `len` exceeds the smaller of the output and string caps.
pub(crate) fn check_out_cap(ctx: &CmdCtx<'_>, cmd: &str, len: u64) -> Result<(), Fail> {
    let (out_cap, str_cap) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
    let (cap, cname) = if out_cap <= str_cap { (out_cap, "maxOutputSize") } else { (str_cap, "maxStringLength") };
    if len > cap { return Err(limit(ctx, cmd, "output size", cap, true, cname)); }
    Ok(())
}

/// `check_out_cap` plus the fiber output-length limit, for incremental checks while building output.
pub(crate) fn check_out_len(ctx: &CmdCtx<'_>, cmd: &str, len: u64) -> Result<(), Fail> {
    check_out_cap(ctx, cmd, len)?;
    if !ctx.fiber.out_len_ok(len) { return Err(Fail::Output); }
    Ok(())
}

/// JS `parseInt(s, 10)` over bytes: skip ASCII whitespace, an optional sign, then digits.
/// The magnitude saturates at `i64::MAX`; `None` when no digit follows the sign.
pub(crate) fn parse_js_int(s: &[u8]) -> Option<i64> {
    let mut i = 0usize;
    while matches!(s.get(i), Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)) { i = i.saturating_add(1); }
    let neg = matches!(s.get(i), Some(b'-'));
    if matches!(s.get(i), Some(b'-' | b'+')) { i = i.saturating_add(1); }
    let mut v: u64 = 0;
    let mut any = false;
    while let Some(&b) = s.get(i) {
        if !b.is_ascii_digit() { break; }
        any = true;
        v = v.saturating_mul(10).saturating_add(u64::from(b - b'0'));
        i = i.saturating_add(1);
    }
    if !any { return None; }
    let capped = v.min(i64::MAX as u64);
    Some(if neg { -(capped as i64) } else { capped as i64 })
}

/// Status `status` with `<cmd>: <text>\n` on stderr.
pub(crate) fn usage_error(ctx: &mut CmdCtx<'_>, cmd: &str, text: &[u8], status: i32) -> Result<CmdPoll, Fail> {
    write_stderr_parts(ctx, &[cmd.as_bytes(), b": ", text, b"\n"])?;
    Ok(CmdPoll::Done(status))
}

fn push_u64_bytes(out: &mut KBytes, n: u64) -> Result<(), MemError> {
    let mut buf = [0u8; 20];
    out.try_extend_from_slice(fmt_u64(n, &mut buf))
}

#[inline(never)]
pub(crate) fn push_cp_utf8(out: &mut KBytes, cp: u32) -> Result<(), MemError> {
    let mut buf = [0u8; 4];
    out.try_extend_from_slice(char::from_u32(cp).unwrap_or('\u{fffd}').encode_utf8(&mut buf).as_bytes())
}

/// Builds `Fail::RawLimit` (`raw = true`) or `Fail::CmdLimit` with `<head>: <what> limit exceeded (<n>[ bytes])`.
#[inline(never)]
pub(crate) fn build_limit(
    budget: &crate::mem::Budget,
    head: &[u8],
    what: &[u8],
    n: u64,
    bytes: bool,
    limit: &'static str,
    raw: bool,
) -> Fail {
    let mut text = KBytes::new_in(budget);
    let res = (|| {
        for s in [head, b": ", what, b" limit exceeded ("] { text.try_extend_from_slice(s)?; }
        push_u64_bytes(&mut text, n)?;
        if bytes { text.try_extend_from_slice(b" bytes")?; }
        text.try_push(b')')
    })();
    match res {
        Ok(()) if raw => Fail::RawLimit { text, limit },
        Ok(()) => { if text.len() > 96 { text.truncate(96); } Fail::CmdLimit { text, limit } }
        Err(err) => Fail::Mem(err),
    }
}

/// `Fail::CmdLimit` with the text `<cmd>: <what> limit exceeded (<n>)`, or `(<n> bytes)` when `bytes`.
pub(crate) fn limit(ctx: &CmdCtx<'_>, cmd: &str, what: &str, n: u64, bytes: bool, limit: &'static str) -> Fail {
    build_limit(ctx.live_budget(), cmd.as_bytes(), what.as_bytes(), n, bytes, limit, false)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_cmds;
#[cfg(test)]
mod tests_count;
#[cfg(test)]
mod tests_cut;
#[cfg(test)]
mod tests_hashsum;
#[cfg(test)]
mod tests_hashsum_opts;
#[cfg(test)]
mod tests_hashsum_check;
#[cfg(test)]
mod tests_slice;
#[cfg(test)]
mod tests_wc;
