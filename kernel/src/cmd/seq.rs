use super::{
    dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes,
    KChunks, KVec, Outcome,
};
use crate::limits::{I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::num::{f64_to_js_string, fmt_f64_fixed, parse_f64_prefix};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "seq",
    kind: CommandKind::Standard,
    flags: &["-w", "-s"],
    start,
}];

fn quoted_error(ctx: &mut CmdCtx<'_>, prefix: &[u8], word: &[u8]) -> Result<CmdPoll, Fail> {
    let mut msg = KBytes::with_capacity_in(prefix.len() + word.len() + 2, ctx.live_budget())?;
    msg.try_extend_from_slice(prefix)?;
    msg.try_extend_from_slice(word)?;
    msg.try_push(b'\'')?;
    support::usage_error(ctx, "seq", &msg, 1)
}

/// Digits after the `.` in a JS number string (digits after an exponent do
/// not count; no `.` counts 0).
fn decimals_of(value: f64, ctx: &CmdCtx<'_>) -> Result<usize, Fail> {
    let text = f64_to_js_string(value, ctx.live_budget())
        .map_err(|err| Fail::Mem(err.into_mem_error()))?;
    let bytes = text.as_str().as_bytes();
    let Some(dot) = bytes.iter().position(|&b| b == b'.') else { return Ok(0) };
    let rest = bytes.get(dot + 1..).unwrap_or(b"");
    let end = rest.iter().position(|&b| b == b'e' || b == b'E').unwrap_or(rest.len());
    Ok(end)
}

fn int_digits(bytes: &[u8]) -> usize {
    let sign = usize::from(matches!(bytes.first(), Some(&b'-') | Some(&b'+')));
    let whole = bytes.iter().position(|&b| b == b'.').unwrap_or(bytes.len());
    whole.saturating_sub(sign)
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget().clone();
    let mut equal_width = false;
    let mut sep_loc: Option<(usize, usize)> = None;
    let mut operands: KVec<usize> = KVec::new_in(&budget);
    let mut after_dd = false;
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if !after_dd {
            if w == b"--" {
                after_dd = true;
                i += 1;
                continue;
            }
            if w == b"-w" {
                equal_width = true;
                i += 1;
                continue;
            }
            if w == b"-s" && i + 1 < args.len() {
                sep_loc = Some((i + 1, 0));
                i += 2;
                continue;
            }
            if w.len() > 2 && w.starts_with(b"-s") {
                sep_loc = Some((i, 2));
                i += 1;
                continue;
            }
        }
        operands.try_push(i)?;
        i += 1;
    }
    if operands.is_empty() {
        return support::usage_error(ctx, "seq", b"missing operand", 1);
    }
    let mut values: [f64; 3] = [0.0; 3];
    let mut count = 0usize;
    for &idx in operands.iter().take(3) {
        let word = args.get(idx).map_or(b"".as_slice(), KBytes::as_slice);
        match parse_f64_prefix(word).filter(|v| v.is_finite()) {
            Some(v) => {
                if let Some(slot) = values.get_mut(count) { *slot = v; }
                count += 1;
            }
            None => {
                return quoted_error(ctx, b"invalid floating point argument: '", word);
            }
        }
    }
    let (first, increment, last);
    if count == 1 {
        first = 1.0;
        increment = 1.0;
        last = values.first().copied().unwrap_or(1.0);
    } else if count == 2 {
        first = values.first().copied().unwrap_or(1.0);
        increment = 1.0;
        last = values.get(1).copied().unwrap_or(1.0);
    } else {
        first = values.first().copied().unwrap_or(1.0);
        increment = values.get(1).copied().unwrap_or(1.0);
        last = values.get(2).copied().unwrap_or(1.0);
        if increment == 0.0 {
            // The reference quotes the parsed value (`0`), not the word as typed.
            let text = f64_to_js_string(increment, ctx.live_budget())
                .map_err(|err| Fail::Mem(err.into_mem_error()))?;
            let mut msg = KBytes::with_capacity_in(text.len() + 34, ctx.live_budget())?;
            msg.try_extend_from_slice(b"invalid Zero increment value: '")?;
            msg.try_extend_from_slice(text.as_str().as_bytes())?;
            msg.try_push(b'\'')?;
            return support::usage_error(ctx, "seq", &msg, 1);
        }
    }
    let _ = (first, increment, last);
    Ok(CmdPoll::Done(0))
}
