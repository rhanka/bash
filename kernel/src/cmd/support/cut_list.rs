//! List parsing and merging for `cut` (spec L9b-1 §5.5.2, §5.5.3).
use super::{limit, usage_error};
use crate::cmd::{CmdCtx, CmdPoll};
use crate::fiber::Fail;
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::KVec;
use crate::num::{parse_f64_strict, MAX_SAFE_INT_F64};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    pub start: u64,
    pub end: Option<u64>,
}

pub(crate) struct CutList {
    pub raw: KVec<Range>,
    pub merged: KVec<Range>,
}

pub(crate) fn parse_pos_int(raw: &[u8]) -> Option<u64> {
    if raw.is_empty() { return None; }
    let v = parse_f64_strict(raw)?;
    if !v.is_finite() || v < 1.0 || v > MAX_SAFE_INT_F64 { return None; }
    let n = v as u64;
    ((n as f64) == v).then_some(n)
}

fn parse_range(part: &[u8]) -> Option<Range> {
    let Some(dash) = part.iter().position(|&b| b == b'-') else {
        let n = parse_pos_int(part)?;
        return Some(Range { start: n, end: Some(n) });
    };
    let first = part.get(..dash).unwrap_or(b"");
    let rest = part.get(dash.saturating_add(1)..).unwrap_or(b"");
    let second = match rest.iter().position(|&b| b == b'-') {
        Some(d2) => rest.get(..d2).unwrap_or(rest),
        None => rest,
    };
    let start = if first.is_empty() { 1 } else { parse_pos_int(first)? };
    let end = if second.is_empty() { None } else { Some(parse_pos_int(second)?) };
    if let Some(e) = end { if e < start { return None; } }
    Some(Range { start, end })
}

fn end_cmp(a: Option<u64>, b: Option<u64>) -> core::cmp::Ordering {
    match (a, b) {
        (None, None) => core::cmp::Ordering::Equal,
        (None, Some(_)) => core::cmp::Ordering::Greater,
        (Some(_), None) => core::cmp::Ordering::Less,
        (Some(x), Some(y)) => x.cmp(&y),
    }
}

pub(crate) fn merge_ranges(raw: &[Range], budget: &crate::mem::Budget) -> Result<KVec<Range>, Fail> {
    let mut sorted = KVec::with_capacity_in(raw.len(), budget)?;
    for &r in raw { sorted.try_push(r)?; }
    sorted.as_mut_slice().sort_unstable_by(|a, b| a.start.cmp(&b.start).then_with(|| end_cmp(a.end, b.end)));
    let mut merged = KVec::with_capacity_in(sorted.len(), budget)?;
    let Some(&first) = sorted.first() else { return Ok(merged); };
    let mut cur = first;
    for &next in sorted.iter().skip(1) {
        match cur.end {
            None => break,
            Some(ce) if next.start <= ce.saturating_add(1) => {
                cur.end = match next.end { None => None, Some(ne) => Some(ce.max(ne)) };
            }
            Some(_) => { merged.try_push(cur)?; cur = next; }
        }
    }
    merged.try_push(cur)?;
    Ok(merged)
}

pub(crate) fn parse_cut_list(ctx: &mut CmdCtx<'_>, spec: &[u8]) -> Result<Result<CutList, CmdPoll>, Fail> {
    let count = spec.split(|&b| b == b',').count() as u64;
    let max_arr = ctx.limits().vals[I_ARRAY_ELEMENTS];
    if count > max_arr {
        return Err(limit(ctx, "cut", "range count", max_arr, false, "maxArrayElements"));
    }
    let mut raw = KVec::with_capacity_in(count as usize, ctx.live_budget())?;
    for part in spec.split(|&b| b == b',') {
        let Some(range) = parse_range(part) else {
            return Ok(Err(usage_error(ctx, "cut", b"invalid range", 1)?));
        };
        raw.try_push(range)?;
    }
    let merged = merge_ranges(&raw, ctx.live_budget())?;
    Ok(Ok(CutList { raw, merged }))
}
