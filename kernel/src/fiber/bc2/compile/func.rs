//! Function definitions and the lexical scope of `return`.
use super::*;
use code::{DEF, FUNC, RETURN};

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
                return self.fn_open(code);
            }
            _ => return Ok(Some(End::Unsupported)),
        }
        Ok(None)
    }
    // The body compiles from depth zero behind a jump; the definition statement runs DEF.
    fn fn_open(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        self.begin_stage(code)?;
        let (n, depth, name) = (self.count, self.depth, self.fname);
        if let Some(e) = self.push_frame(F_BODY)? { return Ok(Some(e)); }
        code.emit(DEF, &[name.0, name.1])?;
        let site = code.branch(JUMP, 0)?;
        let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
        (o.n, o.slot, o.site) = (n, depth, Some(site));
        (self.depth, self.fdepth) = (0, self.fdepth + 1);
        Ok(None)
    }
    pub(super) fn fn_close(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if self.sc.is_some() || self.pipe.active || self.pipe.neg { return Ok(Some(End::Unsupported)); }
        let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
        if o.n == self.count { code.emit(STATUS, &[0])?; }
        code.emit(RETURN, &[FUNC])?;
        let (site, slot) = (o.site.take().ok_or(code::Fault::Invalid)?, o.slot);
        code.patch(site, code.pc()?)?;
        (self.depth, self.fdepth) = (slot, self.fdepth.saturating_sub(1));
        self.pop_frame().map(|_| None)
    }
    // `return` leaves its body through inline compounds only, never a stage or a subshell,
    // and `exit` stays out of bodies: both would cross the caller's stage.
    pub(super) fn body_cmd_ok(&mut self, text: &[u8]) -> bool {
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
}
