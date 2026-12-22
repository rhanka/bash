//! Incremental preflight, syntax verification and command, list and loop lowering.
use super::*;
use code::{pack_decl, Patch, AEND, APND, ASET, ASETA, CAPTURE, CHILD, DECL, ELEM, ITER, JNZ, JUMP, JZ, MARK, M_CHECK, M_COND, M_C_POP, M_C_PUSH, M_FOR, M_IF, M_PIPE, M_PIPE_END, M_PIPE_ONE, M_POP, M_SAFE, M_SAVE, M_STAGE_END, M_STMT, M_TOP, M_ARITH, M_GROUP, M_GLOB, M_BRACE, M_SUB, M_CEND, M_PAT, M_RELIT, T_ARITH, T_N, T_Z, NOT, QUOTED, QVAR, REDIRECT, SET, STAGE, STATUS, TEST, VAR};

// Whether `text` holds `name` as a whole identifier.
fn has_ident(text: &[u8], name: &[u8]) -> bool {
    text.split(|&c| !(c == b'_' || c.is_ascii_alphanumeric())).any(|t| t == name)
}

// A word reading the literal target by a plain `$name`/`${name}` expands on the
// literal being built: it may not mix that with other expansions or quoting.
fn plain_target_mix(text: &[u8], name: &[u8]) -> bool {
    let (mut dq, mut sq, mut esc, mut plain, mut other, mut sub, mut open) = (false, false, false, 0u8, false, 0u32, false);
    for (i, &c) in text.iter().enumerate() {
        if esc { esc = false; continue; }
        // A substitution body runs on the old value; its opening parenthesis is skipped.
        if sub > 0 && core::mem::take(&mut open) { continue; }
        if sub > 0 {
            match c { b'(' => sub += 1, b')' => sub -= 1, b'\\' => esc = true, _ => {} }
            continue;
        }
        match c {
            b'$' if !sq && text.get(i + 1) == Some(&b'(') => (other, sub, open) = (true, 1, true),
            b'\\' if !sq => esc = true,
            b'\'' if !dq => sq = !sq,
            b'"' if !sq => dq = !dq,
            b'`' if !sq => other = true,
            b'$' if !sq => {
                let rest = text.get(i + 1..).unwrap_or(b"");
                let (body, br) = match rest.strip_prefix(b"{") { Some(b) => (b, true), None => (rest, false) };
                let after = body.get(name.len());
                if body.starts_with(name) && (if br { after == Some(&b'}') } else { !after.is_some_and(|&b| b == b'_' || b.is_ascii_alphanumeric()) }) {
                    plain |= if dq { 2 } else { 1 };
                } else { other = true; }
            }
            _ => {}
        }
    }
    // An unbalanced body is not tracked further.
    has_ident(text, name) && (sub > 0 || (plain != 0 && (other || plain == 3)))
}

mod forms;
mod func;
mod proc;

fn preceding_space(buf: &[u8]) -> bool {
    let left = buf.get(buf.len().saturating_sub(4)..).unwrap_or(b"");
    let start = left.iter().rposition(|b| b & 0xC0 != 0x80);
    start.and_then(|i| core::str::from_utf8(left.get(i..).unwrap_or(b"")).ok())
        .and_then(|s| s.chars().next()).is_some_and(syntax::space)
}

impl Fiber {
    // One input word or one instruction checked per turn. No command can
    // observe a partial list, even when rejection comes at the last word.
    #[inline(never)]
    pub(super) fn prepare_chunk(&mut self) -> Result<Option<Step>, Fail> {
        while self.vm.bc.chunk.is_none() {
            if !self.bc_credit()? { return Ok(Some(Step::OutOfFuel)); }
            let need = if self.vm.bc.checking.is_none() && self.vm.bc.front.stage == 2 && self.vm.bc.front.pending.is_some() {
                self.vm.bc.front.redir_need(self.cwd.len())
            } else { 1 };
            self.bc_step(|f| f.charge_work(need))?;
            let in_trap = !self.vm.bc.traps.is_empty();
            let m = &mut self.vm.bc;
            if m.cur_nested.is_none() {
                m.front.nounset |= self.opts.nounset;
                m.front.expand_aliases |= self.shopt.expand_aliases;
            }
            if let Some(check) = m.checking.as_mut() {
                if check.step()? {
                    let c = m.checking.take().ok_or(code::Fault::Invalid)?.finish()?;
                    let chunk = KRc::try_new_in(c, &self.live).map_err(|(_, e)| e)?;
                    if !self.bc_nested_finish(Some(chunk))? { return Ok(Some(self.unsupported())); }
                }
                continue;
            }
            if !in_trap && m.front.stage == 3 {
                if m.trap_pre.is_some() {
                    if self.bc_trap_pre_step()? == Some(false) { return Ok(Some(self.unsupported())); }
                    continue;
                }
                if let Some(act) = m.front.trap_acts.pop() {
                    let pre = KBox::try_new_in(traps::TrapPre::new(act, &self.live), &self.live).map_err(|(_, e)| e)?;
                    m.trap_pre = Some(pre);
                    continue;
                }
                let m = &mut self.vm.bc;
                m.fn_spans = core::mem::replace(&mut m.front.fn_spans, KVec::new_in(&self.live));
                m.checking = Some(Check::begin(m.writing.take().ok_or(code::Fault::Invalid)?, ROOT, m.pool.len())?);
                continue;
            }
            match m.front.stage {
                0 => if m.front.step_scan(&m.pool.src)? {
                    if m.front.blank {
                        if m.cur_nested.is_some() {
                            if !self.bc_nested_finish(None)? { return Ok(Some(self.unsupported())); }
                            continue;
                        }
                        if self.bc_alias_pop() { continue; }
                        if in_trap { if let Some(s) = self.bc_trap_close()? { return Ok(Some(s)); } continue; }
                        if self.vm.bc.cap_nest.is_some() { self.last_exit = 0; self.vm.bc.blank_done = true; return Ok(None); }
                        if self.bc_in_nested() { self.last_exit = 0; self.bc_pop_script(); continue; }
                        if !self.vm.bc.comp_stack.is_empty() { self.bc_comp_finish_child(false)?; return Ok(None); }
                        self.finish_early(0, Status::Completed, None, None); return Ok(Some(self.done_step()));
                    }
                    let fast = (self.raw_script && m.cur_nested.is_none() && m.comp_stack.is_empty()) || (m.front.ascii && !m.front.has_nl && m.pool.src.first().is_some_and(|&b| !matches!(b, b'\t'..=b'\r' | b' ')));
                    let units = m.front.units;
                    if !fast { m.front.begin_norm(); } else if units > 1_000_000 {
                        if m.cur_nested.is_some() { return Ok(Some(self.unsupported())); }
                        if self.bc_in_nested() { self.bc_syntax(1, 1, &[b"Input too large"])?; continue; }
                        return Ok(Some(self.finish_prepare_err(1, units, None)));
                    } else {
                        m.pool.src_len = m.pool.src.len();
                        m.front.lex.end = m.pool.src_len;
                        m.front.stage = 2;
                    }
                },
                1 => if m.front.step_norm(&m.pool.src)? {
                    if m.front.norm_hd { return Ok(Some(self.unsupported())); }
                    m.pool.src = core::mem::replace(&mut m.front.norm, KBytes::new_in(&self.live));
                    let units = m.front.units;
                    if units > 1_000_000 {
                        if m.cur_nested.is_some() { return Ok(Some(self.unsupported())); }
                        if self.bc_in_nested() { self.bc_syntax(1, 1, &[b"Input too large"])?; continue; }
                        return Ok(Some(self.finish_prepare_err(1, units, None)));
                    }
                    m.pool.src_len = m.pool.src.len();
                    m.front.lex.end = m.pool.src_len;
                    m.front.stage = 2;
                },
                2 => if let Some(tok) = m.front.pending.take() {
                    let code = m.writing.as_mut().ok_or(code::Fault::Invalid)?;
                    let eof = matches!(tok, lex::Tok::Eof(_, _));
                    if m.front.wd.is_empty() { m.front.wd.try_extend_from_slice(&self.cwd)?; }
                    if let Some(end) = m.front.step_tok(tok, &mut m.pool, &self.shell, code)? {
                        if !eof && !matches!(end, End::Unsupported) {
                            m.front.err = Some(end);
                            continue;
                        }
                        if m.cur_nested.is_some() { return Ok(Some(self.unsupported())); }
                        if !matches!(end, End::Unsupported) && !self.vm.bc.aliases.is_empty() {
                            if self.bc_alias_compile_err(end, false)? { continue; }
                            return Ok(Some(self.unsupported()));
                        }
                        if in_trap {
                            if !matches!(end, End::Unsupported) {
                                self.bc_trap_diag(end, false)?;
                            }
                            if let Some(s) = self.bc_trap_close()? { return Ok(Some(s)); }
                            continue;
                        }
                        if self.vm.bc.cap_nest.is_some() && !matches!(end, End::Unsupported) {
                            let (line, col) = match end { End::Syntax(l, c, _) | End::Unexpected(l, c, _, _) => (l, c), End::Unsupported => (1, 0) };
                            let mut t = Diagnostic::new();
                            t.push(b"bash: syntax error: Parse error at "); t.push_u64(u64::from(line)); t.push(b":"); t.push_u64(u64::from(col)); t.push(b": ");
                            match end {
                                End::Syntax(_, _, msg) => t.push(msg),
                                End::Unexpected(_, _, s, e) => { let raw = self.vm.bc.pool.slice(s as usize, e as usize).unwrap_or(b"?"); t.push(b"syntax error near unexpected token `"); t.push(raw.get(..raw.len().min(8)).unwrap_or(b"?")); t.push(b"'"); }
                                End::Unsupported => {}
                            }
                            t.push(b"\n");
                            self.write_out(Chan::Stderr, t.bytes())?;
                            self.last_exit = 2;
                            self.vm.bc.blank_done = true;
                            return Ok(None);
                        }
                        let step = match end {
                            End::Unsupported => Some(self.unsupported()),
                            End::Syntax(l, c, msg) => self.bc_syntax(l, c, &[msg])?,
                            End::Unexpected(l, c, s, e) => {
                                let raw = self.vm.bc.pool.slice(s as usize, e as usize).unwrap_or(b"?");
                                let mut buf = [0u8; 8]; let len = raw.len().min(buf.len());
                                for (d, &b) in buf.iter_mut().zip(raw.iter()) { *d = b; }
                                self.bc_syntax(l, c, &[b"syntax error near unexpected token `", buf.get(..len).unwrap_or(b"?"), b"'"])?
                            }
                        };
                        if let Some(step) = step { return Ok(Some(step)); }
                        continue;
                    }
                    if m.front.stage == 3 && (in_trap || (m.trap_pre.is_none() && m.front.trap_acts.is_empty())) {
                        if m.front.expand_aliases && !m.front.in_alias {
                            let nounset = self.opts.nounset || m.front.nounset;
                            let mut bad = false;
                            for idx in 0..self.env.len() {
                                if let Some((name, entry)) = self.env.entry(idx) {
                                    if name.bytes().starts_with(b"BASH_ALIAS_") && !entry.value.is_empty()
                                        && alias_unit::validate_alias_val(&entry.value, &self.live, &self.shell, &self.cwd, nounset, 0)?.is_none()
                                    { bad = true; break; }
                                }
                            }
                            if bad { return Ok(Some(self.unsupported())); }
                        }
                        m.fn_spans = core::mem::replace(&mut m.front.fn_spans, KVec::new_in(&self.live));
                        m.checking = Some(Check::begin(m.writing.take().ok_or(code::Fault::Invalid)?, ROOT, m.pool.len())?);
                    }
                } else {
                    match m.front.lex.step(&mut m.pool) {
                        Ok(tok) => m.front.pending = tok,
                        Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
                        Err(lex::LexErr::Unsupported) if in_trap => { if let Some(s) = self.bc_trap_close()? { return Ok(Some(s)); } continue; }
                        Err(lex::LexErr::Unsupported) => return Ok(Some(self.unsupported())),
                        Err(lex::LexErr::Syntax { line, col, msg }) if !m.aliases.is_empty() => {
                            if m.cur_nested.is_some() { return Ok(Some(self.unsupported())); }
                            if self.bc_alias_compile_err(End::Syntax(line, col, msg), true)? { continue; }
                            if let Some(step) = self.bc_syntax(line, col, &[msg])? { return Ok(Some(step)); }
                            continue;
                        }
                        Err(lex::LexErr::Syntax { line, col, msg }) if in_trap && m.cur_nested.is_none() => {
                            self.bc_trap_diag(End::Syntax(line, col, msg), col == u32::MAX)?;
                            if let Some(s) = self.bc_trap_close()? { return Ok(Some(s)); } continue;
                        }
                        Err(lex::LexErr::Syntax { line, col, msg }) => {
                            if m.cur_nested.is_some() { return Ok(Some(self.unsupported())); }
                            if let Some(step) = self.bc_syntax(line, col, &[msg])? { return Ok(Some(step)); }
                            continue;
                        }
                    }
                },
                _ => return Err(code::Fault::Invalid.into()),
            }
        }
        Ok(None)
    }

    fn bc_nested_enqueue(&mut self, depth: u8) -> Result<bool, Fail> {
        let m = &mut self.vm.bc;
        let mut srcs = core::mem::replace(&mut m.front.nested_srcs, KVec::new_in(&self.live));
        if srcs.is_empty() { return Ok(true); }
        if depth > 4 { return Ok(false); }
        while let Some(s) = srcs.pop() {
            if m.cur_nested.as_ref().is_some_and(|(c, _)| c.as_slice() == s.as_slice())
                || m.nested_chunks.iter().any(|p| p.src.as_slice() == s.as_slice())
                || m.nested_queue.iter().any(|(q, _)| q.as_slice() == s.as_slice())
            { continue; }
            if m.nested_chunks.len() + m.nested_queue.len() >= 64 { return Ok(false); }
            m.nested_queue.try_push((s, depth))?;
        }
        Ok(true)
    }

    fn bc_nested_start_next(&mut self) -> Result<(), Fail> {
        let m = &mut self.vm.bc;
        let Some((src, depth)) = m.nested_queue.pop() else {
            if let Some(saved) = m.outer_saved.take() {
                let PreSaved { pool, front, chunk, fn_spans } = KBox::into_inner(saved);
                (m.pool, m.front, m.chunk, m.fn_spans) = (pool, front, Some(chunk), fn_spans);
                (m.writing, m.checking, m.cur_nested) = (None, None, None);
            }
            return Ok(());
        };
        let mut pool = Pool::new(&self.live);
        pool.src = bytes_in(&src, &self.live)?;
        (m.pool, m.front, m.writing, m.checking, m.chunk) = (pool, Front::new(&self.live), Some(Emitter::new(&self.live)), None, None);
        (m.fn_spans, m.cur_nested) = (KVec::new_in(&self.live), Some((src, depth)));
        Ok(())
    }

    fn bc_nested_finish(&mut self, chunk: Option<KRc<Chunk>>) -> Result<bool, Fail> {
        if let Some(depth) = self.vm.bc.cur_nested.as_ref().map(|c| c.1) {
            if chunk.is_some() && !self.bc_nested_enqueue(depth.saturating_add(1))? { return Ok(false); }
            let Some((src, _)) = self.vm.bc.cur_nested.take() else { return Ok(false); };
            let m = &mut self.vm.bc;
            let compiled = chunk.map(|c| (core::mem::replace(&mut m.pool, Pool::new(&self.live)), c, core::mem::replace(&mut m.fn_spans, KVec::new_in(&self.live))));
            m.nested_chunks.try_push(PreChunk { src, compiled })?;
            return self.bc_nested_start_next().map(|()| true);
        }
        if !self.bc_nested_enqueue(1)? { return Ok(false); }
        let Some(chunk) = chunk else { return Ok(true); };
        if self.vm.bc.nested_queue.is_empty() { self.vm.bc.chunk = Some(chunk); return Ok(true); }
        let m = &mut self.vm.bc;
        let saved = PreSaved {
            pool: core::mem::replace(&mut m.pool, Pool::new(&self.live)),
            front: core::mem::replace(&mut m.front, Front::new(&self.live)),
            chunk, fn_spans: core::mem::replace(&mut m.fn_spans, KVec::new_in(&self.live)),
        };
        m.outer_saved = Some(KBox::try_new_in(saved, &self.live).map_err(|(_, e)| e)?);
        self.bc_nested_start_next().map(|()| true)
    }
}

