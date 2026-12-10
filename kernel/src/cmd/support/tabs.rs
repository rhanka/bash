//! Tab-stop lists for `expand` and `unexpand`: parsing and the next stop after a column.
use super::super::{CmdCtx, CmdPoll};
use super::usage_error;
use crate::fiber::Fail;
use crate::mem::{KBytes, KVec, MemError};

fn trim_ascii(mut s: &[u8]) -> &[u8] {
    while matches!(s.first(), Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)) { s = s.get(1..).unwrap_or(b""); }
    while matches!(s.last(), Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)) { s = s.get(..s.len().saturating_sub(1)).unwrap_or(b""); }
    s
}

fn parse_part(part: &[u8]) -> Option<u64> {
    let t = trim_ascii(part);
    let (neg, digits) = match t.first() {
        Some(b'-') => (true, t.get(1..).unwrap_or(b"")),
        Some(b'+') => (false, t.get(1..).unwrap_or(b"")),
        _ => (false, t),
    };
    if digits.is_empty() || !digits.iter().all(|b| b.is_ascii_digit()) { return None; }
    let mut v: u64 = 0;
    for &b in digits {
        v = v.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
    }
    if neg || v == 0 { None } else { Some(v) }
}

/// Parses a comma-separated strictly increasing list of positive tab sizes.
/// On a bad list writes `<cmd>: invalid tab size: '<orig>'` and returns that poll;
/// memory failures propagate as `Fail`.
pub(crate) fn parse_tab_list(ctx: &mut CmdCtx<'_>, cmd: &str, orig: &[u8]) -> Result<Result<KVec<u64>, CmdPoll>, Fail> {
    let budget = ctx.live_budget().clone();
    let mut stops = KVec::new_in(&budget);
    let mut prev: u64 = 0;
    let mut ok = !orig.is_empty();
    if ok {
        for part in orig.split(|&b| b == b',') {
            match parse_part(part) {
                Some(v) if v > prev => { prev = v; stops.try_push(v)?; }
                _ => { ok = false; break; }
            }
        }
        if stops.is_empty() { ok = false; }
    }
    if ok { return Ok(Ok(stops)); }
    let mut text = KBytes::new_in(&budget);
    let build = (|| -> Result<(), MemError> {
        text.try_extend_from_slice(b"invalid tab size: '")?;
        text.try_extend_from_slice(orig)?;
        text.try_push(b'\'')
    })();
    match build {
        Ok(()) => Ok(Err(usage_error(ctx, cmd, &text, 1)?)),
        Err(e) => Err(Fail::Mem(e)),
    }
}

/// The first tab stop strictly after `col`. Beyond the list, stops continue with the
/// last interval (or the single size) as the period.
pub(crate) fn next_stop(stops: &[u64], col: u64) -> u64 {
    if stops.is_empty() { return col.saturating_add(8).saturating_sub(col % 8); }
    for &s in stops {
        if s > col { return s; }
    }
    let last = stops.last().copied().unwrap_or(8);
    let step = if stops.len() >= 2 {
        stops.get(stops.len().saturating_sub(2)).map_or(last, |p| last.saturating_sub(*p)).max(1)
    } else { last.max(1) };
    let k = col.saturating_sub(last) / step + 1;
    last.saturating_add(k.saturating_mul(step))
}
