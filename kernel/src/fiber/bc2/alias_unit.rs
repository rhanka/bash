//! Function-unit storage, cross-unit swapping and compile-time alias check (SZ-BC2 S7b).
use super::*;
use super::dispatch::Run;

pub(super) struct KeptUnit { pub(super) id: u32, pub(super) pool: Pool, pub(super) chunk: Chunk, pub(super) fn_spans: KVec<(u32, u32, u32)> }

pub(super) struct AliasFrame {
    pub(super) unit: u32,
    pub(super) own_end: u32,
    pub(super) pool: Pool,
    pub(super) chunk: Chunk,
    pub(super) run: Run,
    pub(super) fn_spans: KVec<(u32, u32, u32)>,
    pub(super) line: u32,
    pub(super) depth_name: KBytes,
    pub(super) fallback_name: KBytes,
    pub(super) fallback_args: KVec<KBytes>,
    pub(super) single: bool,
    pub(super) skip_sc: bool,
    pub(super) disp_done: bool,
    pub(super) cov_prog: usize,
    pub(super) target_last: bool,
}

impl Fiber {
    /// Swaps `(cur_unit, pool, chunk, fn_spans)` with the alias or kept unit identified by `want`.
    pub(super) fn bc_swap_unit(&mut self, want: u32) -> Result<(), Fail> {
        let m = &mut self.vm.bc;
        if m.cur_unit == want { return Ok(()); }
        let cur = m.cur_unit;
        if let Some(f) = m.aliases.iter_mut().find(|f| f.unit == want) {
            core::mem::swap(&mut m.cur_unit, &mut f.unit);
            core::mem::swap(&mut m.pool, &mut f.pool);
            if let Some(c) = m.chunk.as_mut() { core::mem::swap(c, &mut f.chunk); }
            core::mem::swap(&mut m.fn_spans, &mut f.fn_spans);
            return Ok(());
        }
        if let Some(u) = m.kept_units.iter_mut().find(|u| u.id == want) {
            m.cur_unit = want;
            u.id = cur;
            core::mem::swap(&mut m.pool, &mut u.pool);
            if let Some(c) = m.chunk.as_mut() { core::mem::swap(c, &mut u.chunk); }
            core::mem::swap(&mut m.fn_spans, &mut u.fn_spans);
            return Ok(());
        }
        Err(code::Fault::Invalid.into())
    }

    /// Reads the source bytes of a `bc2` function across root and kept alias units.
    pub(super) fn bc_unit_slice(&self, unit: u32, s: u32, e: u32) -> Option<&[u8]> {
        let m = &self.vm.bc;
        if unit == m.cur_unit { return m.pool.slice(s as usize, e as usize); }
        if let Some(f) = m.aliases.iter().find(|f| f.unit == unit) { return f.pool.slice(s as usize, e as usize); }
        m.kept_units.iter().find(|u| u.id == unit).and_then(|u| u.pool.slice(s as usize, e as usize))
    }

    pub(super) fn bc_unit_span(&self, unit: u32, body_pc: u32) -> Option<(u32, u32)> {
        let m = &self.vm.bc;
        let spans = if unit == m.cur_unit {
            m.fn_spans.as_slice()
        } else if let Some(f) = m.aliases.iter().find(|f| f.unit == unit) {
            f.fn_spans.as_slice()
        } else {
            m.kept_units.iter().find(|u| u.id == unit)?.fn_spans.as_slice()
        };
        spans.iter().find(|&&(pc, _, _)| pc == body_pc).map(|&(_, s, e)| (s, e))
    }
}

/// Rejects literal alias values naming unmodelled commands when `expand_aliases` is enabled.
pub(super) fn alias_val_ok(val: &[u8]) -> bool {
    let mut i = 0;
    while i < val.len() {
        while i < val.len() && matches!(val[i], b' ' | b'\t' | b'\n' | b'\r' | b';' | b'|' | b'&' | b'(' | b')' | b'{' | b'}' | b'\'' | b'"') { i += 1; }
        let start = i;
        while i < val.len() && !matches!(val[i], b' ' | b'\t' | b'\n' | b'\r' | b';' | b'|' | b'&' | b'(' | b')' | b'{' | b'}' | b'\'' | b'"') { i += 1; }
        if start < i {
            let word = &val[start..i];
            if matches!(word, b"eval" | b"source" | b"." | b"exec" | b"trap" | b"bash" | b"sh" | b"env" | b"timeout" | b"xargs" | b"time" | b"compgen" | b"complete" | b"history" | b"fc" | b"enable" | b"hash") {
                return false;
            }
        }
    }
    true
}
