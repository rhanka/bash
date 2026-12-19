//! `case` lowering and the remaining `for` forms: implicit `$@` lists and C-style headers.
use super::*;
use code::{M_ARM, M_BODY, M_CASE, M_CFOR, M_EMPTY, M_RAN, T_CASE, T_CINIT, T_DROP};

pub(super) const ESAC_EOF: &[u8] = b"Expected ESAC, got EOF";

// Case frames: 6 subject, 7 `in`, 8 item start, 9 after `(`, 10 after a pattern, 11 after `|`, 12 body.
// The subject stays one value deep until the drop at `esac`; each item tests patterns in order.
impl Front {
    fn set_frame(&mut self, k: u8) {
        if let Some(t) = self.frames.last_mut() { *t = k; }
    }
    pub(super) fn case_open(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        // A pattern's `)` would close a substitution body.
        if self.capture { return Ok(Some(End::Unsupported)); }
        self.begin_stage(code)?;
        let (depth, base) = (self.depth, self.ends.len());
        if let Some(e) = self.push_frame(6)? { return Ok(Some(e)); }
        let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
        (o.slot, o.base) = (depth, base);
        code.emit(MARK, &[M_CASE])?;
        Ok(None)
    }
    pub(super) fn case_tok(&mut self, k: u8, tok: lex::Tok, src: &mut Pool, shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{Tok, OP_BIN, OP_LP, OP_RP, W_ARITH, W_IO, W_QUOTED, W_SPECIAL};
        let unsup = Ok(Some(End::Unsupported));
        let (w, op) = match tok {
            Tok::Word { start, end, flags, .. } if flags & (W_ARITH | W_IO) == 0 => ((start, end, flags), 0),
            Tok::Op { kind: OP_BIN, start, end, .. } if src.slice(start as usize, end as usize) == Some(b"|") => ((0, 0, 0), OP_BIN),
            Tok::Op { kind: kind @ (OP_LP | OP_RP), .. } => ((0, 0, 0), kind),
            Tok::Newline(..) if matches!(k, 7 | 8) => return Ok(None),
            Tok::Eof(l, c) => return Ok(Some(match k {
                6 => End::Syntax(l, c, b"Expected WORD, got EOF"),
                7 => End::Syntax(l, c, b"Expected IN, got EOF"),
                8 => End::Syntax(l, c, ESAC_EOF),
                10 => End::Syntax(l, c, b"Expected RPAREN, got EOF"),
                _ => End::Unsupported,
            })),
            _ => return unsup,
        };
        let text = if op == 0 { src.slice(w.0 as usize, w.1 as usize).ok_or(code::Fault::Invalid)? } else { b"" };
        let bare = w.2 & (W_QUOTED | W_SPECIAL) == 0;
        match (k, op) {
            (6, 0) => {
                self.set_frame(7);
                self.word(tok, w, K_COND, (0, 0), src, shell, code)
            }
            (7, 0) if bare && text == b"in" && self.word == 1 => {
                (self.depth, self.word) = (self.depth.checked_add(1).ok_or(Fail::Arguments)?, 0);
                self.set_frame(8);
                Ok(None)
            }
            (8, 0) if bare && text == b"esac" => self.case_close(8, code),
            (8, OP_LP) => { self.set_frame(9); Ok(None) }
            (8 | 9 | 11, 0) => {
                // A failed item resumes at the next one.
                if k != 11 {
                    let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
                    if let Some(site) = o.site.take() { code.patch(site, code.pc()?)?; }
                }
                code.emit(MARK, &[M_PAT])?;
                self.set_frame(10);
                self.word(tok, w, K_PAT, (0, 0), src, shell, code)
            }
            (10, OP_BIN | OP_RP) => {
                let slot = self.opens.last().ok_or(code::Fault::Invalid)?.slot;
                code.emit(TEST, &[slot, 2 | T_CASE << 2])?;
                self.word = 0;
                // Pending pattern sites stay under one scan step, so each patch run is bounded.
                if self.cand.len() >= lex::SCAN_STEP { return unsup; }
                self.cand.try_push(code.branch(JZ, 0)?)?;
                if op == OP_BIN { self.set_frame(11); return Ok(None); }
                let miss = code.branch(JUMP, 0)?;
                let pc = code.pc()?;
                while let Some(p) = self.cand.pop() { code.patch(p, pc)?; }
                let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
                if let Some(f) = o.fall.take() { code.patch(f, pc)?; }
                (o.site, o.n) = (Some(miss), self.count);
                code.emit(MARK, &[M_BODY])?;
                self.set_frame(12);
                Ok(None)
            }
            _ => unsup,
        }
    }
    // A body end records whether a body ran: an empty one keeps a prior body status, else 0.
    fn body_end(&mut self, code: &mut Emitter) -> Result<bool, Fail> {
        if self.had_cmd {
            if self.end_stmt(code)?.is_some() { return Ok(false); }
        } else if self.sc.is_some() || self.pipe.active || self.pipe.neg { return Ok(false); }
        self.had_cmd = false;
        let n = self.opens.last().ok_or(code::Fault::Invalid)?.n;
        code.emit(MARK, &[if n == self.count { M_EMPTY } else { M_RAN }])?;
        Ok(true)
    }
    pub(super) fn case_term(&mut self, term: &[u8], code: &mut Emitter) -> Result<Option<End>, Fail> {
        if !self.body_end(code)? { return Ok(Some(End::Unsupported)); }
        match term {
            b";;" => self.ends.try_push(code.branch(JUMP, 0)?)?,
            b";&" => { let f = code.branch(JUMP, 0)?; self.opens.last_mut().ok_or(code::Fault::Invalid)?.fall = Some(f); }
            _ => code.emit(MARK, &[M_ARM])?,
        }
        self.set_frame(8);
        Ok(None)
    }
    pub(super) fn case_close(&mut self, k: u8, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if k == 12 && !self.body_end(code)? { return Ok(Some(End::Unsupported)); }
        let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
        let (site, fall, base, slot) = (o.site.take(), o.fall.take(), o.base, o.slot);
        let pc = code.pc()?;
        for p in [site, fall].into_iter().flatten() { code.patch(p, pc)?; }
        self.close_ends(base, code)?;
        code.emit(TEST, &[slot, 1 | T_DROP << 2])?;
        self.depth = slot;
        self.pop_frame()?;
        Ok(None)
    }
}

