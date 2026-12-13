//! Shared change-range grouping, label quoting, and resumable diff renderers.
use super::super::support;
use super::super::{CmdCtx, CmdPoll};
use super::edit::{chg_at, chg_count};
use super::input::{charge_bytes, DiffSide, STEP_BYTES};
use crate::fiber::Fail;
use crate::mem::{Budget, KChunks, KVec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Style { Normal, Unified, Context }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct RenderOpts {
    pub style: Style,
    pub brief: bool,
    pub report_identical: bool,
    pub equal: bool,
}

fn append_out(ctx: &CmdCtx<'_>, out: &mut KChunks, data: &[u8]) -> Result<(), Fail> {
    if data.is_empty() { return Ok(()); }
    let next = out.len().checked_add(data.len() as u64).ok_or(Fail::Output)?;
    support::check_out_len(ctx, "diff", next)?;
    out.try_append(data)?;
    Ok(())
}

/// Returns `true` when `label` contains `"`, ASCII control (`0x00..=0x1F`, `0x7F`), or ECMAScript whitespace.
pub(crate) fn needs_quote(label: &[u8]) -> bool {
    for chunk in label.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '"' || c <= '\u{001F}' || c == '\u{007F}' || c == ' '
                || matches!(c, '\u{00A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}'
                    | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
            { return true; }
        }
    }
    false
}

fn emit_label_step(
    ctx: &mut CmdCtx<'_>, out: &mut KChunks, op: &[u8], allow_quote: bool, pos: &mut usize, quoted: &mut Option<bool>,
) -> Result<bool, Fail> {
    let q = match *quoted {
        Some(q) => q,
        None => {
            if ctx.should_yield() { return Ok(false); }
            let q = allow_quote && needs_quote(op);
            if q { append_out(ctx, out, b"\"")?; }
            *quoted = Some(q);
            if op.is_empty() {
                if q { append_out(ctx, out, b"\"")?; }
                ctx.charge_work(1)?;
                ctx.fiber.burn_ticks(1);
                return Ok(true);
            }
            q
        }
    };
    while *pos < op.len() {
        if ctx.should_yield() { return Ok(false); }
        let end = (*pos + STEP_BYTES).min(op.len());
        let slice = &op[*pos..end];
        charge_bytes(ctx, slice.len())?;
        if !q {
            append_out(ctx, out, slice)?;
        } else {
            let (mut buf, mut len) = ([0u8; 512], 0usize);
            for &b in slice {
                if len + 4 > buf.len() { append_out(ctx, out, &buf[..len])?; len = 0; }
                match b {
                    b'"' | b'\\' => { buf[len] = b'\\'; buf[len + 1] = b; len += 2; }
                    b'\t' => { buf[len] = b'\\'; buf[len + 1] = b't'; len += 2; }
                    b'\n' => { buf[len] = b'\\'; buf[len + 1] = b'n'; len += 2; }
                    b'\r' => { buf[len] = b'\\'; buf[len + 1] = b'r'; len += 2; }
                    0x00..=0x1F | 0x7F => {
                        buf[len] = b'\\'; buf[len + 1] = b'0' + (b >> 6);
                        buf[len + 2] = b'0' + ((b >> 3) & 7); buf[len + 3] = b'0' + (b & 7);
                        len += 4;
                    }
                    _ => { buf[len] = b; len += 1; }
                }
            }
            append_out(ctx, out, &buf[..len])?;
        }
        *pos = end;
    }
    if q { append_out(ctx, out, b"\"")?; }
    Ok(true)
}

fn push_bytes(buf: &mut [u8; 96], pos: &mut usize, s: &[u8]) {
    let end = (*pos + s.len()).min(buf.len());
    let take = end - *pos;
    buf[*pos..end].copy_from_slice(&s[..take]);
    *pos = end;
}

fn push_u64(buf: &mut [u8; 96], pos: &mut usize, n: u64) {
    let mut tmp = [0u8; 20];
    push_bytes(buf, pos, support::fmt_u64(n, &mut tmp));
}

fn push_range(buf: &mut [u8; 96], pos: &mut usize, lo: u64, hi: u64, unified: bool, ctx_zero: bool) {
    let cnt = hi.saturating_sub(lo);
    if cnt == 0 {
        push_u64(buf, pos, if ctx_zero { 0 } else { lo });
        if unified { push_bytes(buf, pos, b",0"); }
        return;
    }
    push_u64(buf, pos, lo + 1);
    if cnt > 1 {
        push_bytes(buf, pos, b",");
        push_u64(buf, pos, if unified { cnt } else { hi });
    }
}
