//! Function definitions, the lexical scope of `return` and `break`/`continue` lowering.
use super::*;
use code::{BRK, DEF, FUNC, RETURN};

// The body frame of a definition. Definition states: 1 after `function`, 2 after `name`
// before `(`, 3 after `(`, 4 before the body, 5 after a `function` name.
pub(super) const F_BODY: u8 = 13;

impl Front {
    // `name (` at a command start begins a definition.
    pub(super) fn fn_start(&self, src: &Pool, end: u32) -> bool {
        let mut j = end as usize;
        while j < src.src_len && j < end as usize + lex::SCAN_STEP && matches!(src.byte(j), Some(b' ' | b'\t')) { j += 1; }
        j < src.src_len && src.byte(j) == Some(b'(')
    }
    // A function name is a plain identifier that names no builtin.
    pub(super) fn fn_name(&mut self, w: (u32, u32, u8), src: &Pool) -> Option<End> {
        let text = src.slice(w.0 as usize, w.1 as usize).unwrap_or(b"");
        if w.2 & (lex::W_QUOTED | lex::W_SPECIAL | lex::W_EQ | lex::W_IO) != 0 || !syntax::identifier(text) || RESERVED.contains(&text)
            || Fiber::bc_is_builtin(text) || self.fsites >= 64 || self.pipe.active || self.pipe.neg
        {
            return Some(End::Unsupported);
        }
        (self.fname, self.fsites) = ((w.0, w.1), self.fsites + 1);
        None
    }
    pub(super) fn fdef_tok(&mut self, tok: lex::Tok, src: &Pool, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{Tok, OP_LP, OP_RP, W_QUOTED};
        match (self.fdef, tok) {
            (1, Tok::Word { start, end, flags, .. }) => {
                if let Some(e) = self.fn_name((start, end, flags), src) { return Ok(Some(e)); }
                self.fdef = 5;
            }
            (2 | 5, Tok::Op { kind: OP_LP, .. }) => self.fdef = 3,
            (3, Tok::Op { kind: OP_RP, .. }) => self.fdef = 4,
            (4 | 5, Tok::Newline(..)) => self.fdef = 4,
            (4 | 5, Tok::Word { start, end, flags, .. }) if flags & W_QUOTED == 0 && src.slice(start as usize, end as usize) == Some(b"{") => {
                self.fdef = 0;
                return self.fn_open(end, code);
            }
            _ => return Ok(Some(End::Unsupported)),
        }
        Ok(None)
    }
    // The body compiles from depth zero behind a jump; the definition statement runs DEF.
    fn fn_open(&mut self, body_start: u32, code: &mut Emitter) -> Result<Option<End>, Fail> {
        self.begin_stage(code)?;
        let (n, depth, name) = (self.count, self.depth, self.fname);
        if let Some(e) = self.push_frame(F_BODY)? { return Ok(Some(e)); }
        code.emit(DEF, &[name.0, name.1])?;
        let site = code.branch(JUMP, 0)?;
        let body_pc = code.pc()?;
        let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
        (o.n, o.slot, o.site, o.name) = (n, depth, Some(site), (body_start, body_pc));
        (self.depth, self.fdepth) = (0, self.fdepth + 1);
        Ok(None)
    }
    pub(super) fn fn_close(&mut self, body_end: u32, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if self.sc.is_some() || self.pipe.active || self.pipe.neg { return Ok(Some(End::Unsupported)); }
        let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
        if o.n == self.count { code.emit(STATUS, &[0])?; }
        code.emit(RETURN, &[FUNC])?;
        let (site, slot, (bs, body_pc)) = (o.site.take().ok_or(code::Fault::Invalid)?, o.slot, o.name);
        self.fn_spans.try_push((body_pc, bs, body_end))?;
        code.patch(site, code.pc()?)?;
        (self.depth, self.fdepth) = (slot, self.fdepth.saturating_sub(1));
        self.pop_frame().map(|_| None)
    }
    // `return` leaves its body through inline compounds only, never a stage or a subshell,
    // and `exit` stays out of bodies: both would cross the caller's stage. An `exit` leaves
    // the compounds up to its subshell, so none of them takes a redirect.
    pub(super) fn body_cmd_ok(&mut self, text: &[u8]) -> bool {
        if text == b"exit" {
            for (k, o) in self.frames.iter().zip(self.opens.iter_mut()).rev() {
                if *k == 0 { break; }
                o.esc |= 2;
            }
        }
        if self.fdepth == 0 || text != b"return" { return self.fdepth == 0 || text != b"exit"; }
        if self.capture || self.pipe.active { return false; }
        for (k, o) in self.frames.iter().zip(self.opens.iter_mut()).rev() {
            if *k == F_BODY { break; }
            if *k == 0 || o.pipe.active { return false; }
            o.esc |= 1;
        }
        self.gjmp = true;
        true
    }
    // `break`/`continue` [n] over the lexical loops of the current body. Crossed frames are
    // inline compounds that are no later pipeline stage; a crossed compound marks itself.
    pub(super) fn loop_jump(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        let (cont, want) = (self.lj == 2, self.ln.max(1));
        self.lj = 0;
        let (mut lv, mut pops, mut found) = (0, 0u32, None);
        for idx in (0..self.frames.len()).rev() {
            let k = *self.frames.get(idx).ok_or(code::Fault::Invalid)?;
            if k == 5 {
                lv += 1;
                found = Some((idx, pops));
                if lv == want { break; }
            }
            if !matches!(k, 1..=3 | 5..=12) || self.opens.get(idx).is_none_or(|o| o.pipe.active) { found = None; break; }
            pops += u32::from(k >= 5);
        }
        if found.is_none() && self.trap_depth > 0 {
            code.emit(STATUS, &[0])?;
            (self.count, self.stmt) = (self.count + 1, true);
            return Ok(None);
        }
        let Some((idx, pops)) = found.filter(|_| lv == want || !self.capture) else { return Ok(Some(End::Unsupported)) };
        let o = self.opens.get(idx).ok_or(code::Fault::Invalid)?;
        let slots = if cont { o.bd } else { o.slot };
        if slots > 0xFFFF || self.jumps.len() >= lex::SCAN_STEP || self.count >= syntax::TOP_STMT_CAP as u32 { return Ok(Some(End::Unsupported)); }
        for o in self.opens.get_mut(idx + 1..).unwrap_or_default() { o.esc |= 1; }
        (self.count, self.stmt) = (self.count + 1, true);
        let site = code.branch(BRK, slots | pops << 16 | (u32::from(self.ln > 0) << 30) | (u32::from(cont) << 31))?;
        self.jumps.try_push((idx, cont, site))?;
        Ok(None)
    }
    // Patches the pending jumps of the closing loop: continues at its save, breaks at its pop.
    pub(super) fn land(&mut self, cont: bool, code: &mut Emitter) -> Result<(), Fail> {
        let (idx, pc) = (self.opens.len().wrapping_sub(1), code.pc()?);
        let mut k = 0;
        while let Some(&(i, c, _)) = self.jumps.get(k) {
            if i == idx && c == cont { code.patch(self.jumps.swap_remove(k).2, pc)?; } else { k += 1; }
        }
        Ok(())
    }
}

// A redirected compound: its body ends with a restore and a skip; the entry evaluates the
// redirects, saves them and jumps to the body. The pipeline entry jump lands on the entry.
impl Front {
    // Not after a definition, a condition, a compound with an escaping jump or a later stage.
    pub(super) fn cred_bad(&self) -> bool { self.closed && (!self.cok || self.pipe.active) }
    pub(super) fn cred_open(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        code.emit(MARK, &[code::M_RREST])?;
        self.cskip = Some(code.branch(JUMP, 0)?);
        self.cent = code.pc()?;
        Ok(code.emit(MARK, &[code::M_RENTRY])?)
    }
    pub(super) fn cred_close(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        code.emit(code::RSAVE, &[self.pipe.start])?;
        code.patch(self.cskip.take().ok_or(code::Fault::Invalid)?, code.pc()?)?;
        (self.pipe.start, self.has_redir, self.gjmp) = (self.cent, false, true);
        Ok(())
    }
}
