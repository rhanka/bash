//! Shared support helpers and resumable input acquisition for leaf commands (spec L9b-1 §4.2).
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::{KBox, KBytes, KChunks, MemError};

mod count;
pub(crate) mod cut_list;
pub(crate) mod cut_ops;
pub(crate) mod date_parse;
pub(crate) mod fs_err;
mod inputs;
pub(crate) mod lines;
pub(crate) mod mode_fmt;
pub(crate) mod slice;
mod slice_opts;
mod slice_scan;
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

pub(super) fn write_stderr_parts(ctx: &mut CmdCtx<'_>, parts: &[&[u8]]) -> Result<(), Fail> {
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
    let len = match rest.utf8_chunks().next() {
        Some(chunk) if !chunk.valid().is_empty() => chunk.valid().chars().next().map_or(1, char::len_utf8),
        _ => 1.min(rest.len()),
    };
    invalid_short(ctx, cmd, rest.get(..len).unwrap_or(rest))
}

/// Status `status` with `<cmd>: <text>\n` on stderr.
pub(crate) fn usage_error(ctx: &mut CmdCtx<'_>, cmd: &str, text: &[u8], status: i32) -> Result<CmdPoll, Fail> {
    write_stderr_parts(ctx, &[cmd.as_bytes(), b": ", text, b"\n"])?;
    Ok(CmdPoll::Done(status))
}

fn push_u64_bytes(out: &mut KBytes, mut n: u64) -> Result<(), MemError> {
    let (mut buf, mut i) = ([0u8; 20], 20);
    loop { i -= 1; buf[i] = b'0' + (n % 10) as u8; n /= 10; if n == 0 { break; } }
    out.try_extend_from_slice(&buf[i..])
}

/// `Fail::CmdLimit` with the text `<cmd>: <what> limit exceeded (<n>)`, or `(<n> bytes)` when `bytes`.
pub(crate) fn limit(ctx: &CmdCtx<'_>, cmd: &str, what: &str, n: u64, bytes: bool, limit: &'static str) -> Fail {
    let mut text = KBytes::new_in(ctx.live_budget());
    let res = (|| {
        for s in [cmd.as_bytes(), b": ", what.as_bytes(), b" limit exceeded ("] { text.try_extend_from_slice(s)?; }
        push_u64_bytes(&mut text, n)?;
        if bytes { text.try_extend_from_slice(b" bytes")?; }
        text.try_push(b')')
    })();
    match res {
        Ok(()) => { if text.len() > 96 { text.truncate(96); } Fail::CmdLimit { text, limit } }
        Err(err) => Fail::Mem(err),
    }
}

/// The rule-5 output cap for `len` bytes of `cmd` output: the smaller of the
/// output-size and string-length limits, then the fiber output-length check.
pub(crate) fn check_out_cap(ctx: &CmdCtx<'_>, cmd: &str, len: u64) -> Result<(), Fail> {
    let (max_out, max_str) = (ctx.limits().vals[I_OUTPUT_SIZE], ctx.limits().vals[I_STRING_LENGTH]);
    let (cap, lim) = if max_out <= max_str { (max_out, "maxOutputSize") } else { (max_str, "maxStringLength") };
    if len > cap { return Err(limit(ctx, cmd, "output size", cap, true, lim)); }
    if !ctx.fiber.out_len_ok(len) { return Err(Fail::Output); }
    Ok(())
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
mod tests_slice;
#[cfg(test)]
mod tests_wc;