const EOF_MSGS: [&[u8]; 6] = [
    b"Expected RPAREN, got EOF", b"Expected RBRACE, got EOF", b"Expected THEN, got EOF",
    b"syntax error near unexpected token `fi'", b"Expected DO, got EOF", b"syntax error near unexpected token `done'",
];
pub(super) enum End { Unsupported, Syntax(u32, u32, &'static [u8]), Unexpected(u32, u32, u32, u32) }
pub(super) struct Front {
    pub(super) stage: u8, at: usize, pub(super) units: u64, pub(super) blank: bool, pub(super) ascii: bool, pub(super) has_nl: bool,
    line_start: bool, norm_q: u8, norm_esc: bool, norm_cmt: bool, norm_lt: bool, pub(super) norm_hd: bool, pub(super) norm: KBytes, nh: NormHd,
    pub(super) lex: lex::Lex, pub(super) pending: Option<lex::Tok>,
    frames: KVec<u8>, word: usize, had_cmd: bool, set_st: u8, trap_st: u8, pub(super) trap_depth: u8, pub(super) trap_acts: KVec<KBytes>, unset_args: bool, wrap_st: u8, nested_st: u8, xargs_repl: bool, shopt_st: u8, comp_st: u8, pub(super) cwd_chg: bool, pub(super) has_rel_redir: bool,
    pub(super) nested_srcs: KVec<KBytes>,
    opens: KVec<Open>, ends: KVec<Patch>, sc: Option<Patch>, scan: Option<Scan>, pipe: PipeState, pub(super) err: Option<End>,
    child: Option<KBox<Front>>, capture: bool, eof: bool, pub(super) wd: KBytes, nest: u8, csite: Option<Patch>, cond: u8, cmd_buf: KBytes,
    redir_fd: Option<u32>, expect_redir: Option<(u32, u32)>, redirs: KVec<(u32, u32, u32, u32, u16)>, redir_idx: usize, has_redir: bool,
    depth: u32, count: u32, asg: bool, closed: bool, fst: u8, stmt: bool,
    cop: u32, pneg: bool, cneg: bool, cand: KVec<Patch>, cor: KVec<Patch>, clev: KVec<(usize, usize, bool)>,
    arr: Option<ArrLit>, decl: Option<DeclSt>,
    // Unbound-variable and fatal expansion bookkeeping: see `use_var` and `pexp_ok`.
    pub(super) nounset: bool, pub(super) deep: bool, pvar: bool, pfatal: bool,
    // Definition state, name and body depth; loop jump kind and count, pending jumps, an escaping compound.
    fdef: u8, fname: (u32, u32), fdepth: u8, lj: u8, ln: u32, jumps: KVec<(usize, bool, Patch)>, gjmp: bool,
    pub(super) fn_spans: KVec<(u32, u32, u32)>,
    // A closed compound that admits redirects, the pending skip over its redirect entry and that entry.
    cok: bool, cskip: Option<Patch>, cent: u32,
    // Pending EOF-terminated here-doc newline position (`nl - 1` is `\n`), last emitted line, and deferred root `}`/`)`.
    hd_nl: u32, last_line: u32, deferred: Option<End>, pub(super) def_err: bool,
    pub(super) word_only: u8,
    // Exec-time alias tracking for compile-time validation (SZ-BC2 S7b).
    pub(super) in_alias: bool, pub(super) expand_aliases: bool, alias_st: bool, pub(super) alias_bad: bool, pub(super) alias_depth: u8, pub(super) dyn_cmd: bool,
}
// Normalizer here-docs: source delimiter spans with tab stripping, the head, a body line in progress
// with its deferred tabs, matched delimiter bytes and mismatch, verbatim operand bytes, a line begun outside quotes.
struct NormHd { q: KVec<(u32, u32, bool)>, head: usize, line: bool, tabs: usize, k: usize, dead: bool, skip: usize, out: bool }
impl NormHd {
    // A body line is copied verbatim; a closing line keeps only its delimiter. Matching bytes wait, so nothing is undone.
    fn byte(&mut self, src: &[u8], b: Option<u8>, out: &mut KBytes) -> Result<bool, MemError> {
        let Some(&(s, e, strip)) = self.q.get(self.head) else { self.line = false; return Ok(true) };
        let d = src.get(s as usize..e as usize).unwrap_or(b"");
        let Some(b) = b else {
            let closed = !self.dead && self.k == d.len();
            if !self.dead && !closed { for _ in 0..self.tabs { out.try_push(b'\t')?; } }
            if !self.dead { out.try_extend_from_slice(d.get(..self.k).unwrap_or(b""))?; }
            self.head += usize::from(closed);
            (self.line, self.tabs, self.k, self.dead) = (false, 0, 0, false);
            return Ok(true);
        };
        if self.dead { out.try_push(b)?; }
        else if strip && self.k == 0 && b == b'\t' { self.tabs += 1; }
        else if d.get(self.k) == Some(&b) { self.k += 1; }
        else {
            for _ in 0..self.tabs { out.try_push(b'\t')?; }
            out.try_extend_from_slice(d.get(..self.k).unwrap_or(b""))?;
            out.try_push(b)?;
            self.dead = true;
        }
        Ok(self.tabs <= lex::SCAN_STEP)
    }
}
// An open `name=(...)` literal: slots base, first element word and append flag.
#[derive(Clone, Copy)]
struct ArrLit { base: u32, w0: usize, ns: u32, ne: u32 }
// A declare-family command in progress: kind, attribute flags, option state, arg count, name span and raw fallback.
#[derive(Clone, Copy)]
struct DeclSt { kind: u8, flags: u16, opts: bool, no_arr: bool, args: u32, wg: u8, first_pc: u32, ns: u32, ne: u32, raw: bool, fa: u32, fb: u32, ga: u32, gb: u32 }
use super::arrays::{arr_list, D_DECLARE, D_EXPORT, D_LOCAL, D_READONLY, F_APP, F_ASSOC, F_DECL, F_EXPORT, F_FIRST, F_INDEX, F_INT, F_LOWER, F_READONLY, F_TYPESET, F_UPPER, F_VAL, F_WG_ONLY, KIND_SHIFT};
// Pending pipeline entry jump, stage start, multi-stage flag, `!` negation and simple marker.
#[derive(Default)]
struct PipeState { p_jump: Option<Patch>, p_start: u32, jump: Option<Patch>, start: u32, active: bool, neg: bool, simple: bool }
// One open compound: pending false branch, outer `&&`/`||` site, end patch base, loop head, for header and outer pipe.
#[derive(Default)]
// A C-style for keeps its step span in `name`; a case keeps its pending `;&` jump in `fall`.
struct Open { site: Option<Patch>, sc: Option<Patch>, base: usize, top: u32, n: u32, slot: u32, name: (u32, u32), els: bool, until: bool, is_for: bool, pipe: PipeState, cfor: bool, fall: Option<Patch>, esc: u8, bd: u32 }
// A word scan in progress: cursor, pending run, ANSI-C end/state, quote mode and destination.
#[derive(Clone, Copy)]
struct Scan { beg: usize, at: usize, end: usize, run: usize, ansic_end: usize, q: u8, dqe: bool, kind: u8, name: (u32, u32), ansi: quote::AnsiRun }
const K_ARG: u8 = 0;
const K_ASG: u8 = 1;
const K_LIST: u8 = 2;
// A `declare`-family operand value and an array literal element word.
const K_DECL: u8 = 3;
const K_ELEM: u8 = 4;
const K_APND: u8 = 5;
// Operands of `[[ a == b ]]`: neither splits nor globs. A pattern admits no unquoted name.
const K_COND: u8 = 6;
const K_CMD: u8 = 7;
const K_REDIR: u8 = 8;
const K_PAT: u8 = 9;
const K_RE: u8 = 10;
// An unquoted here-doc body (quoted from its start, `"` literal) and a here-string word.
const K_BODY: u8 = 11;
const K_HERE: u8 = 12;
// Binary condition operators in shared table order; a single `=` compares as `==`.
const COPS: [&[u8]; 12] = [b"==", b"!=", b"<", b">", b"-eq", b"-ne", b"-lt", b"-le", b"-gt", b"-ge", b"=~", b"="];

// Rejects non-literal redirect targets before any command executes. A literal target
// reaches the shared device, host-mount and descriptor services at run time.
// Returns (bad, is_relative).
fn static_redir_bad(src: &Pool, w: (u32, u32, u16), proc_out: bool) -> Result<(bool, bool), Fail> {
    let (start, end, flags) = w;
    let raw = src.slice(start as usize, end as usize).ok_or(code::Fault::Invalid)?;
    if flags & u16::from(lex::W_VAR) != 0 { return Ok((!(proc_out && raw.starts_with(b">(")), false)); }
    let mut first = None;
    if flags & u16::from(lex::W_SPECIAL) != 0 {
        if raw.len() > 2048 { return Ok((true, false)); }
        let (mut i, mut q) = (0, 0u8);
        while let Some(&b) = raw.get(i) {
            if q == 2 { if b == b'\'' { q = 0; } else if first.is_none() { first = Some(b); } i += 1; continue; }
            match (b, raw.get(i + 1).copied()) {
                (b'\'', _) if q == 0 => { q = 2; i += 1; }
                (b'"', _) => { q ^= 1; i += 1; }
                (b'\\', Some(b'\n')) => i += 2,
                (b'\\', Some(c)) if q == 0 || matches!(c, b'$' | b'`' | b'"' | b'\\') => { if first.is_none() { first = Some(c); } i += 2; }
                (b'$' | b'`', _) => return Ok((true, false)),
                _ if q == 0 && matches!(b, b'*' | b'?' | b'[' | b'~' | b'{' | b'}') => return Ok((true, false)),
                _ => { if first.is_none() { first = Some(b); } i += 1; }
            }
        }
    } else {
        first = raw.first().copied();
    }
    Ok((false, first != Some(b'/')))
}

// Line and pipeline status variables are not maintained by this engine yet.
fn plain(name: &[u8]) -> bool {
    name.len() <= 128 && !matches!(name, b"LINENO" | b"PIPESTATUS" | b"FUNCNAME" | b"BASH_LINENO" | b"BASH_SOURCE") && (syntax::identifier(name) || matches!(name, b"?" | b"#" | b"@" | b"*")
        || (!name.is_empty() && name.iter().all(u8::is_ascii_digit)))
}

// An arithmetic expansion evaluated by the shared arithmetic, which reports
// value errors: the bytes after the dollar sign.
fn arith(rest: &[u8]) -> Option<usize> {
    Some(lex::arith_end(rest.strip_prefix(b"((")?, false)? + 4)
}

// Name offsets after the dollar sign and the bytes consumed, for plain parameters only.
fn param(rest: &[u8]) -> Option<(usize, usize, usize)> {
    let first = *rest.first()?;
    if first == b'{' {
        let close = rest.iter().take(130).position(|&c| c == b'}')?;
        let inner = rest.get(1..close)?;
        // A `:-` default holds literal bytes only. The span keeps it after the name.
        let name = match inner.iter().position(|&c| c == b':') {
            Some(p) if inner.get(p + 1) == Some(&b'-') && inner.get(p + 2..)?.iter().all(|&c| c.is_ascii_alphanumeric() || b" _.,/+=@%^:!-".contains(&c)) => inner.get(..p)?,
            _ => return brace_inner(inner).then_some((1, close, close + 1)),
        };
        return (plain(name) && (name.len() == inner.len() || !matches!(name, b"@" | b"*" | b"#"))).then_some((1, close, close + 1));
    }
    let n = if syntax::ident_start(first) { rest.iter().take(129).take_while(|&&c| syntax::ident_byte(c)).count() } else { 1 };
    plain(rest.get(..n)?).then_some((0, n, n))
}

// `${name[sub]}`, `${name[@]}`, `${name[*]}` and their `${#...}` forms: a plain
// parameter, a `#` length prefix, and a bracket subscript or list suffix.
fn brace_inner(inner: &[u8]) -> bool {
    if plain(inner) { return true; }
    let rest = inner.strip_prefix(b"#").unwrap_or(inner);
    let Some(p) = rest.iter().position(|&c| c == b'[') else { return syntax::identifier(rest) };
    let (Some(base), Some(sub)) = (rest.get(..p), rest.get(p + 1..).and_then(|s| s.strip_suffix(b"]"))) else {
        return false;
    };
    syntax::identifier(base)
        && !sub.is_empty()
        && sub.len() <= 64
        && !sub.contains(&b'[')
        && !sub.contains(&b']')
}

// `name[sub]`, `name=` / `name+=` and `name[sub]=` / `name[sub]+=`: the lhs bytes
// before the first `=`, validated. Returns (lhs, append).
fn assign_lhs(lhs: &[u8]) -> Option<(&[u8], bool)> {
    let (base, append) = match lhs.strip_suffix(b"+") { Some(b) => (b, true), None => (lhs, false) };
    let ok = if syntax::identifier(base) {
        !matches!(base, b"LINENO" | b"PIPESTATUS")
    } else if let Some((b, sub)) = split_sub(base) {
        syntax::identifier(b) && !matches!(b, b"LINENO" | b"PIPESTATUS") && !sub.is_empty()
            && sub.len() <= 64 && !sub.contains(&b'[') && !sub.contains(&b']')
    } else {
        false
    };
    ok.then_some((base, append))
}
use crate::fiber::param::split_sub;

// A command-start word `name=`, `name+=`, `name[sub]=` or `name[sub]+=value`:
// name span, the `=` offset and the append flag.
fn assign_word(text: &[u8], start: u32) -> Option<(u32, u32, u32, bool)> {
    let eq = text.iter().position(|&b| b == b'=')?;
    let (base, append) = assign_lhs(text.get(..eq)?)?;
    Some((start, start + base.len() as u32, start + eq as u32, append))
}
impl Front {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            stage: 0, at: 0, units: 0, blank: true, ascii: true, has_nl: false, line_start: true, norm_q: 0,
            norm_esc: false, norm_cmt: false, norm_lt: false, norm_hd: false, norm: KBytes::new_in(live),
            nh: NormHd { q: KVec::new_in(live), head: 0, line: false, tabs: 0, k: 0, dead: false, skip: 0, out: true }, lex: lex::Lex::new(live),
            pending: None, frames: KVec::new_in(live), word: 0, had_cmd: false, set_st: 0, trap_st: 0, trap_depth: 0, trap_acts: KVec::new_in(live), unset_args: false, wrap_st: 0, nested_st: 0, xargs_repl: false, shopt_st: 0, comp_st: 0, cwd_chg: false, has_rel_redir: false,
            nested_srcs: KVec::new_in(live),
            opens: KVec::new_in(live), ends: KVec::new_in(live), sc: None, scan: None, pipe: PipeState::default(), err: None,
            child: None, capture: false, eof: false, wd: KBytes::new_in(live), nest: 0, csite: None, cond: 0, cmd_buf: KBytes::new_in(live),
            redir_fd: None, expect_redir: None, redirs: KVec::new_in(live), redir_idx: 0, has_redir: false,
            depth: 0, count: 0, asg: false, closed: false, fst: 0, stmt: false,
            arr: None, decl: None,
            cop: 0, pneg: false, cneg: false, cand: KVec::new_in(live), cor: KVec::new_in(live), clev: KVec::new_in(live),
            nounset: false, deep: false, pvar: false, pfatal: false,
            fdef: 0, fname: (0, 0), fdepth: 0, lj: 0, ln: 0, jumps: KVec::new_in(live), gjmp: false, fn_spans: KVec::new_in(live), cok: false, cskip: None, cent: 0,
            hd_nl: 0, last_line: 0, deferred: None, def_err: false, word_only: 0,
            in_alias: false, expand_aliases: false, alias_st: false, alias_bad: false, alias_depth: 0, dyn_cmd: false,
        }
    }
    pub(super) fn begin_norm(&mut self) { (self.stage, self.at, self.units) = (1, 0, 0); }
    pub(super) fn redir_need(&self, cwd: usize) -> u64 {
        if let Some(c) = self.child.as_deref() { return c.redir_need(cwd); }
        if self.expect_redir.is_some() {
            if let Some(lex::Tok::Word { start, end, .. }) = self.pending {
                return 1 + ((end - start).min(2048) as usize + cwd) as u64 / BYTE_CHUNK as u64;
            }
        }
        1
    }
    pub(super) fn step_scan(&mut self, src: &[u8]) -> Result<bool, Fail> {
        let end = lex::step_end(src, self.at);
        let chunk = src.get(self.at..end).ok_or(code::Fault::Invalid)?;
        self.at = end;
        if chunk.is_ascii() {
            self.units += chunk.len() as u64;
            self.blank &= chunk.iter().all(|&b| matches!(b, b'\t'..=b'\r' | b' '));
        } else {
            self.ascii = false; self.units += syntax::utf16_len(chunk);
            self.blank &= !chunk.utf8_chunks().any(|c| !c.invalid().is_empty() || c.valid().chars().any(|ch| !syntax::space(ch)));
        }
        self.has_nl |= chunk.contains(&b'\n');
        Ok(self.at == src.len())
    }
    pub(super) fn step_norm(&mut self, src: &[u8]) -> Result<bool, Fail> {
        let end = lex::step_end(src, self.at);
        let chunk = src.get(self.at..end).ok_or(code::Fault::Invalid)?;
        self.at = end;
        let before = self.norm.len();
        let mut i = 0;
        while i < chunk.len() {
            if self.nh.line || self.nh.skip > 0 {
                let Some(&b) = chunk.get(i) else { break; };
                i += 1;
                if self.nh.skip > 0 { self.nh.skip -= 1; self.norm.try_push(b)?; continue; }
                if !self.nh.byte(src, (b != b'\n').then_some(b), &mut self.norm)? { self.norm_hd = true; return Ok(true); }
                if b == b'\n' {
                    self.norm.try_push(b)?;
                    (self.line_start, self.nh.out, self.nh.line) = (self.norm_q == 0, self.norm_q == 0, self.nh.head < self.nh.q.len());
                }
                continue;
            }
            if self.line_start && self.norm_q == 0 {
                let valid = chunk.get(i..).unwrap_or(b"").utf8_chunks().next().map_or("", |c| c.valid());
                i += valid.len() - valid.trim_start_matches(|c| c != '\n' && syntax::space(c)).len();
                let Some(&b) = chunk.get(i) else { break; };
                if b == b'\n' { self.norm.try_push(b'\n')?; i += 1; continue; }
                self.line_start = false;
            }
            let Some(&b) = chunk.get(i) else { break; };
            let cmt_ok = b == b'#' && self.norm_q == 0 && !self.norm_cmt && !self.norm_esc
                && (self.norm.is_empty() || preceding_space(&self.norm));
            self.norm.try_push(b)?; i += 1;
            // A newline inside quotes continues the word: the next line keeps its blanks.
            if b == b'\n' {
                (self.line_start, self.norm_cmt, self.norm_esc, self.norm_lt) = (self.norm_q == 0, false, false, false);
                (self.nh.out, self.nh.line) = (self.norm_q == 0, self.nh.head < self.nh.q.len());
            }
            else {
                self.line_start = false;
                if self.norm_cmt { continue; }
                else if self.norm_esc { (self.norm_esc, self.norm_lt) = (false, false); }
                else if cmt_ok { (self.norm_cmt, self.norm_lt) = (true, false); }
                else {
                    let was_lt = self.norm_lt;
                    self.norm_lt = false;
                    match (self.norm_q, b) {
                        (b'\'', b'\'') | (b'"', b'"') => self.norm_q = 0, (b'\'', _) => {}
                        (_, b'\\') => self.norm_esc = true, (0, b'\'' | b'"') => self.norm_q = b,
                        // A delimiter is read on the source; its operand bytes are copied verbatim.
                        (0, b'<') if was_lt => {
                            let at = end - chunk.len() + i;
                            let strip = src.get(at) == Some(&b'-');
                            let mut j = at + usize::from(strip);
                            while matches!(src.get(j), Some(b' ' | b'\t')) { j += 1; }
                            let q = src.get(j).copied().filter(|b| matches!(b, b'\'' | b'"'));
                            j += usize::from(q.is_some());
                            let s0 = j;
                            while src.get(j).is_some_and(|&b| syntax::ident_byte(b) || b == b'-') && j - s0 <= lex::SCAN_STEP { j += 1; }
                            if !self.nh.out || j - s0 > lex::SCAN_STEP { self.norm_hd = true; return Ok(true); }
                            if j > s0 && q.is_none_or(|q| src.get(j) == Some(&q)) {
                                self.nh.q.try_push((s0 as u32, j as u32, strip))?;
                                j += usize::from(q.is_some());
                            }
                            self.nh.skip = j - at;
                        }
                        (0, b'<') => self.norm_lt = true,
                        _ => {}
                    }
                }
            }
        }
        if self.at == src.len() && self.nh.line { self.nh.byte(src, None, &mut self.norm)?; }
        self.units += syntax::utf16_len(self.norm.get(before..).unwrap_or(b""));
        Ok(self.at == src.len())
    }
    fn begin_stage(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        if self.pipe.jump.is_none() {
            if !self.pipe.active {
                self.pipe.p_jump = Some(code.branch(JUMP, 0)?);
                self.pipe.p_start = code.pc()?;
            }
            self.pipe.jump = Some(code.branch(JUMP, 0)?);
            self.pipe.start = code.pc()?;
        }
        Ok(())
    }
    fn finish_stage(&mut self, has_next: bool, code: &mut Emitter) -> Result<(), Fail> {
        let jump = self.pipe.jump.take().ok_or(code::Fault::Invalid)?;
        let start = self.pipe.start;
        let s_end = code.pc()?;
        code.emit(MARK, &[M_STAGE_END])?;
        let skip = code.branch(JUMP, 0)?;
        code.patch(jump, code.pc()?)?;
        if !self.pipe.active {
            code.emit(MARK, &[M_PIPE])?;
            self.pipe.active = true;
        }
        code.emit(STAGE, &[u32::from(has_next), s_end])?;
        code.emit(JUMP, &[start])?;
        code.patch(skip, code.pc()?)?;
        Ok(())
    }
    fn emit_line(&mut self, line: u32, code: &mut Emitter) -> Result<(), Fail> {
        if line != 0 && line != self.last_line && line <= 0x7F_FFFF {
            code.emit(MARK, &[code::pack_line(line)])?;
            self.last_line = line;
        }
        Ok(())
    }
    fn push_frame(&mut self, k: u8) -> Result<Option<End>, Fail> {
        if self.frames.len() >= syntax::DEPTH_CAP as usize || self.count >= syntax::TOP_STMT_CAP as u32 { return Ok(Some(End::Unsupported)); }
        self.frames.try_push(k)?;
        self.last_line = 0;
        let pipe = core::mem::take(&mut self.pipe);
        self.opens.try_push(Open { pipe, sc: self.sc.take(), ..Open::default() })?;
        Ok(None)
    }
    fn pop_frame(&mut self) -> Result<Open, Fail> {
        self.cok = self.frames.pop() != Some(func::F_BODY);
        self.count += 1;
        self.last_line = 0;
        (self.closed, self.had_cmd, self.stmt) = (true, true, true);
        let mut o = self.opens.pop().ok_or(code::Fault::Invalid)?;
        (self.gjmp, self.cok) = (o.esc & 1 != 0, self.cok && o.esc == 0);
        self.pipe = core::mem::take(&mut o.pipe);
        self.sc = o.sc.take();
        Ok(o)
    }
    // A subshell (frame 0) runs its body as an isolated stage; a group (frame 1) inline.
    fn open(&mut self, k: u8, code: &mut Emitter) -> Result<Option<End>, Fail> {
        self.begin_stage(code)?;
        let n = self.count;
        if let Some(e) = self.push_frame(k)? { return Ok(Some(e)); }
        code.emit(MARK, &[if k == 0 { M_SUB } else { M_GROUP }])?;
        let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
        o.n = n;
        if k == 0 { o.site = Some(code.branch(STAGE, 2)?); }
        Ok(None)
    }
    fn close(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
        if o.n == self.count { code.emit(STATUS, &[0])?; }
        if let Some(site) = o.site.take() {
            code.patch(site, code.pc()?)?;
            code.emit(MARK, &[M_STAGE_END])?;
        }
        self.pop_frame().map(drop)
    }
    fn flush_cmd(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if self.lj != 0 { return self.loop_jump(code); }
        let decl = self.decl.take();
        // A bare declare-family call (`declare`, `typeset`, `export`, `readonly`) runs natively.
        if let Some(d) = decl {
            if d.first_pc != u32::MAX {
                code.set_decl_wg(d.first_pc, d.wg)?;
            } else if d.args == 0 && !d.raw && d.kind != D_LOCAL {
                code.emit(LIT, &[d.ns, d.ne])?;
                code.emit(END_WORD, &[])?;
                self.word = 1;
                // A bare `declare -a`/`-A` listing selects by the kind flags, which the
                // native invoke would otherwise lose: replay one such flag word.
                if d.kind == D_DECLARE {
                    let span = if d.ga != 0 { Some((d.ga, d.gb)) } else if d.fa != 0 { Some((d.fa, d.fb)) } else { None };
                    if let Some((s, e)) = span {
                        code.emit(LIT, &[s, e])?;
                        code.emit(END_WORD, &[])?;
                        self.word += 1;
                    }
                }
                if d.wg > 0 { code.emit(MARK, &[pack_decl(F_WG_ONLY) | (u32::from(d.wg) << 25)])?; }
            }
        }
        if self.word > 0 || self.asg || self.has_redir || decl.is_some() {
            if self.expand_aliases && self.has_redir && self.word > 0 && !self.in_alias { self.alias_bad = true; }
            if self.count >= syntax::TOP_STMT_CAP as u32 { return Ok(Some(End::Unsupported)); }
            (self.count, self.stmt, self.pipe.simple) = (self.count + 1, true, true);
            if self.word > 0 { code.emit(INVOKE, &[self.depth, u32::try_from(self.word).map_err(|_| Fail::Arguments)?])?; }
            else if decl.is_none() {
                code.emit(STATUS, &[code::ASSIGNED])?;
            } else {
                // A decl-only command carries the status its DECL and AEND ops set (0, or
                // 1 after a failed operand or a `local` outside a function).
                code.emit(STATUS, &[code::KEEP])?;
            }
        }
        if matches!(self.nested_st & !N_FIND_BIT, N_SH_OPT | N_SH_SRC) { return Ok(Some(End::Unsupported)); }
        (self.word, self.set_st, self.trap_st, self.unset_args, self.wrap_st, self.nested_st, self.xargs_repl, self.shopt_st, self.comp_st, self.alias_st, self.asg, self.has_redir) = (0, 0, 0, false, 0, 0, false, 0, 0, false, false, false); Ok(None)
    }
    fn end_pipe(&mut self, and_or: bool, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if let Some(e) = self.flush_cmd(code)? { return Ok(Some(e)); }
        (self.pvar, self.pfatal, self.gjmp, self.cok) = (false, false, false, false);
        let ran = self.pipe.active || self.pipe.jump.is_some();
        if !ran {
            return Ok(self.pipe.neg.then_some(End::Unsupported));
        }
        let neg = self.pipe.neg;
        let wrap = neg;
        let p_jump = self.pipe.p_jump.take();
        if self.pipe.active {
            if self.pipe.jump.is_none() { return Ok(Some(End::Unsupported)); }
            self.finish_stage(false, code)?;
            code.emit(MARK, &[M_PIPE_END])?;
            self.pipe.active = false;
        } else if let Some(jump) = self.pipe.jump.take() {
            code.patch(jump, self.pipe.start)?;
            if self.pipe.simple { code.emit(MARK, &[M_PIPE_ONE])?; }
        }
        self.pipe.simple = false;
        if neg {
            code.emit(NOT, &[])?;
            self.pipe.neg = false;
        }
        if let Some(pj) = p_jump {
            if wrap {
                let over = code.branch(JUMP, 0)?;
                code.patch(pj, code.pc()?)?;
                code.emit(MARK, &[M_C_PUSH])?;
                code.emit(JUMP, &[self.pipe.p_start])?;
                code.patch(over, code.pc()?)?;
                code.emit(MARK, &[M_C_POP])?;
            } else {
                code.patch(pj, self.pipe.p_start)?;
            }
        }
        if let Some(site) = self.sc.take() {
            if and_or {
                code.patch(site, code.pc()?)?;
            } else {
                let skip = code.branch(JUMP, 0)?;
                code.patch(site, code.pc()?)?;
                code.emit(MARK, &[M_SAFE])?;
                code.patch(skip, code.pc()?)?;
            }
        }
        Ok(None)
    }
    fn end_stmt(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if let Some(e) = self.end_pipe(false, code)? { return Ok(Some(e)); }
        if self.stmt {
            code.emit(MARK, &[M_CHECK])?;
            if self.frames.is_empty() { code.emit(MARK, &[M_STMT])?; }
        }
        self.stmt &= !self.frames.is_empty();
        Ok(None)
    }
    fn check_cmd(&mut self, text: &[u8], shell: &Shell) -> bool {
        let custom = shell.is_custom(text);
        self.set_st = u8::from(text == b"set");
        self.trap_st = u8::from(!custom && text == b"trap");
        self.unset_args = text == b"unset";
        self.shopt_st = u8::from(text == b"shopt");
        self.comp_st = if !custom && text == b"compgen" { 9 } else { u8::from(!custom && text == b"complete") };
        self.alias_st = !custom && text == b"alias";
        if !custom && (matches!(text, b"declare" | b"typeset" | b"readonly" | b"export" | b"local")
            || (self.in_alias && matches!(text, b"alias" | b"command" | b"builtin" | b"set" | b"shopt" | b"unset" | b"trap" | b"compgen" | b"complete" | b"compopt" | b"history"))
            || ((self.wrap_st != 0 || self.nested_st != 0) && text == b"alias"))
        { self.alias_bad = true; }
        self.wrap_st = if !custom && text == b"command" { 1 } else if !custom && text == b"builtin" { 2 } else { 0 };
        self.nested_st = if custom { 0 } else { match text {
            b"env" => N_ENV,
            b"timeout" => N_TO_OPT,
            b"xargs" => N_XARGS,
            b"time" => N_TIME,
            b"find" => N_FIND | N_FIND_BIT,
            _ => 0,
        }};
        self.cwd_chg |= !custom && matches!(text, b"cd" | b"pushd" | b"popd");
        let bad_builtin = Fiber::bc_is_builtin(text)
            && !builtins::is_admitted(text)
            && !(custom && Fiber::bc_is_ext_builtin(text));
        let bad_nested = !custom && matches!(text, b"bash" | b"sh");
        !(text.contains(&b'/') || bad_builtin || bad_nested) && self.body_cmd_ok(text)
    }
    fn check_nested_target(&mut self, text: &[u8], shell: &Shell) -> bool {
        let custom = shell.is_custom(text);
        if text.contains(&b'/') { return false; }
        if !custom && matches!(text, b"bash" | b"sh") {
            if self.xargs_repl { return false; }
            self.nested_st = N_SH_OPT;
            return true;
        }
        if !custom && !builtins::is_admitted(text) && shell.command(text).is_none() { return false; }
        self.check_cmd(text, shell)
    }
    fn check_sh_src(&mut self, src: &Pool, w: (u32, u32, u8)) -> Result<bool, Fail> {
        if self.trap_depth > 0 { return Ok(false); }
        let (start, end, flags) = w;
        let in_find = self.nested_st & N_FIND_BIT != 0;
        let raw = src.slice(start as usize, end as usize).unwrap_or(b"");
        if in_find && (raw == b"+" || raw == b"\\;" || (flags == lex::W_QUOTED && raw == b";")
            || (flags == lex::W_QUOTED | lex::W_SPECIAL && matches!(raw, b"';'" | b"\";\""))) {
            return Ok(false);
        }
        let Some(decoded) = decode_lit_arg(raw, flags, self.frames.budget())? else { return Ok(false); };
        if in_find && decoded.windows(2).any(|w| w == b"{}") { return Ok(false); }
        if self.nested_srcs.len() >= 64 { return Ok(false); }
        self.nested_srcs.try_push(decoded)?;
        self.nested_st = if in_find { N_FIND_ARG | N_FIND_BIT } else { N_SH_ARGS };
        Ok(true)
    }
    fn check_nested_arg(&mut self, text: &[u8], flags: u8, shell: &Shell) -> bool {
        let in_find = self.nested_st & N_FIND_BIT != 0;
        let st = self.nested_st & !N_FIND_BIT;
        let special = flags & (lex::W_QUOTED | lex::W_SPECIAL) != 0;
        let ok = match st {
            N_ENV_ARG => { self.nested_st = N_ENV; true }
            N_TO_ARG => { self.nested_st = N_TO_OPT; true }
            N_XARGS_ARG => { self.nested_st = N_XARGS; true }
            N_TIME_ARG => { self.nested_st = N_TIME; true }
            N_FIND_VAL => { self.nested_st = N_FIND; true }
            N_SH_ARGS => true,
            N_ENV if flags & lex::W_EQ != 0 => true,
            _ if special && st != N_FIND_ARG => return false,
            N_SH_OPT if text == b"-c" => { self.nested_st = N_SH_SRC; true }
            N_SH_OPT => false,
            N_ENV if text == b"-u" => { self.nested_st = N_ENV_ARG; true }
            N_ENV if matches!(text, b"-i" | b"--ignore-environment" | b"-")
                || text.starts_with(b"-u") || text.starts_with(b"--unset=")
                || (text.len() > 1 && text.first() == Some(&b'-') && text.iter().skip(1).all(|&b| matches!(b, b'i' | b'u'))) => true,
            N_ENV if text.starts_with(b"-") && text.len() > 1 => false,
            N_TO_OPT if matches!(text, b"-s" | b"-k" | b"--signal" | b"--kill-after") => { self.nested_st = N_TO_ARG; true }
            N_TO_OPT if matches!(text, b"--preserve-status" | b"--foreground")
                || text.starts_with(b"--signal=") || text.starts_with(b"--kill-after=")
                || text.starts_with(b"-s") || text.starts_with(b"-k") => true,
            N_TO_OPT if text.starts_with(b"-") && text.len() > 1 => false,
            N_TO_OPT => { self.nested_st = N_TO_CMD; true }
            N_XARGS if matches!(text, b"-I" | b"-d" | b"-n" | b"-P") => { self.xargs_repl |= text == b"-I"; self.nested_st = N_XARGS_ARG; true }
            N_XARGS if matches!(text, b"--null" | b"--verbose" | b"--no-run-if-empty")
                || (text.len() > 1 && text.first() == Some(&b'-') && text.iter().skip(1).all(|&b| matches!(b, b'0' | b'r' | b't'))) => true,
            N_XARGS if text.starts_with(b"-") && text.len() > 1 => false,
            N_TIME if matches!(text, b"-f" | b"-o" | b"--format" | b"--output") => { self.nested_st = N_TIME_ARG; true }
            N_TIME if matches!(text, b"-p" | b"--portability" | b"-v" | b"--verbose" | b"-a" | b"--append") => true,
            N_TIME if text == b"--" => { self.nested_st = N_TO_CMD; true }
            N_TIME if text.starts_with(b"-") && text.len() > 1 => false,
            N_FIND if text == b"-exec" => { self.nested_st = N_FIND_CMD; true }
            N_FIND if matches!(text, b"-name" | b"-iname" | b"-path" | b"-ipath" | b"-regex" | b"-iregex" | b"-type" | b"-size" | b"-mtime" | b"-mmin" | b"-maxdepth" | b"-mindepth" | b"-perm" | b"-user" | b"-group" | b"-newer") => { self.nested_st = N_FIND_VAL; true }
            N_FIND => true,
            N_FIND_ARG if text == b"+" || text == b"\\;" || (flags == lex::W_QUOTED && text == b";") || (flags == lex::W_QUOTED | lex::W_SPECIAL && matches!(text, b"';'" | b"\";\"")) => { self.nested_st = N_FIND; true }
            N_FIND_ARG if !special && text == b"-exec" => { self.nested_st = N_FIND_CMD; true }
            N_FIND_ARG if flags & lex::W_SPECIAL != 0 && !matches!(text, b"{}") => false,
            N_FIND_ARG => true,
            N_ENV | N_TO_CMD | N_XARGS | N_TIME | N_FIND_CMD => {
                let res = self.check_nested_target(text, shell);
                if res && in_find && self.nested_st == 0 && self.wrap_st == 0 {
                    self.nested_st = N_FIND_ARG;
                }
                res
            }
            _ => false,
        };
        if ok && in_find && self.nested_st != 0 { self.nested_st |= N_FIND_BIT; }
        ok
    }
    fn check_wrap_arg(&mut self, text: &[u8], flags: u8, shell: &Shell) -> bool {
        if self.wrap_st == 3 { return true; }
        if flags & (lex::W_QUOTED | lex::W_SPECIAL) != 0 { return false; }
        if self.wrap_st == 1 {
            if text == b"--" { self.wrap_st = 4; return true; }
            if text.len() > 1 && text.first() == Some(&b'-') {
                if text.iter().skip(1).any(|&b| matches!(b, b'v' | b'V')) { self.wrap_st = 3; return true; }
                if text.iter().skip(1).all(|&b| b == b'p') { return true; }
            }
        } else if self.wrap_st == 2 && text == b"--" { self.wrap_st = 4; return true; }
        self.check_cmd(text, shell)
    }
    fn check_shopt_arg(&mut self, text: &[u8], flags: u8) -> bool {
        let st = self.shopt_st;
        let special = flags & (lex::W_QUOTED | lex::W_SPECIAL) != 0;
        if st & 8 == 0 && !special && text == b"--" { self.shopt_st = st | 8; return true; }
        if st & 8 == 0 && special && st & 2 != 0 { return false; }
        if st & 8 == 0 && !special && text.len() > 1 && text.first() == Some(&b'-') {
            let mut next = st;
            for &b in &text[1..] {
                if matches!(b, b's' | b'u') { next |= 2; }
                if b == b'o' { next |= 4; }
            }
            self.shopt_st = next;
            return true;
        }
        // Mutating `-o` options must match `set -o` restrictions (fixed `noclobber`/`noglob`).
        if st & 6 == 6 {
            if special { return false; }
            if text == b"nounset" { self.nounset = true; return true; }
            return matches!(text, b"pipefail" | b"errexit");
        }
        if st & 2 != 0 && text == b"expand_aliases" { self.expand_aliases = true; }
        true
    }
    fn match_paren(s: &[u8]) -> Option<usize> {
        let (mut d, mut q, mut i) = (1u32, 0u8, 0usize);
        while let Some(&b) = s.get(i) {
            if q == b'\'' { if b == b'\'' { q = 0; } i += 1; continue; }
            if b == b'\\' { i += 2; continue; }
            if b == b'"' { q ^= b'"'; }
            else if b == b'\'' && q == 0 { q = b'\''; }
            else if q == 0 {
                if b == b'(' { d += 1; }
                else if b == b')' { d -= 1; if d == 0 { return Some(i); } }
            }
            i += 1;
        }
        None
    }
    fn front_admits(&self, src: &[u8], shell: &Shell) -> Result<bool, Fail> {
        if self.nest >= 3 { return Ok(false); }
        let live = self.frames.budget();
        let mut pool = Pool::new(live);
        pool.src = bytes_in(src, live)?;
        let (mut f, mut em) = (Front::new(live), Emitter::new(live));
        (f.nest, f.nounset, f.cwd_chg) = (self.nest + 1, self.nounset, self.cwd_chg);
        loop {
            match f.stage {
                0 => if f.step_scan(&pool.src)? { if f.blank { return Ok(true); } f.begin_norm(); },
                1 => if f.step_norm(&pool.src)? {
                    if f.norm_hd { return Ok(false); }
                    pool.src = core::mem::replace(&mut f.norm, KBytes::new_in(live));
                    pool.src_len = pool.src.len();
                    (f.lex.end, f.stage) = (pool.src_len, 2);
                },
                2 => if let Some(tok) = f.pending.take() {
                    if let Some(end) = f.step_tok(tok, &mut pool, shell, &mut em)? {
                        return Ok(!matches!(end, End::Unsupported));
                    }
                    if f.stage == 3 { return Ok(true); }
                } else {
                    match f.lex.step(&mut pool) {
                        Ok(tok) => f.pending = tok,
                        Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
                        Err(lex::LexErr::Unsupported) => return Ok(false),
                        Err(lex::LexErr::Syntax { .. }) => return Ok(true),
                    }
                },
                _ => return Ok(true),
            }
        }
    }
    fn has_case_kw(s: &[u8]) -> bool {
        let (mut i, mut q, mut cmd) = (0usize, 0u8, true);
        while let Some(&b) = s.get(i) {
            if q == b'\'' { if b == b'\'' { q = 0; } i += 1; continue; }
            if b == b'\\' { i += 2; continue; }
            if b == b'"' { q ^= b'"'; cmd = false; i += 1; continue; }
            if q == 0 && b == b'\'' { q = b'\''; cmd = false; i += 1; continue; }
            if q != 0 { i += 1; continue; }
            if b";\n|&(){}".contains(&b) { cmd = true; i += 1; continue; }
            if b.is_ascii_whitespace() { i += 1; continue; }
            if b == b'#' { while s.get(i).is_some_and(|&c| c != b'\n') { i += 1; } continue; }
            let a = i;
            while s.get(i).is_some_and(|&c| !c.is_ascii_whitespace() && !b";\n|&(){}'\"\\#".contains(&c)) { i += 1; }
            let w = s.get(a..i).unwrap_or(b"");
            if cmd && w == b"case" && !matches!(s.get(i), Some(b'\'' | b'"' | b'\\')) { return true; }
            cmd = matches!(w, b"then" | b"do" | b"else" | b"elif" | b"if" | b"while" | b"until" | b"!");
        }
        false
    }
    fn comp_word_admits(&self, s: &[u8], shell: &Shell) -> Result<bool, Fail> {
        let mut i = 0;
        while let Some(&b) = s.get(i) {
            if matches!(b, b'$' | b'<' | b'>') && s.get(i + 1) == Some(&b'(') {
                if b == b'$' && s.get(i + 2) == Some(&b'(') {
                    let Some(used) = arith(s.get(i + 1..).unwrap_or(b"")) else { return Ok(false); };
                    let body = s.get(i + 2..i + 1 + used).unwrap_or(b"");
                    if body.windows(2).any(|w| w == b"$(") || body.contains(&b'`') { return Ok(false); }
                    i += 1 + used;
                    continue;
                }
                let rest = s.get(i + 2..).unwrap_or(b"");
                let Some(end) = Self::match_paren(rest) else { return Ok(false); };
                let body = rest.get(..end).unwrap_or(b"");
                if Self::has_case_kw(body) { return Ok(false); }
                if !self.front_admits(body, shell)? { return Ok(false); }
                i += 3 + end;
                continue;
            }
            if b == b'`' {
                let rest = s.get(i + 1..).unwrap_or(b"");
                let Some(rel) = rest.iter().position(|&c| c == b'`') else { return Ok(false); };
                let body = rest.get(..rel).unwrap_or(b"");
                if body.contains(&b'\\') || !self.front_admits(body, shell)? { return Ok(false); }
                i += 2 + rel;
                continue;
            }
            i += 1;
        }
        Ok(true)
    }
    fn check_comp_arg(&mut self, text: &[u8], flags: u8, shell: &Shell) -> Result<bool, Fail> {
        let (is_gen, st) = (self.comp_st & 8 != 0, self.comp_st & 7);
        if st == 6 { return Ok(decode_lit_arg(text, flags, self.frames.budget())?.is_some()); }
        if st == 1 {
            if flags & lex::W_SPECIAL != 0 { return Ok(false); }
            let next = match text { b"-C" => 2, b"-W" => 4, b"-F" => 5, b"-A" | b"-G" | b"-X" | b"-P" | b"-S" | b"-o" => 3, b"--" => 6, _ => 1 };
            self.comp_st = next | (self.comp_st & 8);
            return Ok(true);
        }
        self.comp_st = 1 | (self.comp_st & 8);
        if !matches!(st, 2 | 4 | 5) { return Ok(true); }
        let Some(inner) = decode_lit_arg(text, flags, self.frames.budget())? else { return Ok(false); };
        if !is_gen { return Ok(true); }
        match st {
            2 => self.front_admits(&inner, shell),
            4 => self.comp_word_admits(&inner, shell),
            _ => Ok(true),
        }
    }
    fn fin(&mut self, kind: u8, name: (u32, u32), shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if kind == K_CMD {
            let cmd = core::mem::replace(&mut self.cmd_buf, KBytes::new_in(self.frames.budget()));
            if !self.check_cmd(&cmd, shell) { return Ok(Some(End::Unsupported)); }
        }
        if kind == K_BODY && self.hd_nl != 0 {
            let nl = core::mem::take(&mut self.hd_nl);
            code.emit(QUOTED, &[nl - 1, nl])?;
        }
        code.emit(END_WORD, &[])?;
        match kind {
            K_ASG => code.emit(SET, &[name.0, name.1])?,
            K_APND => code.emit(APND, &[name.0, name.1])?,
            K_DECL => code.emit(DECL, &[name.0, name.1])?,
            K_ELEM => {
                code.emit(ELEM, &[name.0, name.1])?;
                self.word = self.word.checked_add(1).ok_or(Fail::Arguments)?;
            }
            K_REDIR | K_HERE | K_BODY => code.emit(REDIRECT, &[name.0, self.depth.checked_add(self.word as u32).ok_or(Fail::Arguments)?])?,
            K_LIST => self.depth = self.depth.checked_add(1).ok_or(Fail::Arguments)?,
            _ => self.word = self.word.checked_add(1).ok_or(Fail::Arguments)?,
        }
        Ok(None)
    }
    // Plain and single-quoted words emit one span. Others scan one block per poll.
    fn word(&mut self, tok: lex::Tok, w: (u32, u32, u8), kind: u8, name: (u32, u32), src: &mut Pool, shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{W_BRACE, W_GLOB, W_QUOTED, W_SPECIAL, W_VAR};
        let (start, end, flags) = w;
        if kind == K_CMD { self.cmd_buf.clear(); }
        if flags & W_SPECIAL == 0 || (flags & W_QUOTED == 0 && src.slice(start as usize, end as usize) == Some(b"[")) {
            if kind == K_ARG && self.word == 0 && self.decl.is_none() && flags & (W_QUOTED | W_SPECIAL) == 0 {
                code.emit(MARK, &[code::M_ALIAS])?;
            } else if kind == K_ARG && self.word == 1 && self.decl.is_none() && flags & (W_QUOTED | W_SPECIAL) == 0 {
                code.emit(MARK, &[code::M_ALIAS_ARG])?;
            }
            if start < end || kind != K_ASG { code.emit(if flags & W_QUOTED != 0 { QUOTED } else { LIT }, &[start, end])?; }
            return self.fin(kind, name, shell, code);
        }
        let split = kind == K_ARG || kind == K_LIST;
        // An `unset` operand such as `a[0]` names an element: not modelled.
        if split && flags & (W_GLOB | W_BRACE) != 0 && self.unset_args { return Ok(Some(End::Unsupported)); }
        if split && flags & W_BRACE != 0 {
            match brace::admit(src.slice(start as usize, end as usize).ok_or(code::Fault::Invalid)?, kind == K_LIST, self.frames.budget())? {
                Some(0) => {}
                Some(n) => {
                    if n & 2 != 0 { self.use_var(); }
                    code.emit(MARK, &[M_BRACE])?; code.emit(VAR, &[start, end])?;
                    return self.fin(kind, name, shell, code);
                }
                None => return Ok(Some(End::Unsupported)),
            }
        }
        if flags & W_VAR != 0 && (split || (kind == K_ELEM && name.0 == u32::MAX)) { code.emit(LIT, &[start, start])?; }
        else if split && flags & W_GLOB != 0 { code.emit(MARK, &[M_GLOB])?; }
        self.scan = Some(Scan { beg: start as usize, at: start as usize, end: end as usize, run: start as usize, ansic_end: 0, q: u8::from(kind == K_BODY), dqe: false, kind, name, ansi: quote::AnsiRun::default() });
        match self.scan_word(src, shell, code)? {
            Ok(false) => { self.pending = Some(tok); Ok(None) }
            Ok(true) => Ok(None),
            Err(e) => Ok(Some(e)),
        }
    }
    // Splits a word into literal, quoted and parameter pieces. Returns Ok(true) at its end.
    fn scan_word(&mut self, src: &mut Pool, shell: &Shell, code: &mut Emitter) -> Result<Result<bool, End>, Fail> {
        let mut s = self.scan.take().ok_or(code::Fault::Invalid)?;
        let emit = |code: &mut Emitter, op: u8, a: usize, b: usize| code.emit(op, &[a as u32, b as u32]);
        let mut rem = lex::SCAN_STEP;
        // A keyed literal value is one field, like an assignment value.
        let keyed = s.kind == K_ELEM && s.name.0 != u32::MAX;
        while rem > 0 && s.at < s.end {
            rem -= 1;
            if s.q == 4 {
                if s.ansic_end >= s.end { return Ok(Err(End::Unsupported)); }
                let b = src.byte(s.ansic_end).ok_or(code::Fault::Invalid)?;
                if b == b'\\' && s.ansic_end + 1 < s.end { s.ansic_end += 2; }
                else if b == b'\'' { (s.q, s.run) = (3, src.extra.len()); }
                else { s.ansic_end += 1; }
                continue;
            }
            if s.q == 3 {
                let before = src.extra.len();
                if s.at < s.ansic_end {
                    let mut tmp = [0u8; 6];
                    let n = (s.ansic_end - s.at).min(tmp.len());
                    let sl = src.slice(s.at, s.at + n).ok_or(code::Fault::Invalid)?;
                    for (d, &x) in tmp.iter_mut().zip(sl.iter()) { *d = x; }
                    s.at += quote::decode_ansic_step(tmp.get(..n).unwrap_or(b""), &mut s.ansi, &mut src.extra)?;
                } else {
                    s.ansi.flush(&mut src.extra)?;
                    emit(code, QUOTED, src.src_len + s.run, src.len())?;
                    (s.q, s.at, s.run) = (0, (s.ansic_end + 1).min(s.end), (s.ansic_end + 1).min(s.end));
                }
                if s.kind == K_CMD && src.extra.len() > before { self.cmd_buf.try_extend_from_slice(src.extra.get(before..).unwrap_or(b""))?; }
                continue;
            }
            // A backquote body copies unescaped to the pool, a byte per tick, then compiles as a child.
            if s.q >= 5 {
                let b = src.byte(s.at).ok_or(code::Fault::Invalid)?;
                match (b, src.byte(s.at + 1).filter(|_| s.at + 1 < s.end)) {
                    (b'`', _) => { s.q -= 5; return self.open_child(s, (s.ansic_end + src.src_len, src.len()), true, 0, code); }
                    (b'\\', _) if s.kind == K_BODY => return Ok(Err(End::Unsupported)),
                    (b'\\', Some(c)) if matches!(c, b'$' | b'`' | b'\\') || (c == b'"' && s.q == 6) => { src.extra.try_push(c)?; s.at += 2; }
                    _ => { src.extra.try_push(b)?; s.at += 1; }
                }
                continue;
            }
            let b = src.byte(s.at).ok_or(code::Fault::Invalid)?;
            // A process substitution, lexed as a whole unquoted word, becomes a `/dev/fd` path.
            // Output `>(...)` is admitted in arguments and simple-command output redirects.
            if matches!(b, b'<' | b'>') && s.q == 0 {
                let ok = if b == b'>' { s.kind == K_ARG || (s.kind == K_REDIR && s.at == s.beg) } else { s.kind == K_ARG };
                if !ok || self.nest >= 3 { return Ok(Err(End::Unsupported)); }
                return self.open_child(s, (s.at + 2, s.end), false, 2 + 2 * u8::from(b == b'>'), code);
            }
            let quoted = s.q == 1;
            let split = !quoted && (s.kind == K_ARG || s.kind == K_LIST || (s.kind == K_ELEM && !keyed));
            if s.q == 2 {
                if b == b'\'' { emit(code, QUOTED, s.run, s.at)?; (s.q, s.run) = (0, s.at + 1); }
                else if s.kind == K_CMD { self.cmd_buf.try_push(b)?; }
                s.at += 1;
                continue;
            }
// A pattern or regex keeps its unquoted operators and a final dollar sign; literal `{`/`}` stay text.
            // An argument or list word globs its own bytes; braces left by the compiler and assignment bytes are literal.
            let lit = !quoted && (if s.kind >= K_PAT { matches!(b, b'*' | b'?' | b'[' | b'{' | b'}') || (b == b'$' && s.at + 1 == s.end) }
                else if matches!(b, b'{' | b'}') && diag::is_literal_brace(src.slice(s.at, s.end).unwrap_or(b"")) { true }
                else { s.kind <= K_LIST && (matches!(b, b'*' | b'?' | b'[') || (matches!(b, b'{' | b'}') && (s.kind == K_ASG || s.end - s.beg <= lex::SCAN_STEP))) });
            if lit || !(matches!(b, b'\\' | b'$' | b'`') || (b == b'"' && s.kind != K_BODY)) && (quoted || !matches!(b, b'\'' | b'*' | b'?' | b'[' | b'~' | b'{' | b'}')) {
                if s.kind == K_CMD { self.cmd_buf.try_push(b)?; }
                s.at += 1;
                continue;
            }
            if s.run < s.at { emit(code, if quoted { QUOTED } else { LIT }, s.run, s.at)?; s.dqe |= quoted; }
            let rest = src.slice(s.at + 1, s.end).unwrap_or(b"");
            let mut len = 1;
            match (b, rest.first().copied()) {
                (b'\'', _) => s.q = 2,
                (b'"', _) => {
                    if quoted && !s.dqe { emit(code, QUOTED, s.at, s.at)?; }
                    (s.q, s.dqe) = (s.q ^ 1, false);
                }
                (b'\\', None) => {
                    emit(code, QUOTED, s.at, s.at + 1)?;
                    if s.kind == K_CMD { self.cmd_buf.try_push(b'\\')?; }
                    s.dqe |= quoted;
                }
                (b'\\', Some(b'\n')) if s.kind == K_BODY => len = 2,
                (b'\\', Some(c)) if !quoted || matches!(c, b'$' | b'`' | b'\\') || (c == b'"' && s.kind != K_BODY) => {
                    let w = quote::utf8_len(rest);
                    emit(code, QUOTED, s.at + 1, s.at + 1 + w)?;
                    if s.kind == K_CMD { self.cmd_buf.try_extend_from_slice(rest.get(..w).unwrap_or(b""))?; }
                    (s.dqe, len) = (s.dqe | quoted, 1 + w);
                }
                (b'\\', Some(_)) => { if s.kind == K_CMD { self.cmd_buf.try_push(b'\\')?; } s.run = s.at; s.at += 1; continue; }
                (b'$', _) => {
                    if s.kind == K_REDIR { return Ok(Err(End::Unsupported)); }
                    if !quoted && rest.first() == Some(&b'\'') { (s.q, s.at, s.ansic_end) = (4, s.at + 2, s.at + 2); continue; }
                    if !quoted && rest.first() == Some(&b'"') { s.at += 1; s.run = s.at; continue; }
                    if rest.first().is_none_or(|&c| !lex::is_var_start(c)) {
                        if s.kind == K_CMD { self.cmd_buf.try_push(b'$')?; }
                        s.run = s.at; s.at += 1; continue;
                    }
                    if s.kind == K_CMD { return Ok(Err(End::Unsupported)); }
                    if rest.first() == Some(&b'(') {
                        match arith(rest) {
                            // Value errors in a list or a condition are reported with another context.
                            Some(used) if s.kind <= K_ASG => {
                                emit(code, if split { VAR } else { QVAR }, s.at + 1, s.at + 1 + used)?;
                                self.use_var();
                                (s.dqe, len) = (s.dqe | quoted, 1 + used);
                            }
                            None if rest.get(1) != Some(&b'(') && self.subst_ok(s.kind, quoted) => match proc::shorthand(rest) {
                                Some((lt, e, close)) => {
                                    let t = src.slice(s.at + 2 + lt, s.at + 1 + e).ok_or(code::Fault::Invalid)?.trim_ascii_start();
                                    if proc::shorthand_bad(t, shell, &self.wd) { return Ok(Err(End::Unsupported)); }
                                    if !split { emit(code, QUOTED, s.at, s.at)?; }
                                    emit(code, if split { VAR } else { QVAR }, s.at + 1 + lt, s.at + 1 + e)?;
                                    (s.dqe, len) = (s.dqe | quoted, 2 + close);
                                }
                                None => return self.open_child(s, (s.at + 2, s.end), false, 0, code),
                            },
                            _ => return Ok(Err(End::Unsupported)),
                        }
                        s.at += len;
                        s.run = s.at;
                        continue;
                    }
                    let p = param(rest).map(|(a, e, used)| {
                        let n = rest.get(a..e).unwrap_or(b"*");
                        let arr = if n.first() == Some(&b'#') { arr_list(n.get(1..).unwrap_or(n)) } else { arr_list(n) };
                        let ok = match n {
                            b"@" | b"*" => quoted && s.kind < K_COND && ((s.kind != K_ASG && !keyed) || n == b"*"),
                            _ if arr.is_some() => s.kind < K_PAT,
                            // A split default is not modeled.
                            _ if split && n.contains(&b':') => false,
                            _ => true,
                        };
                        (a, e, used, arr.is_some(), ok)
                    });
                    match p {
                        Some((a, e, used, arr, true)) => {
                            // A list span joins outside argument and list contexts.
                            let join_ctx = arr && (matches!(s.kind, K_ASG | K_COND) || keyed);
                            emit(code, if split || join_ctx || (s.kind >= K_PAT && !quoted) { VAR } else { QVAR }, s.at + 1 + a, s.at + 1 + e)?;
                            if rest.get(a..e).is_some_and(|n| !matches!(n, b"?" | b"#" | b"@" | b"*") && !n.contains(&b':')) { self.use_var(); }
                            (s.dqe, len) = (s.dqe | quoted, 1 + used);
                        }
                        Some((.., true, false)) => return Ok(Err(End::Unsupported)),
                        _ if keyed => return Ok(Err(End::Unsupported)),
                        _ => match pexp::admit(rest, quoted, self.frames.budget())? {
                            Some((used, class)) if self.pexp_ok(class, quoted, split && s.beg == s.at && s.at + 1 + used == s.end, s.kind) => {
                                emit(code, if quoted { QVAR } else { VAR }, s.at, s.at + 1 + used)?;
                                (s.dqe, len) = (s.dqe | quoted, 1 + used);
                            }
                            _ => return Ok(Err(End::Unsupported)),
                        },
                    }
                }
                (b'`', _) if s.kind != K_CMD && self.subst_ok(s.kind, quoted) => { (s.q, s.run, s.ansic_end, s.at) = (s.q + 5, s.at, src.extra.len(), s.at + 1); continue; }
                _ => return Ok(Err(End::Unsupported)),
            }
            s.at += len;
            s.run = s.at;
        }
        if s.at < s.end { self.scan = Some(s); return Ok(Ok(false)); }
        if s.q != u8::from(s.kind == K_BODY) { return Ok(Err(End::Unsupported)); }
        if s.run < s.at { emit(code, LIT, s.run, s.at)?; }
        if let Some(end) = self.fin(s.kind, s.name, shell, code)? { return Ok(Err(end)); }
        Ok(Ok(true))
    }
    // A substitution body compiles inline, at most three levels deep, before its capture.
    // An unquoted one splits and globs in an argument or a `for` list; a command name is never one.
    fn subst_ok(&self, kind: u8, quoted: bool) -> bool {
        self.nest < 3 && kind != K_REDIR && (quoted || matches!(kind, K_ARG | K_ASG | K_LIST | K_COND | K_HERE))
    }
    fn open_child(&mut self, mut s: Scan, body: (usize, usize), tick: bool, proc: u8, code: &mut Emitter) -> Result<Result<bool, End>, Fail> {
        let quoted = s.q == 1;
        // A split word is already open: an empty quote would keep an empty capture as a field.
        if quoted || !matches!(s.kind, K_ARG | K_LIST) { code.emit(QUOTED, &[s.at as u32, s.at as u32])?; }
        self.csite = Some(code.branch(CHILD, u32::from(proc))?);
        let live = self.frames.budget();
        let mut c = KBox::try_new_in(Front::new(live), live).map_err(|(_, e)| e)?;
        (c.capture, c.eof, c.nest, c.stage, c.lex.at, c.lex.end, s.dqe) = (true, tick, self.nest + 1, 2, body.0, body.1, s.dqe | quoted);
        c.fdepth = self.fdepth;
        (self.child, self.scan) = (Some(c), Some(s));
        Ok(Ok(false))
    }
    // Closes `name=(...)`: the elements were lowered to ELEM ops, AEND finalizes.
    fn close_arr(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        let a = self.arr.take().ok_or(code::Fault::Invalid)?;
        code.emit(AEND, &[a.base])?;
        self.word = a.w0;
        self.asg = true;
        self.had_cmd = true;
        Ok(None)
    }
    // Matches shipped exec_assign_builtin's word_glob pre-pass (vm.rs:2766-2773).
    fn is_decl_assign(text: &[u8], flags: u8) -> bool {
        flags & (lex::W_QUOTED | lex::W_SPECIAL) != lex::W_QUOTED
            && !matches!(text.first(), Some(b'"' | b'\'' | b'\\'))
            && text.iter().position(|&b| b == b'=').is_some_and(|eq| {
                let lhs = text.get(..eq).unwrap_or(b"");
                syntax::identifier(lhs.strip_suffix(b"+").unwrap_or(lhs))
            })
    }
    // One operand of a declare-family command: an option word, or `name[=value]`.
    fn decl_word(&mut self, tok: lex::Tok, w: (u32, u32, u8), src: &mut Pool, shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::W_VAR;
        let (start, end, flags) = w;
        let text = src.slice(start as usize, end as usize).ok_or(code::Fault::Invalid)?;
        let mut d = self.decl.ok_or(code::Fault::Invalid)?;
        if d.raw {
            if !d.opts {
                if flags & (lex::W_QUOTED | lex::W_SPECIAL | W_VAR) != 0 { return Ok(Some(End::Unsupported)); }
                if text.len() > 1 && matches!(text.first(), Some(b'-' | b'+')) && !text.contains(&b'=') {
                    if text == b"--" { d.opts = true; }
                    else if text.contains(&b'n') || (d.kind != D_DECLARE && (text.first() == Some(&b'+') || text.iter().skip(1).any(|&b| b != b'p'))) {
                        return Ok(Some(End::Unsupported));
                    }
                } else {
                    d.opts = true;
                }
            }
            if flags & W_VAR != 0 { return Ok(Some(End::Unsupported)); }
            if d.opts && Self::is_decl_assign(text, flags) { code.emit(MARK, &[pack_decl(F_WG_ONLY)])?; }
            self.decl = Some(d);
            return self.word(tok, (start, end, flags), K_ARG, (0, 0), src, shell, code);
        }
        // Option words are only recognized before the first operand; a later `-x` is
        // an (invalid) identifier operand, which the compiler rejects as unsupported.
        if d.args == 0 && !d.opts && text.len() > 1 && matches!(text.first(), Some(b'-' | b'+')) && !text.contains(&b'=') {
            if d.wg == 127 { return Ok(Some(End::Unsupported)); }
            if text == b"--" { d.opts = true; d.wg += 1; self.decl = Some(d); return Ok(None); }
            if text.contains(&b'n') { return Ok(Some(End::Unsupported)); }
            let plus = text.first() == Some(&b'+');
            if plus && d.kind == D_LOCAL {
                d.wg += 1;
                self.decl = Some(d);
                return Ok(None);
            }
            if plus && d.kind != D_DECLARE {
                if text.iter().skip(1).any(|&b| matches!(b, b'i' | b'l' | b'u' | b'x')) {
                    return Ok(Some(End::Unsupported));
                }
                d.wg += 1;
                self.decl = Some(d);
                return Ok(None);
            }
            let mut bad = false;
            for &f in &text[1..] {
                match (plus, f) {
                    (false, b'a') => { d.flags |= F_INDEX; d.fa = start; d.fb = end; }
                    (true, b'a') => d.no_arr = true,
                    (false, b'A') => { d.flags |= F_ASSOC; d.ga = start; d.gb = end; }
                    (false, b'i') => d.flags |= F_INT,
                    (false, b'l') => { if d.kind == D_DECLARE { d.flags &= !F_UPPER; } d.flags |= F_LOWER; }
                    (false, b'u') => { if d.kind == D_DECLARE { d.flags &= !F_LOWER; } d.flags |= F_UPPER; }
                    (false, b'r') => d.flags |= F_READONLY,
                    (false, b'x') => d.flags |= F_EXPORT,
                    (false, b'g') | (true, b'i' | b'r' | b'f' | b'F') => {}
                    (true, b'x') => return Ok(Some(End::Unsupported)),
                    _ => { bad = true; break; }
                }
            }
            if bad {
                if d.kind == D_LOCAL
                    || (d.kind != D_DECLARE && (d.flags != 0 || text.iter().skip(1).any(|&b| b != b'p')))
                {
                    return Ok(Some(End::Unsupported));
                }
                code.emit(LIT, &[d.ns, d.ne])?;
                code.emit(END_WORD, &[])?;
                if d.wg > 0 { code.emit(MARK, &[pack_decl(F_WG_ONLY) | (u32::from(d.wg) << 25)])?; }
                code.emit(LIT, &[start, end])?;
                code.emit(END_WORD, &[])?;
                self.word = 2;
                d.raw = true;
            } else {
                d.wg += 1;
            }
            self.decl = Some(d);
            return Ok(None);
        }
        if flags & W_VAR != 0 { return Ok(Some(End::Unsupported)); }
        let eq = text.iter().position(|&b| b == b'=');
        let lhs = text.get(..eq.unwrap_or(text.len())).unwrap_or(b"");
        let Some((base, append)) = assign_lhs(lhs) else { return Ok(Some(End::Unsupported)) };
        if !Self::is_decl_assign(text, flags) {
            if d.wg == 127 { return Ok(Some(End::Unsupported)); }
            d.wg += 1;
        }
        let ns = start;
        let ne = start + base.len() as u32;
        d.args += 1;
        if d.kind == D_LOCAL {
            // The leading DECL already reported `local` outside a function; the
            // operands themselves have no effect.
            self.decl = Some(d);
            return Ok(None);
        }
        let mut fl = d.flags | (u16::from(d.kind) << KIND_SHIFT) | F_DECL;
        if append { fl |= F_APP; }
        if d.args == 1 { fl |= F_FIRST; d.first_pc = code.pc()?; }
        self.decl = Some(d);
        match eq {
            Some(rel) => {
                let eq = start + rel as u32;
                fl |= F_VAL;
                if eq + 1 == end && src.byte(end as usize) == Some(b'(') {
                    if d.no_arr { return Ok(Some(End::Unsupported)); }
                    code.emit(MARK, &[pack_decl(fl)])?;
                    code.emit(if append { ASETA } else { ASET }, &[ns, ne])?;
                    self.arr = Some(ArrLit { base: self.depth, w0: self.word, ns, ne });
                    self.asg = true;
                    return Ok(None);
                }
                code.emit(MARK, &[pack_decl(fl)])?;
                code.emit(QUOTED, &[eq + 1, eq + 1])?;
                self.word(tok, (eq + 1, end, flags), K_DECL, (ns, ne), src, shell, code)
            }
            None => {
                code.emit(MARK, &[pack_decl(fl)])?;
                code.emit(QUOTED, &[end, end])?;
                code.emit(END_WORD, &[])?;
                code.emit(DECL, &[ns, ne])?;
                Ok(None)
            }
        }
    }
    // A possible unbound variable outside a plain top-level command would be contained
    // otherwise by the shipped engine: rejected at the end when `set -u` may be on.
    fn use_var(&mut self) {
        if self.capture || self.cond != 0 || self.pipe.active || !self.frames.is_empty() { self.deep = true; } else { self.pvar = true; }
    }
    // A list needs a whole unquoted word, a command error a command to drop. A `?` or `=` error ends a stage or substitution
    // in the shipped engine, not the script: those are rejected there.
    fn pexp_ok(&mut self, class: u8, quoted: bool, alone: bool, kind: u8) -> bool {
        if (class & pexp::P_LIST != 0 && !(if quoted { kind < K_COND } else { alone || kind == K_ASG })) || (class & pexp::P_ERR != 0 && kind > K_ASG) { return false; }
        if class & pexp::P_FATAL != 0 {
            if self.capture || self.pipe.active || self.cond != 0 || self.fdepth > 0 || self.frames.contains(&0) { return false; }
            self.pfatal = true;
        }
        if class & pexp::P_UNSET != 0 { self.use_var(); }
        true
    }
    fn close_ends(&mut self, base: usize, code: &mut Emitter) -> Result<(), Fail> {
        let pc = code.pc()?;
        while self.ends.len() > base { code.patch(self.ends.pop().ok_or(code::Fault::Invalid)?, pc)?; }
        Ok(())
    }
    // Compound words at a command start: None when the word is not one.
    fn keyword(&mut self, text: &[u8], at: (u32, u32, u32, u32), code: &mut Emitter) -> Result<Option<Option<End>>, Fail> {
        let (start, end, line, col) = at;
        let top = self.frames.last().copied();
        let op = match text { b"if" => M_IF, b"while" => 1, b"until" => 2, b"for" => M_FOR, _ => 9 };
        let closing = matches!(text, b"then" | b"elif" | b"else" | b"fi" | b"do" | b"done");
        if text == b"!" {
            if self.pipe.active || self.pipe.neg { return Ok(Some(Some(End::Unsupported))); }
            self.pipe.neg = true;
            return Ok(Some(None));
        }
        if text == b"[[" {
            self.begin_stage(code)?;
            self.emit_line(line, code)?;
            code.emit(MARK, &[M_COND])?;
            (self.cond, self.cneg, self.lex.cond) = (1, false, true);
            return Ok(Some(None));
        }
        if text == b"{" { return self.open(1, code).map(Some); }
        if text == b"case" { return self.case_open(code).map(Some); }
        if text == b"esac" && top == Some(12) { return self.case_close(12, code).map(Some); }
        if text == b"function" { self.fdef = 1; return Ok(Some(None)); }
        if text == b"}" && top == Some(func::F_BODY) { return self.fn_close(start, code).map(Some); }
        if text == b"}" && top == Some(1) {
            if self.sc.is_some() || self.pipe.active || self.pipe.neg { return Ok(Some(Some(End::Unsupported))); }
            return self.close(code).map(|()| Some(None));
        }
        if text == b"}" {
            return Ok(Some(match top {
                None if self.sc.is_none() && !self.pipe.active && !self.pipe.neg => {
                    if let Some(e) = self.end_stmt(code)? { return Ok(Some(Some(e))); }
                    (self.had_cmd, self.closed) = (false, false);
                    if self.deferred.is_none() { self.deferred = Some(End::Unexpected(1, 1, start, end)); }
                    None
                }
                None => Some(End::Unexpected(1, 1, start, end)),
                Some(3) if self.opens.last().is_some_and(|o| o.n == self.count) && self.word == 0 && !self.asg && !self.has_redir => {
                    Some(End::Syntax(line, col, b"syntax error near unexpected token `fi'"))
                }
                Some(t) => Some(diag::close_err(t, line, col, b"RBRACE").unwrap_or(End::Unsupported)),
            }));
        }
        if text == b"esac" && top.is_none() { return Ok(Some(Some(End::Unexpected(line, col, start, end)))); }
        if op == 9 && !closing {
            return Ok(RESERVED.contains(&text).then_some(Some(End::Unsupported)));
        }
        if closing && (self.sc.is_some() || self.pipe.active || self.pipe.neg) { return Ok(Some(Some(End::Unsupported))); }
        let (count, depth) = (self.count, self.depth);
        let unexpected = Ok(Some(Some(End::Unexpected(line, col, start, end))));
        if op < 9 {
            let k = [2, 4, 4, 4][op as usize];
            self.begin_stage(code)?;
            if let Some(e) = self.push_frame(k)? { return Ok(Some(Some(e))); }
            self.fst = if op == M_FOR { 1 } else { 0 };
            let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
            (o.n, o.slot, o.until, o.is_for, o.base) = (count, depth, op == 2, op == M_FOR, self.ends.len());
            // A for start waits for its header: a name or a C-style header.
            if op != M_FOR { code.emit(MARK, &[op])?; }
            o.top = code.pc()?;
            if k == 4 && op != M_FOR { code.emit(MARK, &[M_TOP])?; }
            if op != M_FOR { code.emit(MARK, &[M_C_PUSH])?; }
            return Ok(Some(None));
        }
        let Some(o) = self.opens.last_mut() else { return if closing { unexpected } else { Ok(None) } };
        let next = match (text, top) {
            // An empty condition tests the prior status.
            (b"then", Some(2)) => {
                code.emit(MARK, &[M_C_POP])?;
                o.site = Some(code.branch(JNZ, 0)?);
                3
            }
            (b"elif" | b"else", Some(3)) => {
                if o.els {
                    if count == o.n { return Ok(Some(Some(End::Unsupported))); }
                    return Ok(Some(Some(End::Syntax(line, col, if text == b"else" { b"Expected FI, got ELSE" } else { b"Expected FI, got ELIF" }))));
                }
                if count == o.n { return unexpected; }
                self.ends.try_push(code.branch(JUMP, 0)?)?;
                if let Some(site) = o.site.take() { code.patch(site, code.pc()?)?; }
                o.els = text == b"else";
                if o.els { 3 } else { code.emit(MARK, &[M_C_PUSH])?; 2 }
            }
            (b"fi", Some(3)) | (b"done", Some(5)) => {
                if count == o.n { return unexpected; }
                let base = o.base;
                if text == b"fi" && !o.els {
                    self.ends.try_push(code.branch(JUMP, 0)?)?;
                    if let Some(site) = o.site.take() { code.patch(site, code.pc()?)?; }
                    code.emit(STATUS, &[0])?;
                } else if text == b"done" {
                    let (top, site, slot, cfor, step) = (o.top, o.site.take(), o.slot, o.cfor, o.name);
                    self.land(true, code)?;
                    code.emit(MARK, &[M_SAVE])?;
                    if cfor { self.cfor_part(step, code::T_CINIT, code)?; }
                    code.emit(JUMP, &[top])?;
                    if let Some(site) = site { code.patch(site, code.pc()?)?; }
                    if cfor { self.close_ends(base, code)?; }
                    self.land(false, code)?;
                    code.emit(MARK, &[M_POP])?;
                    self.depth = slot;
                }
                self.close_ends(base, code)?;
                self.pop_frame()?;
                return Ok(Some(None));
            }
            (b"do", Some(4)) => {
                o.bd = self.depth;
                if o.is_for {
                    if !matches!(self.fst, 4 | 5) { return Ok(Some(Some(End::Unsupported))); }
                    self.fst = 0;
                    if !o.cfor {
                        o.top = code.pc()?;
                        o.site = Some(code.branch(ITER, o.slot)?);
                        code.emit(SET, &[o.name.0, o.name.1])?;
                    }
                } else {
                    code.emit(MARK, &[M_C_POP])?;
                    o.site = Some(code.branch(if o.until { JZ } else { JNZ }, 0)?);
                }
                5
            }
            _ if closing => {
                let got: &[u8] = match text { b"fi" => b"FI", b"done" => b"DONE", _ => b"" };
                return Ok(Some(Some(top.and_then(|t| diag::close_err(t, line, col, got)).unwrap_or(End::Unsupported))));
            }
            _ => return Ok(None),
        };
        o.n = self.count;
        self.last_line = 0;
        if let Some(k) = self.frames.last_mut() { *k = next; }
        Ok(Some(None))
    }
    // One poll of a substitution body lexes or compiles one token, as at top level.
    // Any end inside the body, even a diagnostic, leaves the script unsupported.
    fn step_child(&mut self, src: &mut Pool, shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        let c = self.child.as_mut().ok_or(code::Fault::Invalid)?;
        if let Some(tok) = c.pending.take() {
            if c.wd.is_empty() { c.wd.try_extend_from_slice(&self.wd)?; }
            if c.step_tok(tok, src, shell, code)?.is_some() { return Ok(Some(End::Unsupported)); }
        } else {
            match c.lex.step(src) {
                Ok(t) => c.pending = t,
                Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
                Err(_) => return Ok(Some(End::Unsupported)),
            }
        }
        if c.lex.at > c.lex.end { return Ok(Some(End::Unsupported)); }
        if c.stage != 3 { return Ok(None); }
        let at = c.lex.at;
        (self.deep, self.nounset) = (self.deep | c.deep, self.nounset | c.nounset);
        (self.expand_aliases, self.alias_bad, self.dyn_cmd) = (self.expand_aliases | c.expand_aliases, self.alias_bad | c.alias_bad, self.dyn_cmd | c.dyn_cmd);
        self.cwd_chg |= c.cwd_chg;
        self.has_rel_redir |= c.has_rel_redir;
        self.fn_spans.try_extend_from_slice(&c.fn_spans)?;
        while let Some(s) = c.nested_srcs.pop() { self.nested_srcs.try_push(s)?; }
        while let Some(a) = c.trap_acts.pop() { self.trap_acts.try_push(a)?; }
        self.child = None;
        let mut s = self.scan.take().ok_or(code::Fault::Invalid)?;
        code.patch(self.csite.take().ok_or(code::Fault::Invalid)?, code.pc()?.checked_sub(10).ok_or(code::Fault::Invalid)?)?;
        // A backquote span keeps its quotes and skips the closing one; a split capture is a variable piece.
        // A process capture span is its parenthesis alone, never an arithmetic `((...))`.
        let p = matches!(src.byte(s.at), Some(b'<' | b'>'));
        if s.kind == K_REDIR && (!p || at != s.end) { return Ok(Some(End::Unsupported)); }
        let (a, at) = if src.byte(s.at) == Some(b'`') { (s.run, s.at + 1) } else { (s.at + 1, at) };
        code.emit(if s.q == 0 && matches!(s.kind, K_ARG | K_LIST) && !p { VAR } else { QVAR }, &[a as u32, if p { a + 1 } else { at } as u32])?;
        (s.at, s.run) = (at, at);
        self.scan = Some(s);
        Ok(None)
    }
    // `[[ ]]` states: 1 operand start, 2 after a left word, 3 and 4 binary and unary
    // operands, 5 complete primary, 6 closed group. `&&` and `||` jump on status.
    fn step_cond(&mut self, tok: lex::Tok, src: &mut Pool, shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{Tok, OP_SEMI, W_ARITH, W_QUOTED, W_SPECIAL};
        let unsup = Ok(Some(End::Unsupported));
        let (start, end, flags, op) = match tok {
            Tok::Word { start, end, flags, .. } if flags & W_ARITH == 0 => (start, end, flags, false),
            Tok::Op { start, end, kind, .. } if kind != OP_SEMI => (start, end, 0, true),
            _ => return unsup,
        };
        let text = src.slice(start as usize, end as usize).ok_or(code::Fault::Invalid)?;
        let bare = !op && flags & (W_QUOTED | W_SPECIAL) == 0;
        let closer = (op && matches!(text, b"&&" | b"||" | b")")) || (bare && text == b"]]");
        match self.cond {
            1 if op && text == b"(" && self.clev.len() < syntax::DEPTH_CAP as usize => {
                self.clev.try_push((self.cand.len(), self.cor.len(), core::mem::take(&mut self.cneg)))?;
                return Ok(None);
            }
            1 if bare && text == b"!" => { self.cneg = !self.cneg; return Ok(None); }
            1 if bare && matches!(text, b"-z" | b"-n") => {
                (self.cop, self.pneg, self.cond) = (if text == b"-z" { T_Z } else { T_N }, core::mem::take(&mut self.cneg), 4);
                return Ok(None);
            }
            // Other unary tests, like a bare `]]` or a closer, are outside this grammar.
            1 if !op && !(bare && (text == b"]]" || text.first() == Some(&b'-'))) => {
                (self.cop, self.pneg, self.cond) = (T_N, core::mem::take(&mut self.cneg), 2);
                return self.word(tok, (start, end, flags), K_COND, (0, 0), src, shell, code);
            }
            2 if !closer => {
                let Some(k) = COPS.iter().position(|&o| o == text).filter(|_| flags & W_QUOTED == 0) else { return unsup };
                (self.cop, self.cond) = (k as u32 % 11, 3);
                if self.cop <= 1 { code.emit(MARK, &[M_PAT])?; }
                return Ok(None);
            }
            // A binary operator after `-z` or `-n` makes them a left operand: unmodelled.
            4 if bare && (text.first() == Some(&b'-') || COPS.contains(&text)) => return unsup,
            3 | 4 if !op && !(bare && text == b"]]") => {
                let kind = match self.cop { 0 | 1 => K_PAT, 10 => K_RE, _ => K_COND };
                // A wholly quoted regex matches literally; another admits no quote, escape or name.
                // Classification scans at most one scan step.
                if kind == K_RE {
                    if text.len() > lex::SCAN_STEP { return unsup; }
                    let inner = text.get(1..text.len().saturating_sub(1)).unwrap_or(b"");
                    if flags & (W_QUOTED | W_SPECIAL) == W_QUOTED || (text.len() > 1 && text.first() == Some(&b'"') && text.last() == Some(&b'"') && !inner.iter().any(|c| b"\"\\`".contains(c))) {
                        code.emit(MARK, &[M_RELIT])?;
                    } else if text.iter().enumerate().any(|(k, c)| b"\\'\"~`".contains(c) || (*c == b'$' && k + 1 < text.len())) { return unsup; }
                }
                self.cond = 5;
                return self.word(tok, (start, end, flags), kind, (0, 0), src, shell, code);
            }
            2 | 5 | 6 if closer => {}
            _ => return unsup,
        }
        if self.cond != 6 {
            code.emit(TEST, &[self.depth, if self.cop >= T_Z { 1 } else { 2 } | self.cop << 2])?;
            self.word = 0;
            if self.pneg { code.emit(NOT, &[])?; }
        }
        let pc = code.pc()?;
        let (ands, ors, neg) = self.clev.last().copied().unwrap_or((0, 0, false));
        while self.cand.len() > ands && text != b"&&" { code.patch(self.cand.pop().ok_or(code::Fault::Invalid)?, pc)?; }
        // Pending branch sites stay under one scan step, so each patch run is bounded.
        if self.cand.len() + self.cor.len() >= lex::SCAN_STEP { return unsup; }
        match text {
            b"&&" => self.cand.try_push(code.branch(JNZ, 0)?)?,
            b"||" => self.cor.try_push(code.branch(JZ, 0)?)?,
            _ => {
                let root = text == b"]]";
                if root != self.clev.is_empty() || (root && self.count >= syntax::TOP_STMT_CAP as u32) { return unsup; }
                while self.cor.len() > ors { code.patch(self.cor.pop().ok_or(code::Fault::Invalid)?, pc)?; }
                if root {
                    code.emit(MARK, &[M_CEND])?;
                    (self.count, self.stmt, self.closed, self.had_cmd, self.cond, self.lex.cond) = (self.count + 1, true, true, true, 0, false);
                } else {
                    self.clev.pop();
                    if neg { code.emit(NOT, &[])?; }
                    self.cond = 6;
                }
                return Ok(None);
            }
        }
        self.cond = 1;
        Ok(None)
    }
    pub(super) fn step_tok(&mut self, tok: lex::Tok, src: &mut Pool, shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{Tok, OP_BIN, OP_LP, OP_REDIR, OP_RP, OP_SEMI, W_EQ, W_IO, W_QUOTED, W_SPECIAL, W_VAR};
        if self.err.is_some() {
            return Ok(matches!(tok, Tok::Eof(_, _)).then(|| self.err.take()).flatten());
        }
        if self.fdef != 0 { return self.fdef_tok(tok, src, code); }
        let orig = tok;
        if self.child.is_some() {
            let e = self.step_child(src, shell, code)?;
            self.pending = Some(orig);
            return Ok(e);
        }
        if self.scan.is_some() {
            let requeue = self.scan.as_ref().is_some_and(|s| s.kind == K_REDIR || s.kind >= K_BODY);
            return match self.scan_word(src, shell, code)? {
                Ok(false) => { self.pending = Some(orig); Ok(None) }
                Ok(true) => { if requeue { self.pending = Some(orig); } Ok(None) }
                Err(e) => Ok(Some(e)),
            };
        }
        // A substitution body ends at its first closing parenthesis, never at the end of
        // input — except for a `)` closing an open array literal, or a backquote body's end.
        let (tok, close_eof) = match tok {
            t @ Tok::Op { kind: OP_RP, .. } if self.cond != 0 || matches!(self.frames.last(), Some(&(0 | 8..=11))) => (t, false),
            Tok::Op { kind: OP_RP, line, col, .. } if self.capture && self.arr.is_none() && !self.eof => (Tok::Eof(line, col), true),
            Tok::Op { kind: OP_RP, start, end, line, col } if self.arr.is_none() && self.expect_redir.is_none() => {
                return match self.frames.last().copied() {
                    None if self.sc.is_none() && !self.pipe.active && !self.pipe.neg => {
                        if let Some(e) = self.end_stmt(code)? { return Ok(Some(e)); }
                        (self.had_cmd, self.closed) = (false, false);
                        if self.deferred.is_none() { self.deferred = Some(End::Unexpected(1, 1, start, end)); }
                        Ok(None)
                    }
                    None => Ok(Some(End::Unexpected(1, 1, start, end))),
                    Some(4) if self.fst == 1 => Ok(Some(End::Syntax(line, col, b"Expected NAME, got RPAREN"))),
                    Some(t) => Ok(Some(diag::close_err(t, line, col, b"RPAREN").unwrap_or(End::Unsupported))),
                };
            }
            Tok::Eof(..) if self.capture && !self.eof => return Ok(Some(End::Unsupported)),
            t => (t, false),
        };
        // Inside `name=(...)`: words are element values, `[k]=v` sets a key.
        if self.word_only != 0 {
            return match tok {
                Tok::Word { start, end, flags, .. } if self.word_only == 1 => {
                    self.word_only = 2;
                    self.word(tok, (start, end, flags), K_ARG, (0, 0), src, shell, code)
                }
                Tok::Eof(..) if self.word_only == 2 => {
                    code.emit(INVOKE, &[0, 1])?;
                    code.emit(RETURN, &[EXIT])?;
                    self.stage = 3;
                    Ok(None)
                }
                _ => Ok(Some(End::Unsupported)),
            };
        }
        if self.arr.is_some() {
            return match tok {
                Tok::Op { kind: OP_LP, .. } => Ok(None),
                Tok::Op { kind: OP_RP, .. } => self.close_arr(code),
                Tok::Newline(..) => Ok(None),
                Tok::Eof(l, c) => Ok(Some(End::Syntax(l, c, EOF_MSGS[0]))),
                Tok::Word { start, end, flags, .. } => {
                    let text = src.slice(start as usize, end as usize).ok_or(code::Fault::Invalid)?;
                    let a = self.arr.ok_or(code::Fault::Invalid)?;
                    if flags & (lex::W_QUOTED | lex::W_SPECIAL) != lex::W_QUOTED && text.first() == Some(&b'[') {
                        // An indexed literal is staged, and its keyed words run in order on
                        // the old value: a key or value that reads the target, or a key with
                        // a side effect, would see another state than shipped.
                        let target = src.slice(a.ns as usize, a.ne as usize).unwrap_or(b"");
                        let keyed = text.iter().position(|&b| b == b']').filter(|&c| c >= 2)
                            .filter(|&c| text.get(c + 1) == Some(&b'='))
                            .filter(|&c| {
                                let (k, v) = (text.get(1..c).unwrap_or(b""), text.get(c + 2..).unwrap_or(b""));
                                k.len() <= 64 && !k.iter().any(|b| b"[]=".contains(b)) && !k.windows(2).any(|w| w == b"++" || w == b"--")
                                    && !has_ident(k, target) && !(v.iter().any(|b| b"$`".contains(b)) && (has_ident(v, target) || has_ident(v, b"set")))
                            });
                        let Some(close) = keyed else { return Ok(Some(End::Unsupported)); };
                        let veq = start + close as u32 + 1;
                        code.emit(QUOTED, &[veq + 1, veq + 1])?;
                        return self.word(tok, (veq + 1, end, flags), K_ELEM, (start + 1, start + close as u32), src, shell, code);
                    }
                    if plain_target_mix(text, src.slice(a.ns as usize, a.ne as usize).unwrap_or(b"")) { return Ok(Some(End::Unsupported)); }
                    let idx = self.word.checked_sub(a.w0).ok_or(code::Fault::Invalid)?;
                    self.word(tok, (start, end, flags), K_ELEM, (u32::MAX, u32::try_from(idx).map_err(|_| Fail::Arguments)?), src, shell, code)
                }
                _ => Ok(Some(End::Unsupported)),
            };
        }
        if let Some((mode_fd, op_end)) = self.expect_redir.take() {
            return match tok {
                Tok::Word { start, end, flags, .. } => {
                    let mode = mode_fd >> 4;
                    // A here-doc target is its body, located by the lexer with the delimiter.
                    let (start, end, flags): (u32, u32, u16) = if !matches!(mode, 4 | 5) { (start, end, u16::from(flags)) } else {
                        let (s, e) = self.lex.body;
                        let cap = crate::limits::index_of("maxHeredocSize").map_or(0, |i| shell.lim.vals[i]);
                        if u64::from(e - s) > cap { return Ok(Some(End::Unsupported)); }
                        let eof_nl = if self.lex.body_nl { lex::W_EOF_NL } else { 0 };
                        (s, e, (if flags & W_QUOTED != 0 { u16::from(W_QUOTED) } else { u16::from(W_SPECIAL) }) | eof_nl)
                    };
                    let proc_out = matches!(mode, 0 | 1 | 6 | 7 | 8) && !self.closed && self.cskip.is_none();
                    if mode < 3 || mode > 5 {
                        let (bad, rel) = static_redir_bad(src, (start, end, flags), proc_out)?;
                        if bad { return Ok(Some(End::Unsupported)); }
                        if mode <= 9 { self.has_rel_redir |= rel; }
                    }
                    self.redirs.try_push((mode_fd, op_end, start, end, flags))?; self.has_redir = true; Ok(None)
                }
                Tok::Eof(l, c) | Tok::Newline(l, c) | Tok::Op { line: l, col: c, .. } => Ok(Some(End::Syntax(l, c,
                    if matches!(mode_fd >> 4, 4 | 5) { b"Expected here-document delimiter" } else { b"Expected redirection target" }))),
            };
        }
        if self.redir_fd.is_some() && !matches!(tok, Tok::Op { kind: OP_REDIR, .. }) { return Ok(Some(End::Unsupported)); }
        let header = self.fst != 0;
        if self.cond != 0 { return self.step_cond(tok, src, shell, code); }
        if let Some(&k @ 6..=11) = self.frames.last() { return self.case_tok(k, tok, src, shell, code); }
        if !header && !self.redirs.is_empty() && matches!(tok, Tok::Eof(..) | Tok::Newline(..) | Tok::Op { kind: OP_SEMI | OP_BIN | OP_RP | lex::OP_CASE, .. }) {
            if let Some(&(mode_fd, op_end, start, end, flags)) = self.redirs.get(self.redir_idx) {
                if self.redir_idx == 0 && self.closed { self.cred_open(code)?; }
                self.redir_idx += 1;
                code.emit(QUOTED, &[op_end, op_end])?;
                let kind = match mode_fd >> 4 { 3 => K_HERE, 4 | 5 => K_BODY, _ => K_REDIR };
                self.hd_nl = if kind == K_BODY && flags & lex::W_EOF_NL != 0 { start } else { 0 };
                if let Some(e) = self.word(orig, (start, end, (flags & !lex::W_EOF_NL) as u8), kind, (mode_fd, 0), src, shell, code)? { return Ok(Some(e)); }
                if self.pending.is_none() { self.pending = Some(orig); }
                return Ok(None);
            }
            self.redirs.clear();
            self.redir_idx = 0;
            if self.cskip.is_some() { self.cred_close(code)?; }
        }
        if close_eof { self.eof = true; }
        match tok {
            Tok::Eof(l, c) => {
                if self.arr.is_some() { return Ok(Some(End::Syntax(l, c, EOF_MSGS[0]))); }
                if let Some(&top) = self.frames.last() {
                    if self.sc.is_some() || self.pipe.active || self.pipe.neg { return Ok(Some(End::Unsupported)); }
                    if top == 12 { return Ok(Some(End::Syntax(l, c, forms::ESAC_EOF))); }
                    let body = self.word > 0 || self.asg || self.has_redir || self.opens.last().is_some_and(|o| o.n != self.count);
                    if self.fst == 2 || self.fst == 3 { return Ok(Some(End::Unsupported)); }
                    return Ok(Some(End::Syntax(l, c, match top {
                        3 if body => b"Expected FI, got EOF",
                        func::F_BODY => b"Expected RBRACE, got EOF",
                        5 if body => b"Expected DONE, got EOF",
                        4 if self.fst == 1 => b"Expected NAME, got EOF",
                        _ => EOF_MSGS.get(top as usize).copied().unwrap_or(b"syntax error"),
                    })));
                }
                if let Some(e) = self.end_stmt(code)? { return Ok(Some(e)); }
                if self.sc.is_some() { return Ok(Some(End::Unsupported)); }
                if let Some(d) = self.deferred.take() { self.def_err = true; return Ok(Some(d)); }
                if (self.deep && self.nounset && !self.capture) || (self.cwd_chg && self.has_rel_redir) || (!self.in_alias && self.expand_aliases && (self.alias_bad || self.dyn_cmd)) { return Ok(Some(End::Unsupported)); }
                if self.capture { code.emit(MARK, &[M_STAGE_END])?; code.emit(RETURN, &[CAPTURE])?; } else { code.emit(RETURN, &[EXIT])?; }
                self.stage = 3;
            }
            Tok::Newline(..) | Tok::Op { kind: OP_SEMI, .. } if header => return self.for_sep(matches!(tok, Tok::Newline(..)), src, code),
            Tok::Newline(..) => {
                if self.pipe.neg && !self.had_cmd { return Ok(Some(End::Unsupported)); }
                if (self.pipe.active || self.sc.is_some()) && !self.had_cmd { return Ok(None); }
                if let Some(e) = self.end_stmt(code)? { return Ok(Some(e)); }
                (self.had_cmd, self.closed) = (false, false);
            }
            Tok::Op { kind, start, end, line, col } => {
                let op = src.slice(start as usize, end as usize);
                if kind == OP_REDIR {
                    // A substitution body opening a command with a redirect (the `$(< file)` shorthand) is a later seam.
                    if header || self.cred_bad() || self.lj != 0 || self.decl.is_some() || (self.capture && self.word == 0 && !self.closed) { return Ok(Some(End::Unsupported)); }
                    if !self.had_cmd { self.begin_stage(code)?; self.had_cmd = true; }
                    let (mode, def) = match op {
                        Some(b">") => (0, 1), Some(b">>") => (1, 1), Some(b"<") => (2, 0),
                        Some(b"<<<") => (3, 0), Some(b"<<") => (4, 0), Some(b"<<-") => (5, 0),
                        Some(b">|") => (6, 1), Some(b"&>") => (7, 1), Some(b"&>>") => (8, 1), Some(b"<>") => (9, 0),
                        // A `>&` without a descriptor writes a file target to both streams.
                        Some(b">&") => (if self.redir_fd.is_some() { 10 } else { 12 }, 1), Some(b"<&") => (11, 0),
                        _ => return Err(code::Fault::Invalid.into()),
                    };
                    // The empty piece opening a target follows a `<` or `>`, marking it a redirect word.
                    self.expect_redir = Some(((mode << 4) | self.redir_fd.take().unwrap_or(def), end - u32::from(mode >= 5)));
                    return Ok(None);
                }
                self.closed = false;
                match kind {
                    _ if header => return Ok(Some(End::Unsupported)),
                    OP_SEMI if self.had_cmd => {
                        if let Some(e) = self.end_stmt(code)? { return Ok(Some(e)); }
                        self.had_cmd = false;
                    }
                    OP_SEMI if !self.frames.is_empty() || self.sc.is_some() || self.pipe.active || self.pipe.neg || self.count >= syntax::TOP_STMT_CAP as u32 => {
                        return Ok(Some(match self.frames.last().copied() {
                            Some(t @ (2 | 4)) if self.fst == 0 && self.sc.is_none() && !self.pipe.active && !self.pipe.neg => {
                                if t == 2 && self.opens.last().is_some_and(|o| o.n != self.count) { End::Unexpected(line, col, start, end) }
                                else { diag::close_err(t, line, col, b"SEMICOLON").unwrap_or(End::Unsupported) }
                            }
                            Some(4) if self.fst == 1 && self.sc.is_none() && !self.pipe.active && !self.pipe.neg => {
                                End::Syntax(line, col, b"Expected NAME, got SEMICOLON")
                            }
                            _ => End::Unsupported,
                        }));
                    }
                    OP_BIN if self.had_cmd && op == Some(b"|") => {
                        if self.pfatal || self.lj != 0 || self.gjmp { return Ok(Some(End::Unsupported)); }
                        self.deep |= self.pvar;
                        if let Some(e) = self.flush_cmd(code)? { return Ok(Some(e)); }
                        self.finish_stage(true, code)?;
                        self.had_cmd = false;
                    }
                    OP_BIN if self.had_cmd && matches!(op, Some(b"&&" | b"||")) => {
                        if let Some(e) = self.end_pipe(true, code)? { return Ok(Some(e)); }
                        self.sc = Some(code.branch(if op == Some(b"&&") { JNZ } else { JZ }, 0)?);
                        self.had_cmd = false;
                    }
                    OP_BIN => return Ok(Some(End::Unsupported)),
                    lex::OP_CASE if self.frames.last() == Some(&12) => return self.case_term(op.unwrap_or(b""), code),
                    lex::OP_CASE if self.frames.is_empty() => return Ok(Some(End::Unexpected(line, col, start, end))),
                    lex::OP_CASE => return Ok(Some(End::Unsupported)),
                    OP_LP if !self.had_cmd => if let Some(e) = self.open(0, code)? { return Ok(Some(e)); },
                    OP_RP => {
                        if !self.had_cmd && (self.sc.is_some() || self.pipe.active || self.pipe.neg) { return Ok(Some(End::Unsupported)); }
                        if let Some(e) = self.end_stmt(code)? { return Ok(Some(e)); }
                        self.close(code)?;
                    }
                    OP_LP => return Ok(Some(if start > 0 && matches!(src.byte(start as usize - 1), Some(b'=' | b'@' | b'+' | b'*' | b'?')) { End::Unsupported } else { End::Unexpected(line, col, start, end) })),
                    _ => return Ok(Some(End::Unexpected(line, col, start, end))),
                }
            }
            Tok::Word { start, end, flags, line, col } => {
                let text = src.slice(start as usize, end as usize).ok_or(code::Fault::Invalid)?;
                let bare = flags & (W_QUOTED | W_SPECIAL | W_EQ) == 0;
                if self.lj != 0 {
                    let n = crate::util::parse_u64(text).filter(|&n| n > 0 && n < 256 && bare && flags & W_IO == 0 && self.ln == 0);
                    let Some(n) = n else { return Ok(Some(End::Unsupported)) };
                    self.ln = n as u32;
                    return Ok(None);
                }
                if flags & W_IO != 0 {
                    if header || self.cred_bad() { return Ok(Some(End::Unsupported)); }
                    let Some(fd) = crate::util::parse_u64(text).filter(|&v| v < 16) else { return Ok(Some(End::Unsupported)); };
                    self.redir_fd = Some(fd as u32);
                    return Ok(None);
                }
                // An arithmetic command stands alone: its body, without outer blanks, is one quoted word.
                if flags & lex::W_ARITH != 0 {
                    if self.fst == 1 { return self.cfor_head((start, end), src, code); }
                    if text.contains(&b';') || header || self.had_cmd || self.closed || self.count >= syntax::TOP_STMT_CAP as u32 { return Ok(Some(End::Unsupported)); }
                    self.begin_stage(code)?;
                    code.emit(MARK, &[M_ARITH])?;
                    self.deep = true;
                    let raw = text.get(2..text.len().saturating_sub(2)).unwrap_or(b"");
                    let at = start + 2 + (raw.len() - raw.trim_ascii_start().len()) as u32;
                    code.emit(QUOTED, &[at, at + raw.trim_ascii().len() as u32])?;
                    code.emit(END_WORD, &[])?;
                    code.emit(TEST, &[self.depth, 1 | T_ARITH << 2])?;
                    code.emit(MARK, &[M_CEND])?;
                    (self.count, self.stmt, self.closed, self.had_cmd) = (self.count + 1, true, true, true);
                    return Ok(None);
                }
                match self.fst {
                    1 => {
                        if !bare || !syntax::identifier(text) || (RESERVED.contains(&text) && !matches!(text, b"do" | b"done" | b"in")) || matches!(text, b"LINENO" | b"PIPESTATUS") {
                            return Ok(Some(End::Unsupported));
                        }
                        code.emit(MARK, &[M_FOR])?;
                        self.fst = 2; self.opens.last_mut().ok_or(code::Fault::Invalid)?.name = (start, end); return Ok(None);
                    }
                    2 | 6 if bare && text == b"in" => { self.fst = 3; return Ok(None); }
                    2 | 6 if bare && text == b"do" => {
                        self.for_args(src, code)?;
                        self.fst = 4;
                        return Ok(self.keyword(b"do", (start, end, line, col), code)?.flatten());
                    }
                    2 | 6 if bare && text == b"done" => return Ok(Some(End::Syntax(line, col, b"Expected DO, got DONE"))),
                    2 | 6 => return Ok(Some(End::Unsupported)),
                    3 => return self.word(tok, (start, end, flags), K_LIST, (0, 0), src, shell, code),
                    4 | 5 => if !bare || text != b"do" { return Ok(Some(End::Unsupported)); }
                    _ => {}
                }
                // A closing word may follow a compound directly: `if (a) then`, `{ (a) }`.
                if self.closed {
                    if flags & W_QUOTED != 0 || !matches!(text, b"then" | b"do" | b"fi" | b"done" | b"elif" | b"else" | b"}" | b"esac") {
                        return Ok(Some(End::Unsupported));
                    }
                    if let Some(e) = self.end_stmt(code)? { return Ok(Some(e)); }
                    (self.had_cmd, self.closed) = (false, false);
                }
                if !self.had_cmd && flags & W_QUOTED == 0 && text.len() <= 8 {
                    if let Some(end) = self.keyword(text, (start, end, line, col), code)? { return Ok(end); }
                }
                if !self.had_cmd && bare && matches!(text, b"break" | b"continue") {
                    self.begin_stage(code)?;
                    (self.had_cmd, self.lj, self.ln) = (true, 1 + u8::from(text == b"continue"), 0);
                    return Ok(None);
                }
                if !self.had_cmd && !text.contains(&b'=') && self.fn_start(src, end) {
                    if let Some(e) = self.fn_name((start, end, flags), src) { return Ok(Some(e)); }
                    self.fdef = 2;
                    return Ok(None);
                }
                if !self.had_cmd { self.begin_stage(code)?; self.emit_line(line, code)?; }
                self.had_cmd = true;
                if self.decl.is_some() {
                    if text.starts_with(b"BASH_ALIAS_") { self.alias_bad = true; }
                    return self.decl_word(tok, (start, end, flags), src, shell, code);
                }
                if self.word == 0 && !self.asg && flags & W_QUOTED == 0 && matches!(text, b"declare" | b"typeset" | b"readonly" | b"export" | b"local") {
                    if self.in_alias { self.alias_bad = true; }
                    let kind = match text {
                        b"readonly" => D_READONLY,
                        b"export" => D_EXPORT,
                        b"local" => D_LOCAL,
                        _ => D_DECLARE,
                    };
                    if self.fdepth > 0 || self.has_redir { return Ok(Some(End::Unsupported)); } // function scope / redirected decl: unmodelled
                    let mut d = DeclSt { kind, flags: if text == b"typeset" { F_TYPESET } else { 0 }, opts: false, no_arr: false, args: 0, wg: 0, first_pc: u32::MAX, ns: start, ne: end, raw: false, fa: 0, fb: 0, ga: 0, gb: 0 };
                    if kind == D_LOCAL {
                        // `local` outside a function reports once per command, before any
                        // operand; decl_word then consumes the operands without effect.
                        d.first_pc = code.pc()?;
                        code.emit(MARK, &[pack_decl((u16::from(D_LOCAL) << KIND_SHIFT) | F_FIRST)])?;
                        code.emit(QUOTED, &[start, start])?;
                        code.emit(END_WORD, &[])?;
                        code.emit(DECL, &[start, end])?;
                    }
                    self.decl = Some(d);
                    return Ok(None);
                }
                if self.word == 0 && flags & (W_QUOTED | W_SPECIAL) != W_QUOTED {
                    // `name[sub]=` and `name+=` carry no W_EQ (the subscript or `+` clears the
                    // identifier before `=`); a variable in the lhs keeps it a command word.
                    let aw = assign_word(text, start).filter(|_| flags & W_EQ != 0 || flags & W_VAR == 0);
                    if let Some((ns, ne, eq, append)) = aw {
                        if src.slice(ns as usize, ne as usize).is_some_and(|n| n.starts_with(b"BASH_ALIAS_")) { self.alias_bad = true; }
                        if eq + 1 == end && src.byte(end as usize) == Some(b'(') {
                            // `name=(...)` / `name+=(...)`: an array literal.
                            code.emit(if append { ASETA } else { ASET }, &[ns, ne])?;
                            self.arr = Some(ArrLit { base: self.depth, w0: self.word, ns, ne });
                            self.asg = true;
                            return Ok(None);
                        }
                        code.emit(QUOTED, &[eq + 1, eq + 1])?;
                        self.asg = true;
                        return self.word(tok, (eq + 1, end, flags), if append { K_APND } else { K_ASG }, (ns, ne), src, shell, code);
                    }
                    // A malformed `name=` lhs is unsupported, never a command word.
                    if flags & W_EQ != 0 { return Ok(Some(End::Unsupported)); }
                }
                if self.word == 0 {
                    if self.asg { return Ok(Some(End::Unsupported)); }
                    if flags & (lex::W_VAR | lex::W_ARITH) != 0 { self.dyn_cmd = true; }
                    if flags & W_SPECIAL != 0 && text != b"[" {
                        return self.word(tok, (start, end, flags), K_CMD, (0, 0), src, shell, code);
                    }
                    if (bare && RESERVED.contains(&text)) || !self.check_cmd(text, shell) { return Ok(Some(End::Unsupported)); }
                } else if self.wrap_st != 0 {
                    if !self.check_wrap_arg(text, flags, shell) { return Ok(Some(End::Unsupported)); }
                } else if self.nested_st != 0 {
                    if self.nested_st & !N_FIND_BIT == N_SH_SRC {
                        if !self.check_sh_src(src, (start, end, flags))? { return Ok(Some(End::Unsupported)); }
                    } else if !self.check_nested_arg(text, flags, shell) { return Ok(Some(End::Unsupported)); }
                } else if self.shopt_st != 0 {
                    if !self.check_shopt_arg(text, flags) { return Ok(Some(End::Unsupported)); }
                } else if self.comp_st != 0 {
                    if !self.check_comp_arg(text, flags, shell)? { return Ok(Some(End::Unsupported)); }
                } else if self.alias_st {
                    if flags & (lex::W_VAR | lex::W_ARITH | lex::W_GLOB | lex::W_BRACE) != 0 {
                        self.alias_bad = true;
                    } else if let Some(lit) = alias_unit::unquote_alias_lit(text, self.frames.budget())? {
                        if let Some(eq) = lit.iter().position(|&b| b == b'=') {
                            let val = lit.get(eq + 1..).unwrap_or(b"");
                            if let Some(m) = alias_unit::validate_alias_val(val, self.frames.budget(), shell, &self.wd, self.nounset, self.alias_depth)? {
                                (self.expand_aliases, self.nounset, self.deep, self.cwd_chg, self.has_rel_redir) = (
                                    self.expand_aliases | m.expand_aliases, self.nounset | m.nounset, self.deep | m.deep, self.cwd_chg | m.cwd_chg, self.has_rel_redir | m.has_rel_redir,
                                );
                            } else { self.alias_bad = true; }
                        }
                    } else { self.alias_bad = true; }
                } else if self.trap_st != 0 {
                    if self.trap_st != 2 {
                        if flags & W_VAR != 0 { return Ok(Some(End::Unsupported)); }
                        if self.trap_st == 1 && text == b"--" { self.trap_st = 3; }
                        else if self.trap_st == 1 && text.len() > 1 && text.first() == Some(&b'-') { self.trap_st = 2; }
                        else if matches!(self.trap_st, 1 | 3) {
                            if !traps::is_reset(text) && !text.is_empty() {
                                let mut act = KBytes::new_in(self.frames.budget());
                                if flags & (W_QUOTED | W_SPECIAL) == W_QUOTED || flags & (W_QUOTED | W_SPECIAL) == 0 {
                                    act.try_extend_from_slice(text)?;
                                } else {
                                    let raw = src.slice(start as usize, end as usize).unwrap_or(b"");
                                    if !traps::decode_dquote(raw, &mut act)? { return Ok(Some(End::Unsupported)); }
                                }
                                if !act.is_empty() { self.trap_acts.try_push(act)?; }
                            }
                            self.trap_st = 4;
                        }
                    }
                } else if self.set_st != 0 {
                    if flags & W_SPECIAL != 0 { return Ok(Some(End::Unsupported)); }
                    self.set_st = match self.set_st {
                        1 if text == b"--" => 0,
                        1 | 2 if matches!(text, b"-u" | b"+u" | b"nounset") => { self.nounset = true; 1 }
                        1 | 2 if matches!(text, b"-e" | b"+e" | b"errexit") => 1,
                        1 if matches!(text, b"-o" | b"+o") => 2,
                        // The shared redirection services read noclobber when each target opens.
                        1 if matches!(text, b"-C" | b"+C") => 1,
                        2 if text == b"noclobber" => 1,
                        1 if text.len() > 1 && matches!(text.first(), Some(b'-' | b'+')) && text[1..].iter().all(|&b| matches!(b, b'e' | b'u' | b'C')) => {
                            if text[1..].contains(&b'u') { self.nounset = true; }
                            1
                        }
                        1 if matches!(text.first(), Some(b'-' | b'+')) => return Ok(Some(End::Unsupported)),
                        1 => 0,
                        _ if text == b"pipefail" => 1,
                        _ => return Ok(Some(End::Unsupported)),
                    };
                }
                return self.word(tok, (start, end, flags), K_ARG, (0, 0), src, shell, code);
            }
        }
        Ok(None)
    }
}

