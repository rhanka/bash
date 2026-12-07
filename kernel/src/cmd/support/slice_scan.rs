//! Resumable range computation for `head` and `tail` (spec L9b-1 §5.3.3).
use super::super::CmdCtx;
use super::slice_opts::SliceMode;
use super::Count;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::KChunks;

const SCAN_STEP: usize = 4096;

#[derive(Default)]
pub(super) struct RangeScan { pos: u64, lines: u64, init: bool }

fn scan_forward_nl(
    ctx: &mut CmdCtx<'_>, data: &KChunks, len: u64, target: u64, st: &mut RangeScan, from_start: bool,
) -> Result<Option<(u64, u64)>, Fail> {
    if !st.init { st.pos = 0; st.lines = 0; st.init = true; }
    let mut buf = [0u8; SCAN_STEP];
    while st.pos < len {
        if ctx.should_yield() { return Ok(None); }
        let got = data.read_at(st.pos, &mut buf);
        if got == 0 { break; }
        ctx.charge_work((got as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
        for (idx, &b) in buf.get(..got).unwrap_or(b"").iter().enumerate() {
            if b == b'\n' {
                st.lines = st.lines.saturating_add(1);
                if st.lines == target {
                    let off = st.pos.saturating_add(idx as u64).saturating_add(1);
                    return Ok(Some(if from_start { (off, len) } else { (0, off) }));
                }
            }
        }
        st.pos = st.pos.saturating_add(got as u64);
    }
    Ok(Some(if from_start { (len, len) } else { (0, len) }))
}

fn scan_backward_nl(
    ctx: &mut CmdCtx<'_>, data: &KChunks, len: u64, target: u64, st: &mut RangeScan,
) -> Result<Option<(u64, u64)>, Fail> {
    if !st.init {
        let mut one = [0u8; 1];
        let last = len.saturating_sub(1);
        st.pos = if data.read_at(last, &mut one) == 1 && one[0] == b'\n' { last } else { len };
        st.lines = 0;
        st.init = true;
    }
    let mut buf = [0u8; SCAN_STEP];
    while st.pos > 0 {
        if ctx.should_yield() { return Ok(None); }
        let start = st.pos.saturating_sub(SCAN_STEP as u64);
        let want = st.pos.saturating_sub(start) as usize;
        let got = data.read_at(start, buf.get_mut(..want).unwrap_or(&mut []));
        if got == 0 { break; }
        ctx.charge_work((got as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
        for idx in (0..got).rev() {
            if buf.get(idx) == Some(&b'\n') {
                st.lines = st.lines.saturating_add(1);
                if st.lines == target {
                    return Ok(Some((start.saturating_add(idx as u64).saturating_add(1), len)));
                }
            }
        }
        st.pos = start;
    }
    Ok(Some((0, len)))
}

pub(super) fn poll_range(
    ctx: &mut CmdCtx<'_>, data: &KChunks, head: bool, mode: SliceMode, count: Count, st: &mut RangeScan,
) -> Result<Option<(u64, u64)>, Fail> {
    let len = data.len();
    match (head, mode, count.from_start) {
        (true, SliceMode::Bytes, _) => Ok(Some((0, count.value.min(len)))),
        (false, SliceMode::Bytes, true) => Ok(Some((count.value.max(1).saturating_sub(1).min(len), len))),
        (false, SliceMode::Bytes, false) => Ok(Some((len.saturating_sub(count.value), len))),
        (true, SliceMode::Lines, _) if count.value == 0 || len == 0 => Ok(Some((0, 0))),
        (true, SliceMode::Lines, _) => scan_forward_nl(ctx, data, len, count.value, st, false),
        (false, SliceMode::Lines, true) if count.value <= 1 || len == 0 => Ok(Some((0, len))),
        (false, SliceMode::Lines, true) => scan_forward_nl(ctx, data, len, count.value.saturating_sub(1), st, true),
        (false, SliceMode::Lines, false) if count.value == 0 || len == 0 => Ok(Some((0, 0))),
        (false, SliceMode::Lines, false) => scan_backward_nl(ctx, data, len, count.value, st),
    }
}
