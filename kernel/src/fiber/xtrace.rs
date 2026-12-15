//! Resumable `xtrace` (`set -x`, `PS4` expansion via `WordEval`) and `verbose` (`set -v`, §5.8.3).
use super::super::super::expand::number;
use super::super::super::syntax::{RedirTarget, Span, WordId};
use super::super::*;

pub(in super::super::super) struct TraceBuf {
    pub(in super::super) done: bool,
    /// Captured `PS4` (`None`: unset), valid only once `ps4_seen` is set.
    pub(in super::super) ps4: Option<KBytes>,
    pub(in super::super) ps4_seen: bool,
    pub(in super::super) lines: KVec<KBytes>,
}
impl TraceBuf { pub(in super::super) fn new(live: &Budget) -> Self { Self { done: false, ps4: None, ps4_seen: false, lines: KVec::new_in(live) } } }
pub(in super::super) struct XtraceState {
    pub(in super::super) prior_prog: KRc<Program>, ps4_word: WordId, raw_ps4: KBytes,
    saved_exit: i32, saved_subst_exit: Option<i32>, lines: KVec<KBytes>, ev: Option<KBox<WordEval>>,
}
#[inline(never)]
pub(super) fn xtrace_quote(word: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    if word.is_empty() { return Ok(out.try_extend_from_slice(b"''")?); }
    if word.iter().any(|&b| b < 0x20 || b == 0x7f || b == b'\\') {
        const HEX: &[u8] = b"0123456789abcdef";
        out.try_extend_from_slice(b"$'")?;
        for &b in word {
            match b {
                b'\\' => out.try_extend_from_slice(b"\\\\")?, b'\n' => out.try_extend_from_slice(b"\\n")?,
                b'\r' => out.try_extend_from_slice(b"\\r")?, b'\t' => out.try_extend_from_slice(b"\\t")?,
                b if b < 0x20 || b == 0x7f => out.try_extend_from_slice(&[b'\\', b'x', HEX.get((b >> 4) as usize).copied().unwrap_or(b'0'), HEX.get((b & 0xf) as usize).copied().unwrap_or(b'0')])?,
                b => out.try_push(b)?,
            }
        }
        return Ok(out.try_push(b'\'')?);
    }
    if word.contains(&b'\'') {
        out.try_push(b'"')?;
        for &b in word { if matches!(b, b'"' | b'$' | b'`') { out.try_push(b'\\')?; } out.try_push(b)?; }
        return Ok(out.try_push(b'"')?);
    }
    if word.iter().any(|&b| b == b' ' || b"\"$`&|;<>()*?[]#~=!{}".contains(&b)) {
        out.try_push(b'\'')?; out.try_extend_from_slice(word)?; return Ok(out.try_push(b'\'')?);
    }
    Ok(out.try_extend_from_slice(word)?)
}
impl Fiber {
    #[inline(never)]
    pub(in super::super) fn stmt_prelude(&mut self, program: &Program, span: Span, top: bool) -> Result<bool, Fail> {
        if self.opts.noexec { self.last_exit = 0; if top { self.update_status()?; } return Ok(true); }
        if self.opts.verbose && self.vm.subst_depth == 0 {
            let src = span.get(&program.source);
            if !src.is_empty() { self.write_out(Chan::Stderr, src)?; self.write_out(Chan::Stderr, b"\n")?; }
        }
        Ok(false)
    }
    fn capture_ps4(&self) -> Result<Option<KBytes>, Fail> { Ok(self.env.get(b"PS4").map(|e| bytes_in(&e.value, &self.live)).transpose()?) }
    #[inline(never)]
    pub(in super::super) fn after_scalar_assign(&mut self, trace: &mut TraceBuf, name: &[u8], val: &[u8]) -> Result<(), Fail> {
        if self.opts.xtrace {
            if !trace.ps4_seen { trace.ps4 = self.capture_ps4()?; trace.ps4_seen = true; }
            let mut line = KBytes::with_capacity_in(name.len().saturating_add(val.len()).saturating_add(2), &self.live)?;
            for p in [name, b"=", val, b"\n"] { line.try_extend_from_slice(p)?; }
            trace.lines.try_push(line)?;
        }
        if name == b"PIPESTATUS" { self.arrays.pipestatus = None; self.arrays.pipestatus_dirty = true; }
        Ok(())
    }
    #[inline(never)]
    pub(in super::super) fn finish_bare_simple(&mut self, redirs: Span, s: &mut Simple) -> Result<Option<Flow>, Fail> {
        self.last_arg = None;
        if self.opts.xtrace && !s.trace.lines.is_empty() {
            let lines = core::mem::replace(&mut s.trace.lines, KVec::new_in(&self.live));
            let ps4 = if s.trace.ps4_seen { s.trace.ps4.take() } else { self.capture_ps4()? };
            if !redirs.is_empty() { self.vm.opt.bare_ps4 = ps4; self.vm.opt.bare_lines = lines; self.push_bare_redirs(redirs)?; return Ok(Some(Flow::Next)); }
            self.last_exit = self.vm.last_subst_exit.unwrap_or(0);
            if let Some(st) = self.prepare_xtrace(ps4, lines)? { self.vm.frames.try_push(Frame::Xtrace(st))?; }
            return Ok(Some(Flow::Next));
        }
        self.push_bare_redirs(redirs)?; Ok(Some(Flow::Next))
    }
    #[inline(never)]
    pub(in super::super) fn trace_simple_cmd(&mut self, s: &mut Simple) -> Result<bool, Fail> {
        s.trace.done = true;
        if let Some(name) = s.name.as_deref() {
            let mut line = KBytes::new_in(&self.live);
            xtrace_quote(name, &mut line)?;
            for a in s.args.iter() { line.try_push(b' ')?; xtrace_quote(a, &mut line)?; }
            line.try_push(b'\n')?; s.trace.lines.try_push(line)?;
        }
        if s.trace.lines.is_empty() { return Ok(true); }
        let lines = core::mem::replace(&mut s.trace.lines, KVec::new_in(&self.live));
        let ps4 = if s.trace.ps4_seen { s.trace.ps4.take() } else { self.capture_ps4()? };
        if let Some(st) = self.prepare_xtrace(ps4, lines)? { self.vm.opt.xtrace_req = Some(st); return Ok(false); }
        Ok(true)
    }
    fn write_xtrace_lines(&mut self, pfx: &[u8], lines: &[KBytes]) -> Result<(), Fail> {
        for line in lines { self.write_out(Chan::Stderr, pfx)?; self.write_out(Chan::Stderr, line)?; }
        Ok(())
    }
    #[inline(never)]
    pub(in super::super) fn prepare_xtrace(&mut self, raw_ps4: Option<KBytes>, lines: KVec<KBytes>) -> Result<Option<KBox<XtraceState>>, Fail> {
        let Some(raw) = raw_ps4 else { self.write_xtrace_lines(b"+ ", &lines)?; return Ok(None); };
        if !raw.iter().any(|&b| matches!(b, b'$' | b'`' | b'\\')) { self.write_xtrace_lines(&raw, &lines)?; return Ok(None); }
        if utf16_len(&raw) > self.shell.lim.vals[I_STRING_LENGTH] { return Err(Fail::StringLength); }
        self.charge_work(1u64.saturating_add((raw.len() / BYTE_CHUNK) as u64))?;
        let (mut delim, mut n) = (KBytes::new_in(&self.scratch), 0i64);
        loop {
            delim.clear();
            for p in [b"__PS4_".as_slice(), number(n).bytes(), b"__"] { delim.try_extend_from_slice(p)?; }
            let (d, mut hit, mut off) = (delim.as_slice(), false, 0usize);
            while let Some(sub) = raw.get(off..off.saturating_add(d.len())) { if sub == d { hit = true; break; } off = off.saturating_add(1); }
            if !hit { break; }
            n = n.wrapping_add(1);
        }
        let mut buf = KBytes::with_capacity_in(raw.len().saturating_add(delim.len().saturating_mul(2)).saturating_add(8), &self.live)?;
        for p in [b"<<".as_slice(), &delim, b"\n", &raw, b"x\n", &delim, b"\n"] { buf.try_extend_from_slice(p)?; }
        let (wc, wcap) = (self.work.clone(), self.shell.lim.vals[I_WORK_UNITS]);
        let mut charge = |u: u64| { let nxt = wc.get().checked_add(u).filter(|&v| v <= wcap).ok_or(())?; wc.set(nxt); Ok(()) };
        let ast = match Ast::parse(&buf, u64::MAX, &self.live, &mut charge) {
            Ok(ast) => ast, Err(syntax::Error::Memory(e)) => return Err(Fail::Mem(e)),
            Err(syntax::Error::Work) => return Err(Fail::Work), Err(_) => { self.write_xtrace_lines(&raw, &lines)?; return Ok(None); }
        };
        let Some(ps4_word) = ast.redirs.first().and_then(|r| match r.target { RedirTarget::HereDoc { content, .. } => Some(content), _ => None }) else { self.write_xtrace_lines(&raw, &lines)?; return Ok(None); };
        let prog = KRc::try_new_in(Program { source: buf, ast, source_name: None }, &self.live).map_err(|(_, e)| e)?;
        let prior_prog = self.switch_program(prog); self.opts.xtrace = false;
        let st = XtraceState { prior_prog, ps4_word, raw_ps4: raw, saved_exit: self.last_exit, saved_subst_exit: self.vm.last_subst_exit, lines, ev: None };
        Ok(Some(KBox::try_new_in(st, &self.live).map_err(|(_, e)| e)?))
    }
    #[inline(never)]
    pub(in super::super) fn step_xtrace(&mut self, program: &Program, mut st: KBox<XtraceState>) -> Result<Option<Step>, Fail> {
        let ps4_word = st.ps4_word;
        match self.scalar_word_job(&program.ast, &mut st.ev, ps4_word, false) {
            Ok(None) => {
                let req = self.vm.subst_req.take(); self.vm.frames.try_push(Frame::Xtrace(st))?;
                let Some(part) = req else { return Ok(Some(Step::OutOfFuel)) };
                if let Err(fail) = self.start_subst(&program.ast, part, 1) {
                    if let Some(Frame::Xtrace(st)) = self.vm.frames.pop() { self.restore_xtrace(&st); }
                    return Err(fail);
                }
                Ok(None)
            }
            Ok(Some(mut exp)) => {
                if exp.ends_with(b"x\n") { exp.truncate(exp.len().saturating_sub(2)); } else if exp.ends_with(b"x") { exp.truncate(exp.len().saturating_sub(1)); }
                self.restore_xtrace(&st); self.write_xtrace_lines(&exp, &st.lines)?; Ok(None)
            }
            Err(fail) => {
                self.restore_xtrace(&st);
                if fail.is_limit() { return Err(fail); } self.write_xtrace_lines(&st.raw_ps4, &st.lines)?; Ok(None)
            }
        }
    }
    fn restore_xtrace(&mut self, st: &XtraceState) {
        self.opts.xtrace = true; self.last_exit = st.saved_exit; self.vm.last_subst_exit = st.saved_subst_exit;
        let _ = self.switch_program(st.prior_prog.clone());
    }
}
#[cfg(test)] #[path = "xtrace_tests.rs"] mod xtrace_tests;