const N_ENV: u8 = 1;
const N_ENV_ARG: u8 = 2;
const N_TO_OPT: u8 = 3;
const N_TO_ARG: u8 = 4;
const N_TO_CMD: u8 = 5;
const N_XARGS: u8 = 6;
const N_XARGS_ARG: u8 = 7;
const N_TIME: u8 = 8;
const N_TIME_ARG: u8 = 9;
const N_FIND: u8 = 10;
const N_FIND_CMD: u8 = 11;
const N_FIND_ARG: u8 = 12;
const N_FIND_VAL: u8 = 13;
const N_SH_OPT: u8 = 14;
const N_SH_SRC: u8 = 15;
const N_SH_ARGS: u8 = 16;
const N_FIND_BIT: u8 = 0x80;

// Decodes a literal (expansion-free) word to its runtime byte string for `sh -c`/`bash -c`.
fn decode_lit_arg(raw: &[u8], flags: u8, live: &Budget) -> Result<Option<KBytes>, Fail> {
    if flags & lex::W_VAR != 0 { return Ok(None); }
    if flags & lex::W_SPECIAL == 0 { return Ok(Some(bytes_in(raw, live)?)); }
    let mut out = KBytes::with_capacity_in(raw.len(), live)?;
    let (mut i, mut q) = (0usize, 0u8);
    while let Some(&b) = raw.get(i) {
        if q == 2 {
            if b == b'\'' { q = 0; } else { out.try_push(b)?; }
            i += 1;
            continue;
        }
        match (b, raw.get(i + 1).copied()) {
            (b'\'', _) if q == 0 => { q = 2; i += 1; }
            (b'"', _) => { q ^= 1; i += 1; }
            (b'\\', Some(b'\n')) => i += 2,
            (b'\\', Some(c)) if q == 0 || matches!(c, b'$' | b'`' | b'"' | b'\\') => { out.try_push(c)?; i += 2; }
            (b'\\', None) => return Ok(None),
            (b'$' | b'`', _) => return Ok(None),
            _ if q == 0 && matches!(b, b'*' | b'?' | b'[' | b'~' | b'{' | b'}') => return Ok(None),
            _ => { out.try_push(b)?; i += 1; }
        }
    }
    Ok((q == 0).then_some(out))
}

