//! Incremental preflight, syntax verification and literal command lowering.
use super::*;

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
            self.charge_work(1)?;
            let m = &mut self.vm.bc;
            if let Some(check) = m.checking.as_mut() {
                if check.step(&[])? { m.chunk = Some(m.checking.take().ok_or(code::Fault::Invalid)?.finish()?); }
                continue;
            }
            match m.front.stage {
                0 => if m.front.step_scan(&m.source)? {
                    if m.front.blank { self.finish_early(0, Status::Completed, None, None); return Ok(Some(self.done_step())); }
                    let fast = self.raw_script || (m.front.ascii && !m.front.has_nl && m.source.first().is_some_and(|&b| !matches!(b, b'\t'..=b'\r' | b' ')));
                    let units = m.front.units;
                    if !fast { m.front.begin_norm(); } else if units > 1_000_000 { return Ok(Some(self.finish_prepare_err(1, units, None))); } else { m.front.stage = 2; }
                },
                1 => if m.front.step_norm(&m.source)? {
                    if m.front.norm_hd { return Ok(Some(self.unsupported())); }
                    m.source = core::mem::replace(&mut m.front.norm, KBytes::new_in(&self.live));
                    let units = m.front.units;
                    if units > 1_000_000 { return Ok(Some(self.finish_prepare_err(1, units, None))); }
                    m.front.stage = 2;
                },
                2 => if let Some(tok) = m.front.pending.take() {
                    let code = m.writing.as_mut().ok_or(code::Fault::Invalid)?;
                    if let Some(end) = m.front.step_tok(tok, &m.source, &self.shell, code)? {
                        return Ok(Some(match end {
                            End::Unsupported => self.unsupported(),
                            End::Syntax(l, c, msg) => self.bc_syntax(l, c, &[msg]),
                        }));
                    }
                    if m.front.stage == 3 { m.checking = Some(Check::begin(m.writing.take().ok_or(code::Fault::Invalid)?, ROOT, m.source.len())?); }
                } else {
                    match m.front.lex.step(&m.source) {
                        Ok(tok) => m.front.pending = tok,
                        Err(lex::LexErr::Unsupported) => return Ok(Some(self.unsupported())),
                        Err(lex::LexErr::Syntax { line, col, msg }) => return Ok(Some(self.bc_syntax(line, col, &[msg]))),
                    }
                },
                _ => return Err(code::Fault::Invalid.into()),
            }
        }
        Ok(None)
    }
}