// For headers: 2 after the name, 3 list, 4 before `do`, 5 after a C-style header, 6 name and newline.
impl Front {
    // `for name` without `in`: a split word of an unquoted `@` span, which no other word emits.
    pub(super) fn for_args(&mut self, src: &mut Pool, code: &mut Emitter) -> Result<(), Fail> {
        src.extra.try_push(b'@')?;
        let end = u32::try_from(src.len()).map_err(|_| Fail::Arguments)?;
        code.emit(LIT, &[end, end])?;
        code.emit(VAR, &[end - 1, end])?;
        code.emit(END_WORD, &[])?;
        self.depth = self.depth.checked_add(1).ok_or(Fail::Arguments)?;
        Ok(())
    }
    pub(super) fn for_sep(&mut self, nl: bool, src: &mut Pool, code: &mut Emitter) -> Result<Option<End>, Fail> {
        self.fst = match (self.fst, nl) {
            (3 | 5, _) | (4, true) => 4,
            (2, false) => { self.for_args(src, code)?; 4 }
            (2 | 6, true) => 6,
            _ => return Ok(Some(End::Unsupported)),
        };
        Ok(None)
    }
    // `for ((init; cond; step))`: exactly three parts of one arithmetic token (at most one scan step).
    pub(super) fn cfor_head(&mut self, (start, end): (u32, u32), src: &mut Pool, code: &mut Emitter) -> Result<Option<End>, Fail> {
        let body = src.slice(start as usize + 2, end.saturating_sub(2) as usize).unwrap_or(b"");
        let (mut parts, mut at, mut n) = ([(0u32, 0u32); 3], start + 2, 0);
        for p in body.split(|&c| c == b';') {
            let Some(slot) = parts.get_mut(n) else { return Ok(Some(End::Unsupported)) };
            let lead = (p.len() - p.trim_ascii_start().len()) as u32;
            *slot = (at + lead, at + lead + p.trim_ascii().len() as u32);
            (at, n) = (at + p.len() as u32 + 1, n + 1);
        }
        if n != 3 { return Ok(Some(End::Unsupported)); }
        let [init, mut cond, step] = parts;
        // `((;;))` still needs a reachable exit: its condition becomes a literal 1.
        if init.0 == init.1 && cond.0 == cond.1 && step.0 == step.1 {
            src.extra.try_push(b'1')?;
            let at = u32::try_from(src.len()).map_err(|_| Fail::Arguments)?;
            cond = (at - 1, at);
        }
        code.emit(MARK, &[M_CFOR])?;
        self.cfor_part(init, T_CINIT, code)?;
        let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
        (o.top, o.cfor, o.name) = (code.pc()?, true, step);
        code.emit(MARK, &[M_TOP])?;
        self.cfor_part(cond, T_ARITH, code)?;
        code.emit(MARK, &[M_BODY])?;
        self.fst = 5;
        Ok(None)
    }
    // An arithmetic error in a part ends the loop with status 1 through the loop exit.
    pub(super) fn cfor_part(&mut self, (a, b): (u32, u32), op: u32, code: &mut Emitter) -> Result<(), Fail> {
        if a == b { return Ok(()); }
        code.emit(MARK, &[M_ARM])?;
        code.emit(QUOTED, &[a, b])?;
        code.emit(END_WORD, &[])?;
        code.emit(TEST, &[self.depth, 1 | op << 2])?;
        self.ends.try_push(code.branch(JNZ, 0)?)?;
        Ok(())
    }
}
