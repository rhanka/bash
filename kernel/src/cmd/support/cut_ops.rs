//! Line processing for `cut` (spec L9b-1 §5.5.3, §5.6, §5.7).
use super::cut_list::{CutList, Range};
use super::{limit, utf8::Utf8Scan};
use crate::cmd::CmdCtx;
use crate::fiber::Fail;
use crate::mem::{Budget, KBytes, KChunks, KVec};

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() { return None; }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn charge_expansion(ctx: &CmdCtx<'_>, raw: &[Range], n: u64, expansion: &mut u64, max_loop: u64) -> Result<(), Fail> {
    for r in raw {
        let end = r.end.unwrap_or(n).min(n);
        let add = end.saturating_sub(r.start.saturating_sub(1));
        *expansion = expansion.saturating_add(add);
        if *expansion > max_loop {
            return Err(limit(ctx, "cut", "range expansion", max_loop, false, "maxLoopIterations"));
        }
    }
    Ok(())
}

fn emit_fields(line: &[u8], delim: &[u8], merged: &[Range], out: &mut KChunks) -> Result<(), Fail> {
    let (mut field_idx, mut pos, mut r_idx, mut wrote) = (1u64, 0usize, 0usize, false);
    loop {
        let (end, next_pos, has_more) = match find_subslice(line.get(pos..).unwrap_or(b""), delim) {
            Some(rel) => { let e = pos.saturating_add(rel); (e, e.saturating_add(delim.len()), true) }
            None => (line.len(), line.len(), false),
        };
        while merged.get(r_idx).is_some_and(|r| r.end.is_some_and(|e| field_idx > e)) { r_idx = r_idx.saturating_add(1); }
        if merged.get(r_idx).is_some_and(|r| field_idx >= r.start) {
            if wrote { out.try_append(delim)?; }
            out.try_append(line.get(pos..end).unwrap_or(b""))?;
            wrote = true;
        }
        if !has_more || r_idx >= merged.len() { break; }
        field_idx = field_idx.saturating_add(1);
        pos = next_pos;
    }
    out.try_append(b"\n")?;
    Ok(())
}

fn emit_utf8_chars(line: &[u8], merged: &[Range], out: &mut KChunks) -> Result<(), Fail> {
    let (mut char_idx, mut r_idx, mut start_off) = (0u64, 0usize, None);
    for (pos, &b) in line.iter().enumerate() {
        if (b & 0xC0) == 0x80 { continue; }
        char_idx = char_idx.saturating_add(1);
        while merged.get(r_idx).is_some_and(|r| r.end.is_some_and(|e| char_idx > e)) {
            if let Some(s) = start_off.take() { out.try_append(line.get(s..pos).unwrap_or(b""))?; }
            r_idx = r_idx.saturating_add(1);
        }
        let in_range = merged.get(r_idx).is_some_and(|r| char_idx >= r.start);
        if in_range && start_off.is_none() { start_off = Some(pos); }
        else if !in_range { if let Some(s) = start_off.take() { out.try_append(line.get(s..pos).unwrap_or(b""))?; } }
    }
    if let Some(s) = start_off.take() { out.try_append(line.get(s..).unwrap_or(b""))?; }
    out.try_append(b"\n")?;
    Ok(())
}

pub(crate) fn emit_line(
    ctx: &CmdCtx<'_>, line: &[u8], char_mode: bool, is_utf8: bool, delim: &[u8],
    only_delimited: bool, list: &CutList, expansion: &mut u64, max_loop: u64, out: &mut KChunks,
) -> Result<(), Fail> {
    if !char_mode {
        if find_subslice(line, delim).is_none() {
            if only_delimited { return Ok(()); }
            charge_expansion(ctx, &list.raw, 1, expansion, max_loop)?;
            out.try_append(line)?;
            out.try_append(b"\n")?;
            return Ok(());
        }
        let mut n = 1u64;
        let mut pos = 0usize;
        while let Some(rel) = find_subslice(line.get(pos..).unwrap_or(b""), delim) {
            n = n.saturating_add(1);
            pos = pos.saturating_add(rel).saturating_add(delim.len());
        }
        charge_expansion(ctx, &list.raw, n, expansion, max_loop)?;
        return emit_fields(line, delim, &list.merged, out);
    }
    if !is_utf8 {
        let n = line.len() as u64;
        charge_expansion(ctx, &list.raw, n, expansion, max_loop)?;
        for r in list.merged.iter() {
            let lo = r.start.saturating_sub(1).min(n) as usize;
            let hi = r.end.map_or(n, |e| e.min(n)) as usize;
            if lo < hi { out.try_append(line.get(lo..hi).unwrap_or(b""))?; }
        }
        out.try_append(b"\n")?;
        return Ok(());
    }
    let n = line.iter().filter(|&&b| (b & 0xC0) != 0x80).count() as u64;
    charge_expansion(ctx, &list.raw, n, expansion, max_loop)?;
    emit_utf8_chars(line, &list.merged, out)
}

pub(crate) enum Phase { Acquire, CheckUtf8, Process, Flush }

pub(crate) struct CutState {
    pub char_mode: bool, pub delim: KBytes, pub only_delimited: bool, pub list: CutList, pub phase: Phase,
    pub idx: usize, pub chunk_idx: usize, pub off: usize, pub utf8: Utf8Scan, pub utf8_flags: KVec<(bool, bool)>,
    pub skip_bom: u8, pub line: KBytes, pub has_pending: bool, pub expansion: u64, pub out_buf: KChunks, pub written: u64,
}

impl CutState {
    pub(crate) fn new(char_mode: bool, delim: KBytes, only_delimited: bool, list: CutList, b: &Budget) -> Self {
        Self {
            char_mode, delim, only_delimited, list, phase: Phase::Acquire, idx: 0, chunk_idx: 0, off: 0,
            utf8: Utf8Scan::new(), utf8_flags: KVec::new_in(b), skip_bom: 0, line: KBytes::new_in(b),
            has_pending: false, expansion: 0, out_buf: KChunks::new_in(b), written: 0,
        }
    }
    pub(crate) fn reset_cursor(&mut self, phase: Phase) {
        self.phase = phase; self.idx = 0; self.chunk_idx = 0; self.off = 0;
        self.skip_bom = 0; self.has_pending = false; self.line.clear();
    }
    pub(crate) fn process_slice(&mut self, ctx: &mut CmdCtx<'_>, mut slice: &[u8], is_utf8: bool, max_loop: u64) -> Result<(), Fail> {
        if self.skip_bom > 0 {
            let skip = (self.skip_bom as usize).min(slice.len());
            self.skip_bom = self.skip_bom.saturating_sub(skip as u8);
            slice = slice.get(skip..).unwrap_or(b"");
        }
        while !slice.is_empty() {
            if let Some(nl) = slice.iter().position(|&b| b == b'\n') {
                let seg = slice.get(..nl).unwrap_or(b"");
                ctx.charge_work(1)?;
                let line = if self.line.is_empty() { seg } else { self.line.try_extend_from_slice(seg)?; &self.line };
                emit_line(ctx, line, self.char_mode, is_utf8, &self.delim, self.only_delimited, &self.list, &mut self.expansion, max_loop, &mut self.out_buf)?;
                self.line.clear(); self.has_pending = false;
                slice = slice.get(nl.saturating_add(1)..).unwrap_or(b"");
            } else {
                self.line.try_extend_from_slice(slice)?; self.has_pending = true; break;
            }
        }
        Ok(())
    }
}
