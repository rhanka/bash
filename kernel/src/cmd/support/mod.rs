//! Shared support helpers and resumable input acquisition for leaf commands (spec L9b-1 §4.2).
use super::{dyn_frame, CmdCtx, CmdFrame, CmdPoll};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::mem::{KBox, KBytes, MemError};

mod inputs;
#[allow(unused_imports)]
pub(crate) use inputs::{Dash, Input, Inputs};

/// `true` when one argument is exactly `--help`.
pub(crate) fn wants_help(args: &[KBytes]) -> bool {
    args.iter().any(|arg| arg.as_slice() == b"--help")
}

const HELP_DICT: &[u8] = b"\n\nUsage: \0\n\nOptions:\n  -\0\n      --help\0display this help and exit\n\0environment\0OPTION\0basename\0SUFFIX\0remove \0NAME\0 from \0        \0";

struct HelpFrame { data: &'static [u8], packed: bool, pos: usize, tok_off: usize }

impl CmdFrame for HelpFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        flush_help(ctx, self.data, self.packed, &mut self.pos, &mut self.tok_off)
    }
}

fn dict_entry(idx: u8) -> &'static [u8] {
    let mut cur = 0u8;
    let mut start = 0usize;
    for (i, &b) in HELP_DICT.iter().enumerate() {
        if b == 0 {
            if cur == idx { return HELP_DICT.get(start..i).unwrap_or(b""); }
            cur = cur.saturating_add(1);
            start = i.saturating_add(1);
        }
    }
    b""
}

fn help_len(data: &[u8], packed: bool) -> u64 {
    if !packed { return data.len() as u64; }
    let mut total = 0u64;
    for &b in data {
        let add = if b >= 0x80 { dict_entry(b & 0x7f).len() } else { 1 };
        total = total.saturating_add(add as u64);
    }
    total
}

fn flush_help(ctx: &mut CmdCtx<'_>, data: &[u8], packed: bool, pos: &mut usize, tok_off: &mut usize) -> Result<CmdPoll, Fail> {
    let mut chunk = [0u8; BYTE_CHUNK];
    while *pos < data.len() {
        if ctx.should_yield() { return Ok(CmdPoll::Yield); }
        let mut n = 0usize;
        while n < BYTE_CHUNK {
            let Some(&b) = data.get(*pos) else { break; };
            if packed && b >= 0x80 {
                let tok = dict_entry(b & 0x7f);
                let rest = tok.get(*tok_off..).unwrap_or(b"");
                let Some(dst) = chunk.get_mut(n..) else { break; };
                let mut copied = 0usize;
                for (d, s) in dst.iter_mut().zip(rest.iter()) {
                    *d = *s;
                    copied = copied.saturating_add(1);
                }
                n = n.saturating_add(copied);
                *tok_off = tok_off.saturating_add(copied);
                if *tok_off >= tok.len() {
                    *pos = pos.saturating_add(1);
                    *tok_off = 0;
                }
            } else {
                if let Some(slot) = chunk.get_mut(n) { *slot = b; }
                n = n.saturating_add(1);
                *pos = pos.saturating_add(1);
            }
        }
        if n == 0 { break; }
        if let Some(out) = chunk.get(..n) { ctx.stdout(out)?; }
    }
    Ok(CmdPoll::Done(0))
}

fn emit_help(ctx: &mut CmdCtx<'_>, data: &'static [u8], packed: bool) -> Result<CmdPoll, Fail> {
    let total = help_len(data, packed);
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }
    if total == 0 { return Ok(CmdPoll::Done(0)); }
    let (mut pos, mut tok_off) = (0usize, 0usize);
    let poll = flush_help(ctx, data, packed, &mut pos, &mut tok_off)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let frame = KBox::try_new_in(HelpFrame { data, packed, pos, tok_off }, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(frame));
    }
    Ok(poll)
}

/// Writes a help text of section 5.9 to stdout under rule 5 and returns `CmdPoll::Done(0)`.
pub(crate) fn help(ctx: &mut CmdCtx<'_>, text: &'static str) -> Result<CmdPoll, Fail> {
    emit_help(ctx, text.as_bytes(), false)
}

/// Writes a dictionary-packed help byte slice to stdout under rule 5 and returns `CmdPoll::Done(0)`.
pub(crate) fn help_packed(ctx: &mut CmdCtx<'_>, packed: &'static [u8]) -> Result<CmdPoll, Fail> {
    emit_help(ctx, packed, true)
}

pub(super) fn write_stderr_parts(ctx: &mut CmdCtx<'_>, parts: &[&[u8]]) -> Result<(), Fail> {
    let mut total: u64 = 0;
    for part in parts {
        total = total.checked_add(part.len() as u64).ok_or(Fail::Output)?;
    }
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
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 { break; }
    }
    out.try_extend_from_slice(&buf[i..])
}

/// `Fail::CmdLimit` with the text `<cmd>: <what> limit exceeded (<n>)`, or `(<n> bytes)` when `bytes`.
pub(crate) fn limit(ctx: &CmdCtx<'_>, cmd: &str, what: &str, n: u64, bytes: bool, limit: &'static str) -> Fail {
    let mut text = KBytes::new_in(ctx.live_budget());
    let res = (|| {
        text.try_extend_from_slice(cmd.as_bytes())?;
        text.try_extend_from_slice(b": ")?;
        text.try_extend_from_slice(what.as_bytes())?;
        text.try_extend_from_slice(b" limit exceeded (")?;
        push_u64_bytes(&mut text, n)?;
        if bytes { text.try_extend_from_slice(b" bytes")?; }
        text.try_push(b')')
    })();
    match res {
        Ok(()) => {
            if text.len() > 96 { text.truncate(96); }
            Fail::CmdLimit { text, limit }
        }
        Err(err) => Fail::Mem(err),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_cmds;