pub(super) fn fmt_unexpected(pool: &Pool, s: u32, e: u32, live: &Budget) -> Result<KBytes, Fail> {
    let raw = pool.slice(s as usize, e as usize).unwrap_or(b"?");
    let mut msg = KBytes::with_capacity_in(raw.len() + 36, live)?;
    msg.try_extend_from_slice(b"syntax error near unexpected token `")?;
    msg.try_extend_from_slice(raw)?;
    msg.try_push(b'\'')?;
    Ok(msg)
}

pub(in crate::fiber) enum ParseCheck {
    Ok,
    Blank,
    Unsupported,
    Lexer { line: u32, msg: &'static [u8] },
    Parser { line: u32, col: u32, msg: KBytes },
}

/// Validates `src` through the `bc2` front end with work accounting.
pub(in crate::fiber) fn bc_parse_check(
    src: &[u8], live: &Budget, shell: &Shell, cwd: &[u8], charge: &mut impl FnMut(u64) -> Result<(), Fail>,
) -> Result<ParseCheck, Fail> {
    charge(1 + (src.len() / BYTE_CHUNK) as u64)?;
    let mut pool = Pool::new(live);
    pool.src = bytes_in(src, live)?;
    let (mut f, mut em) = (Front::new(live), Emitter::new(live));
    f.wd.try_extend_from_slice(cwd)?;
    loop {
        charge(1)?;
        match f.stage {
            0 => if f.step_scan(&pool.src)? {
                if f.blank { return Ok(ParseCheck::Blank); }
                let fast = f.ascii && !f.has_nl && pool.src.first().is_some_and(|&b| !matches!(b, b'\t'..=b'\r' | b' '));
                if !fast { f.begin_norm(); } else { pool.src_len = pool.src.len(); (f.lex.end, f.stage) = (pool.src_len, 2); }
            },
            1 => if f.step_norm(&pool.src)? {
                if f.norm_hd { return Ok(ParseCheck::Unsupported); }
                pool.src = core::mem::replace(&mut f.norm, KBytes::new_in(live));
                pool.src_len = pool.src.len();
                (f.lex.end, f.stage) = (pool.src_len, 2);
            },
            2 => if let Some(tok) = f.pending.take() {
                let eof = matches!(tok, lex::Tok::Eof(_, _));
                if let Some(end) = f.step_tok(tok, &mut pool, shell, &mut em)? {
                    if !eof && !matches!(end, End::Unsupported) { f.err = Some(end); continue; }
                    return Ok(match end {
                        End::Unsupported => ParseCheck::Unsupported,
                        End::Syntax(line, col, msg) => ParseCheck::Parser { line, col, msg: bytes_in(msg, live)? },
                        End::Unexpected(line, col, s, e) => ParseCheck::Parser { line, col, msg: fmt_unexpected(&pool, s, e, live)? },
                    });
                }
                if f.stage == 3 { return Ok(ParseCheck::Ok); }
            } else {
                match f.lex.step(&mut pool) {
                    Ok(tok) => f.pending = tok,
                    Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
                    Err(lex::LexErr::Unsupported) => return Ok(ParseCheck::Unsupported),
                    Err(lex::LexErr::Syntax { line, col, msg }) => {
                        return Ok(if col == u32::MAX { ParseCheck::Lexer { line, msg } }
                            else { ParseCheck::Parser { line, col, msg: bytes_in(msg, live)? } });
                    }
                }
            },
            _ => return Ok(ParseCheck::Ok),
        }
    }
}

/// Returns `true` when `text` lexes as exactly one `Tok::Word` followed by `Tok::Eof`.
pub(in crate::fiber) fn bc_check_word(text: &[u8], live: &Budget, charge: &mut impl FnMut(u64) -> Result<(), Fail>) -> Result<bool, Fail> {
    charge(1 + (text.len() / BYTE_CHUNK) as u64)?;
    let mut pool = Pool::new(live);
    pool.src = bytes_in(text, live)?;
    pool.src_len = pool.src.len();
    let mut lx = lex::Lex::new(live);
    lx.end = pool.src_len;
    let mut saw = false;
    loop {
        charge(1)?;
        match lx.step(&mut pool) {
            Ok(None) => {}
            Ok(Some(lex::Tok::Word { .. })) if !saw => saw = true,
            Ok(Some(lex::Tok::Eof(..))) => return Ok(saw),
            Ok(Some(_)) | Err(lex::LexErr::Syntax { .. } | lex::LexErr::Unsupported) => return Ok(false),
            Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
        }
    }
}

// `select` is a plain command name for the shipped parser.
const RESERVED: [&[u8]; 21] = [
    b"!", b"[[", b"]]", b"{", b"}", b"case", b"coproc", b"do", b"done", b"elif", b"else",
    b"esac", b"fi", b"for", b"function", b"if", b"in", b"then", b"time", b"until", b"while",
];