pub(super) enum End { Unsupported, Syntax(u32, u32, &'static [u8]) }
pub(super) struct Front {
    pub(super) stage: u8, at: usize, pub(super) units: u64, pub(super) blank: bool, pub(super) ascii: bool, pub(super) has_nl: bool,
    line_start: bool, norm_q: u8, norm_esc: bool, norm_cmt: bool, norm_lt: bool, pub(super) norm_hd: bool, pub(super) norm: KBytes,
    pub(super) lex: lex::Lex, pub(super) pending: Option<lex::Tok>,
    word: usize, stmts: usize, had_cmd: bool, echo_cmd: bool, expect_eof: u8, err_l: u32, err_c: u32,
}
impl Front {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            stage: 0, at: 0, units: 0, blank: true, ascii: true, has_nl: false, line_start: true, norm_q: 0,
            norm_esc: false, norm_cmt: false, norm_lt: false, norm_hd: false, norm: KBytes::new_in(live), lex: lex::Lex::new(live),
            pending: None, word: 0, stmts: 0, had_cmd: false, echo_cmd: false, expect_eof: 0, err_l: 0, err_c: 0,
        }
    }
    pub(super) fn begin_norm(&mut self) { (self.stage, self.at, self.units) = (1, 0, 0); }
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
            if b == b'\n' { (self.line_start, self.norm_cmt, self.norm_esc, self.norm_lt) = (true, false, false, false); }
            else if self.norm_cmt { continue; }
            else if self.norm_esc { (self.norm_esc, self.norm_lt) = (false, false); }
            else if cmt_ok { (self.norm_cmt, self.norm_lt) = (true, false); }
            else {
                let was_lt = self.norm_lt;
                self.norm_lt = false;
                match (self.norm_q, b) {
                    (b'\'', b'\'') | (b'"', b'"') => self.norm_q = 0, (b'\'', _) => {}
                    (_, b'\\') => self.norm_esc = true, (0, b'\'' | b'"') => self.norm_q = b,
                    (0, b'<') if was_lt => { self.norm_hd = true; return Ok(true); }
                    (0, b'<') => self.norm_lt = true,
                    _ => {}
                }
            }
        }
        self.units += syntax::utf16_len(self.norm.get(before..).unwrap_or(b""));
        Ok(self.at == src.len())
    }
    fn flush_cmd(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        if self.word > 0 { code.emit(INVOKE, &[0, u32::try_from(self.word).map_err(|_| Fail::Arguments)?])?; }
        (self.word, self.echo_cmd) = (0, false); Ok(())
    }
    pub(super) fn step_tok(&mut self, tok: lex::Tok, src: &[u8], shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{Tok, OP_LP, OP_SEMI, W_DASH, W_EQ, W_QUOTED};
        if self.expect_eof != 0 {
            return Ok(match tok {
                Tok::Newline => None,
                Tok::Eof(l, c) => Some(match self.expect_eof {
                    1 => End::Syntax(l, c, b"Expected RPAREN, got EOF"),
                    2 => End::Syntax(l, c, b"Expected THEN, got EOF"),
                    _ => End::Syntax(self.err_l, self.err_c, b"syntax error near unexpected token `;'"),
                }),
                _ => Some(End::Unsupported),
            });
        }
        match tok {
            Tok::Eof(_, _) => { self.flush_cmd(code)?; code.emit(RETURN, &[EXIT])?; self.stage = 3; }
            Tok::Newline => { self.flush_cmd(code)?; self.had_cmd = false; }
            Tok::Op { kind, line, col } => match kind {
                OP_SEMI if self.had_cmd => { self.flush_cmd(code)?; self.had_cmd = false; }
                OP_SEMI | OP_LP if !self.had_cmd => {
                    if self.stmts >= syntax::TOP_STMT_CAP { return Ok(Some(End::Unsupported)); }
                    if kind == OP_SEMI { (self.expect_eof, self.err_l, self.err_c) = (3, line, col); }
                    else { self.expect_eof = 1; }
                }
                _ => return Ok(Some(End::Unsupported)),
            },
            Tok::Word { start, end, flags } => {
                let text = src.get(start as usize..end as usize).ok_or(code::Fault::Invalid)?;
                if !self.had_cmd && flags & W_QUOTED == 0 {
                    if text == b"if" {
                        if self.stmts >= syntax::TOP_STMT_CAP { return Ok(Some(End::Unsupported)); }
                        self.expect_eof = 2; return Ok(None);
                    }
                    if matches!(text, b"then" | b"elif" | b"else" | b"fi" | b"for" | b"while" | b"until" | b"do" | b"done" | b"case" | b"in" | b"esac" | b"function" | b"time" | b"coproc" | b"!") {
                        return Ok(Some(End::Unsupported));
                    }
                }
                if self.word == 0 {
                    if self.stmts >= syntax::TOP_STMT_CAP { return Ok(Some(End::Unsupported)); }
                    self.stmts += 1;
                    if flags & W_EQ != 0 { return Ok(Some(End::Unsupported)); }
                    self.echo_cmd = text == b"echo" && !shell.is_custom(text);
                    if !matches!(text, b"echo" | b"cat") && !shell.is_custom(text) { return Ok(Some(End::Unsupported)); }
                } else if self.word == 1 && self.echo_cmd && flags & W_DASH != 0 { return Ok(Some(End::Unsupported)); }
                self.had_cmd = true;
                code.emit(if flags & W_QUOTED != 0 { code::QUOTED } else { LIT }, &[start, end])?;
                code.emit(END_WORD, &[])?;
                self.word = self.word.checked_add(1).ok_or(Fail::Arguments)?;
            }
        }
        Ok(None)
    }
}
