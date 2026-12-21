//! Function-unit storage, cross-unit swapping and compile-time alias check (SZ-BC2 S7b).
use super::*;
use super::dispatch::Run;

pub(super) struct KeptUnit { pub(super) id: u32, pub(super) pool: Pool, pub(super) chunk: KRc<Chunk>, pub(super) fn_spans: KVec<(u32, u32, u32)> }

pub(super) struct AliasFrame {
    pub(super) unit: u32, pub(super) own_end: u32, pub(super) pool: Pool, pub(super) chunk: KRc<Chunk>,
    pub(super) run: Run, pub(super) fn_spans: KVec<(u32, u32, u32)>, pub(super) line: u32,
    pub(super) depth_name: KBytes, pub(super) fallback_name: KBytes, pub(super) fallback_args: KVec<KBytes>,
    pub(super) single: bool, pub(super) skip_sc: bool, pub(super) disp_done: bool, pub(super) cov_prog: usize, pub(super) cov_pre: usize, pub(super) target_last: bool,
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
        slice_in(&m.pool, m.cur_unit, &m.aliases, &m.kept_units, unit, s, e)
    }

    pub(super) fn bc_unit_span(&self, unit: u32, body_pc: u32) -> Option<(u32, u32)> {
        let m = &self.vm.bc;
        span_in(&m.fn_spans, m.cur_unit, &m.aliases, &m.kept_units, unit, body_pc)
    }
}

pub(super) fn span_in(fn_spans: &[(u32, u32, u32)], cur: u32, aliases: &[AliasFrame], kept: &[KeptUnit], unit: u32, body_pc: u32) -> Option<(u32, u32)> {
    let spans = if unit == cur { fn_spans }
        else if let Some(f) = aliases.iter().find(|f| f.unit == unit) { &f.fn_spans }
        else { &kept.iter().find(|u| u.id == unit)?.fn_spans };
    spans.iter().find(|&&(pc, _, _)| pc == body_pc).map(|&(_, s, e)| (s, e))
}

pub(super) fn slice_in<'a>(pool: &'a Pool, cur: u32, aliases: &'a [AliasFrame], kept: &'a [KeptUnit], unit: u32, s: u32, e: u32) -> Option<&'a [u8]> {
    if unit == cur { return pool.slice(s as usize, e as usize); }
    if let Some(f) = aliases.iter().find(|f| f.unit == unit) { return f.pool.slice(s as usize, e as usize); }
    kept.iter().find(|u| u.id == unit).and_then(|u| u.pool.slice(s as usize, e as usize))
}

/// Flags propagated from a validated literal alias body back into the enclosing `Front`.
#[derive(Clone, Copy, Default)]
pub(super) struct AliasMeta {
    pub(super) expand_aliases: bool, pub(super) nounset: bool, pub(super) deep: bool,
    pub(super) cwd_chg: bool, pub(super) has_rel_redir: bool,
}

/// Decodes a pure shell literal alias value. Returns `None` if it depends on runtime data.
pub(super) fn unquote_alias_lit(rhs: &[u8], live: &Budget) -> Result<Option<KBytes>, Fail> {
    let mut out = KBytes::new_in(live);
    let (mut i, mut q) = (0usize, 0u8);
    while i < rhs.len() {
        let b = rhs[i];
        match (q, b) {
            (0, b'\'' | b'"') => { q = b; i += 1; }
            (b'\'', b'\'') | (b'"', b'"') => { q = 0; i += 1; }
            (b'\'', _) => { out.try_push(b)?; i += 1; }
            (b'"', b'\\') => match rhs.get(i + 1) {
                Some(&c @ (b'"' | b'\\' | b'$' | b'`')) => { out.try_push(c)?; i += 2; }
                Some(b'\n') => i += 2,
                Some(&c) => { out.try_extend_from_slice(&[b'\\', c])?; i += 2; }
                None => return Ok(None),
            },
            (0, b'\\') => match rhs.get(i + 1) {
                Some(b'\n') => i += 2,
                Some(&c) => { out.try_push(c)?; i += 2; }
                None => return Ok(None),
            },
            (0 | b'"', b'$' | b'`') => return Ok(None),
            _ => { out.try_push(b)?; i += 1; }
        }
    }
    Ok((q == 0).then_some(out))
}

/// Compiles a literal alias value with `Front` so `Unsupported` and here-docs reject before any
/// side effect. Syntax/lexer errors stay admitted (handled by `bc_alias_compile_err`).
pub(super) fn validate_alias_val(val: &[u8], live: &Budget, shell: &Shell, cwd: &[u8], nounset: bool, depth: u8) -> Result<Option<AliasMeta>, Fail> {
    if depth >= 4 || val.len() > 1_000_000 { return Ok(None); }
    let mut pool = Pool::new(live);
    pool.src.try_extend_from_slice(val)?;
    let mut f = compile::Front::new(live);
    (f.in_alias, f.alias_depth, f.nounset) = (true, depth + 1, nounset);
    f.wd.try_extend_from_slice(cwd)?;
    let mut code = code::Emitter::new(live);
    let meta = |f: &compile::Front| {
        (!(f.alias_bad || f.dyn_cmd)).then_some(AliasMeta {
            expand_aliases: f.expand_aliases, nounset: f.nounset, deep: f.deep, cwd_chg: f.cwd_chg, has_rel_redir: f.has_rel_redir,
        })
    };
    while f.stage < 3 {
        match f.stage {
            0 => if f.step_scan(&pool.src)? {
                if f.blank { return Ok(Some(AliasMeta::default())); }
                let fast = f.ascii && !f.has_nl && pool.src.first().is_some_and(|&b| !matches!(b, b'\t'..=b'\r' | b' '));
                if !fast { f.begin_norm(); } else if f.units > 1_000_000 { return Ok(None); } else {
                    pool.src_len = pool.src.len(); f.lex.end = pool.src_len; f.stage = 2;
                }
            },
            1 => if f.step_norm(&pool.src)? {
                if f.norm_hd || f.units > 1_000_000 { return Ok(None); }
                pool.src = core::mem::replace(&mut f.norm, KBytes::new_in(live));
                pool.src_len = pool.src.len(); f.lex.end = pool.src_len; f.stage = 2;
            },
            2 => if let Some(tok) = f.pending.take() {
                let eof = matches!(tok, lex::Tok::Eof(_, _));
                if let Some(end) = f.step_tok(tok, &mut pool, shell, &mut code)? {
                    if matches!(end, compile::End::Unsupported) { return Ok(None); }
                    if !eof { f.err = Some(end); continue; }
                    return Ok(meta(&f));
                }
            } else {
                match f.lex.step(&mut pool) {
                    Ok(tok) => f.pending = tok,
                    Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
                    Err(lex::LexErr::Unsupported) => return Ok(None),
                    Err(lex::LexErr::Syntax { .. }) => return Ok(meta(&f)),
                }
            },
            _ => return Ok(None),
        }
    }
    Ok(meta(&f))
}
