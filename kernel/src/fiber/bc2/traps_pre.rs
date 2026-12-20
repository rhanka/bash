//! Compile-time `trap` action decoding and incremental pre-validation (`bc2`).
use super::*;

const MAX_TRAP_CHECK_DEPTH: u8 = 4;

/// Decodes a double-quoted trap action (`"..."`) without expansions; rejects unescaped `$`/`` ` ``.
pub(super) fn decode_dquote(raw: &[u8], out: &mut KBytes) -> Result<bool, MemError> {
    let Some(inner) = raw.strip_prefix(b"\"").and_then(|s| s.strip_suffix(b"\"")) else { return Ok(false); };
    let mut i = 0usize;
    while let Some(&b) = inner.get(i) {
        if b == b'\\' {
            let Some(&n) = inner.get(i + 1) else { return Ok(false); };
            if !matches!(n, b'$' | b'`' | b'"' | b'\\') { out.try_push(b'\\')?; }
            out.try_push(n)?;
            i += 2;
        } else if matches!(b, b'$' | b'`' | b'"') { return Ok(false); }
        else { out.try_push(b)?; i += 1; }
    }
    Ok(true)
}

/// Returns `true` when `text` is a trap reset (`-` or non-empty ASCII digits).
pub(super) fn is_reset(text: &[u8]) -> bool {
    text == b"-" || (!text.is_empty() && text.iter().all(u8::is_ascii_digit))
}

pub(super) struct TrapPre { pool: Pool, front: compile::Front, em: Emitter, depth: u8, queue: KVec<(KBytes, u8)> }
impl TrapPre {
    pub(super) fn new(action: KBytes, live: &Budget) -> Self {
        let mut pool = Pool::new(live); pool.src = action;
        let mut front = compile::Front::new(live); front.trap_depth = 1;
        Self { pool, front, em: Emitter::new(live), depth: 0, queue: KVec::new_in(live) }
    }
}

impl Fiber {
    /// Steps compile-time pre-validation of `trap` action strings (one token per poll).
    /// Returns `Ok(None)` to continue, `Ok(Some(true))` when all pass, `Ok(Some(false))` on `Unsupported`.
    pub(super) fn bc_trap_pre_step(&mut self) -> Result<Option<bool>, Fail> {
        let Some(pre) = self.vm.bc.trap_pre.as_mut() else { return Ok(Some(true)); };
        pre.front.nounset = self.opts.nounset;
        pre.front.expand_aliases |= self.shopt.expand_aliases;
        let res = {
            let TrapPre { pool, front, em, depth, queue } = &mut **pre;
            let next_act = |pool: &mut Pool, front: &mut compile::Front, em: &mut Emitter, depth: &mut u8, queue: &mut KVec<(KBytes, u8)>| -> Result<Option<bool>, Fail> {
                let nested = core::mem::replace(&mut front.trap_acts, KVec::new_in(&self.live));
                if !nested.is_empty() {
                    if *depth + 1 >= MAX_TRAP_CHECK_DEPTH { return Ok(Some(false)); }
                    for a in nested.iter() { queue.try_push((bytes_in(a, &self.live)?, *depth + 1))?; }
                }
                let Some((act, d)) = queue.pop() else { return Ok(Some(true)); };
                if d >= MAX_TRAP_CHECK_DEPTH || act.is_empty() { return Ok(None); }
                *pool = Pool::new(&self.live); pool.src = act;
                *front = compile::Front::new(&self.live); front.trap_depth = d + 1;
                *em = Emitter::new(&self.live); *depth = d;
                Ok(None)
            };
            match front.stage {
                0 => if front.step_scan(&pool.src)? {
                    if front.blank { next_act(pool, front, em, depth, queue)? }
                    else if front.units > 1_000_000 { Some(false) }
                    else if self.raw_script || (front.ascii && !front.has_nl && pool.src.first().is_some_and(|&b| !matches!(b, b'\t'..=b'\r' | b' '))) {
                        pool.src_len = pool.src.len(); front.lex.end = pool.src_len; front.stage = 2; None
                    } else { front.begin_norm(); None }
                } else { None },
                1 => if front.step_norm(&pool.src)? {
                    if front.norm_hd { Some(false) }
                    else {
                        pool.src = core::mem::replace(&mut front.norm, KBytes::new_in(&self.live));
                        if front.units > 1_000_000 { Some(false) }
                        else { pool.src_len = pool.src.len(); front.lex.end = pool.src_len; front.stage = 2; None }
                    }
                } else { None },
                2 => if let Some(tok) = front.pending.take() {
                    if front.wd.is_empty() { front.wd.try_extend_from_slice(&self.cwd)?; }
                    match front.step_tok(tok, pool, &self.shell, em)? {
                        Some(compile::End::Unsupported) => Some(false),
                        Some(compile::End::Unexpected(1, 1, s, e)) if matches!(tok, lex::Tok::Eof(..)) || matches!(pool.slice(s as usize, e as usize), Some(b")" | b"}")) => Some(false),
                        Some(_) => next_act(pool, front, em, depth, queue)?,
                        None if front.stage == 3 => next_act(pool, front, em, depth, queue)?,
                        None => None,
                    }
                } else {
                    match front.lex.step(pool) {
                        Ok(tok) => { front.pending = tok; None }
                        Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
                        Err(lex::LexErr::Unsupported) => Some(false),
                        Err(lex::LexErr::Syntax { .. }) => next_act(pool, front, em, depth, queue)?,
                    }
                },
                _ => next_act(pool, front, em, depth, queue)?,
            }
        };
        if res.is_some() { self.vm.bc.trap_pre = None; }
        Ok(res)
    }
}
