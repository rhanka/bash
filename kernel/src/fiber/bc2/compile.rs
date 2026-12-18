//! The initial lowering accepts literal argument lists for command polling.
//! Control-flow and expansion instructions are admitted by later slices.
use super::*;
use syntax::{SimpleCmd, Span, WordId};

#[allow(dead_code)]
fn simple(ast: &Ast, index: usize) -> Option<&SimpleCmd> {
    let id = ast.stmt_lists.get(ast.root.range())?.get(index)?;
    let stmt = ast.stmts.get(id.0 as usize)?;
    let [pipe] = ast.pipelines.get(stmt.pipelines.range())? else { return None };
    if stmt.background || stmt.deferred_error.is_some() || pipe.has_negation || pipe.timed {
        return None;
    }
    let [cmd] = ast.cmd_lists.get(pipe.commands.range())? else { return None };
    let Command::Simple(simple) = ast.commands.get(cmd.0 as usize)? else { return None };
    (simple.assigns.is_empty() && simple.redirs.is_empty()).then_some(simple)
}

#[allow(dead_code)]
fn literal(ast: &Ast, id: WordId) -> Option<(u8, Span)> {
    let word = ast.words.get(id.0 as usize)?;
    let [part] = ast.parts.get(word.parts.range())? else { return None };
    match part {
        WordPart::Literal(span) => Some((LIT, *span)),
        WordPart::SingleQuoted(span) => Some((code::QUOTED, *span)),
        _ => None,
    }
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
                            End::Unexpected(l, c, s, e) => {
                                let raw = self.vm.bc.source.get(s as usize..e as usize).unwrap_or(b"?");
                                let mut buf = [0u8; 8]; let len = raw.len().min(buf.len());
                                for (d, &b) in buf.iter_mut().zip(raw.iter()) { *d = b; }
                                self.bc_syntax(l, c, &[b"syntax error near unexpected token `", buf.get(..len).unwrap_or(b"?"), b"'"])
                            }
                        }));
                    }
                    if m.front.stage == 3 { m.checking = Some(Check::begin(m.writing.take().ok_or(code::Fault::Invalid)?, ROOT, m.source.len())?); }
                } else {
                    match m.front.lex.step(&m.source) {
                        Ok(tok) => m.front.pending = tok,
                        Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
                        Err(lex::LexErr::Syntax { line, col, msg }) => return Ok(Some(self.bc_syntax(line, col, &[msg]))),
                    }
                },
                _ => return Err(code::Fault::Invalid.into()),
            }
        }
        Ok(None)
    }
}

#[allow(dead_code)]
const EOF_MSGS: [&[u8]; 8] = [
    b"Expected RPAREN, got EOF", b"Expected RBRACE, got EOF", b"Expected THEN, got EOF", b"syntax error near unexpected token `fi'",
    b"Expected DO, got EOF", b"syntax error near unexpected token `done'", b"Expected ESAC, got EOF", b"Expected DBRACK_END, got EOF",
];
#[allow(dead_code)]
pub(super) enum End { Unsupported, Syntax(u32, u32, &'static [u8]), Unexpected(u32, u32, u32, u32) }
#[allow(dead_code)]
pub(super) struct Front {
    pub(super) stage: u8, at: usize, pub(super) units: u64, pub(super) blank: bool, pub(super) ascii: bool, pub(super) has_nl: bool,
    line_start: bool, norm_q: u8, norm_esc: bool, norm_cmt: bool, norm_sp: bool, pub(super) norm: KBytes,
    pub(super) lex: lex::Lex, pub(super) pending: Option<lex::Tok>,
    frames: KVec<u8>, word: usize, had_cmd: bool, echo_cmd: bool, unsupported: bool, redir: bool,
}
#[allow(dead_code)]
impl Front {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            stage: 0, at: 0, units: 0, blank: true, ascii: true, has_nl: false, line_start: true, norm_q: 0,
            norm_esc: false, norm_cmt: false, norm_sp: true, norm: KBytes::new_in(live), lex: lex::Lex::new(live),
            pending: None, frames: KVec::new_in(live), word: 0, had_cmd: false, echo_cmd: false, unsupported: false, redir: false,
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
                (self.line_start, self.norm_sp) = (false, true);
            }
            let Some(&b) = chunk.get(i) else { break; };
            self.norm.try_push(b)?; i += 1;
            if b == b'\n' { (self.line_start, self.norm_cmt, self.norm_esc, self.norm_sp) = (true, false, false, true); }
            else if self.norm_cmt { continue; }
            else if self.norm_esc { (self.norm_esc, self.norm_sp) = (false, false); }
            else {
                match (self.norm_q, b) {
                    (b'\'', b'\'') | (b'"', b'"') => self.norm_q = 0, (b'\'', _) => {}
                    (_, b'\\') => self.norm_esc = true, (0, b'\'' | b'"') => self.norm_q = b,
                    (0, b'#') if self.norm_sp => self.norm_cmt = true, _ => {}
                }
                self.norm_sp = matches!(b, b'\t'..=b'\r' | b' ');
            }
        }
        self.units += syntax::utf16_len(self.norm.get(before..).unwrap_or(b""));
        Ok(self.at == src.len())
    }
    fn push_frame(&mut self, k: u8, l: u32, c: u32) -> Result<Option<End>, Fail> {
        if self.frames.len() >= syntax::DEPTH_CAP as usize { return Ok(Some(End::Syntax(l, c, b"Maximum parser nesting depth exceeded (200)"))); }
        self.frames.try_push(k)?; Ok(None)
    }
    fn flush_cmd(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        if !self.unsupported && self.word > 0 { code.emit(INVOKE, &[0, u32::try_from(self.word).map_err(|_| Fail::Arguments)?])?; }
        (self.word, self.echo_cmd) = (0, false); Ok(())
    }
    pub(super) fn step_tok(&mut self, tok: lex::Tok, src: &[u8], shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{Tok, OP_BIN, OP_DSEMI, OP_LP, OP_REDIR, OP_RP, OP_SEMI, W_DASH, W_EQ, W_QUOTED, W_SPECIAL};
        match tok {
            Tok::Eof(l, c) => {
                if self.redir { return Ok(Some(End::Syntax(l, c, b"Expected redirection target"))); }
                if let Some(&top) = self.frames.last() { return Ok(Some(End::Syntax(l, c, EOF_MSGS.get(top as usize).copied().unwrap_or(b"syntax error")))); }
                if self.unsupported { return Ok(Some(End::Unsupported)); }
                self.flush_cmd(code)?; code.emit(RETURN, &[EXIT])?; self.stage = 3;
            }
            Tok::Newline => {
                if self.redir { return Ok(Some(End::Syntax(self.lex.line, self.lex.col, b"Expected redirection target"))); }
                self.flush_cmd(code)?; self.had_cmd = false;
            }
            Tok::Op { kind, start, end, line, col } => {
                if self.redir { return Ok(Some(End::Syntax(line, col, b"Expected redirection target"))); }
                match kind {
                    OP_SEMI if self.had_cmd => { self.flush_cmd(code)?; self.had_cmd = false; }
                    OP_DSEMI if self.frames.last() == Some(&6) => (self.unsupported, self.word, self.had_cmd) = (true, 0, false),
                    OP_BIN if self.had_cmd => (self.unsupported, self.word, self.had_cmd) = (true, 0, false),
                    OP_LP if self.frames.last() == Some(&6) => self.unsupported = true,
                    OP_LP if !self.had_cmd || (self.word == 1 && src.get(end as usize) == Some(&b')')) => {
                        if let Some(e) = self.push_frame(0, line, col)? { return Ok(Some(e)); }
                        (self.unsupported, self.word, self.had_cmd) = (true, 0, false);
                    }
                    OP_RP if self.frames.last() == Some(&0) => { self.frames.pop(); (self.unsupported, self.word, self.had_cmd) = (true, 0, true); }
                    OP_RP => (self.unsupported, self.word, self.had_cmd) = (true, 0, false),
                    OP_REDIR => (self.unsupported, self.redir) = (true, true),
                    _ => return Ok(Some(End::Unexpected(line, col, start, end))),
                }
            }
            Tok::Word { start, end, flags, line, col } => {
                if self.redir { (self.redir, self.had_cmd) = (false, true); return Ok(None); }
                let text = src.get(start as usize..end as usize).ok_or(code::Fault::Invalid)?;
                if !self.had_cmd && flags & W_QUOTED == 0 && text.len() <= 8 {
                    let top = self.frames.last().copied();
                    match text {
                        b"if" | b"while" | b"until" | b"for" | b"case" | b"{" | b"[[" => {
                            let k = match text[0] { b'i' => 2, b'c' => 6, b'{' => 1, b'[' => 7, _ => 4 };
                            if let Some(e) = self.push_frame(k, line, col)? { return Ok(Some(e)); }
                            self.unsupported = true; return Ok(None);
                        }
                        b"then" if top == Some(2) => { if let Some(s) = self.frames.last_mut() { *s = 3; } return Ok(None); }
                        b"elif" if top == Some(3) => { if let Some(s) = self.frames.last_mut() { *s = 2; } return Ok(None); }
                        b"else" if top == Some(3) => return Ok(None),
                        b"do" if top == Some(4) => { if let Some(s) = self.frames.last_mut() { *s = 5; } return Ok(None); }
                        b"fi" | b"done" | b"esac" | b"}" if top == Some(match text[0] { b'f' => 3, b'd' => 5, b'e' => 6, _ => 1 }) => { self.frames.pop(); self.had_cmd = true; return Ok(None); }
                        b"!" | b"time" | b"function" | b"coproc" | b"}" => { self.unsupported = true; return Ok(None); }
                        b"then" | b"elif" | b"else" | b"fi" | b"do" | b"done" | b"esac" => return Ok(Some(End::Unexpected(line, col, start, end))),
                        _ => {}
                    }
                }
                if self.frames.last() == Some(&7) && flags & W_QUOTED == 0 && text == b"]]" { self.frames.pop(); self.had_cmd = true; return Ok(None); }
                self.had_cmd = true;
                if !self.unsupported {
                    if flags & W_SPECIAL != 0 || (self.word == 0 && flags & W_EQ != 0) { self.unsupported = true; }
                    else if self.word == 0 {
                        self.echo_cmd = text == b"echo" && !shell.is_custom(text);
                        if !matches!(text, b"echo" | b"cat") && !shell.is_custom(text) { self.unsupported = true; }
                    } else if self.word == 1 && self.echo_cmd && flags & W_DASH != 0 { self.unsupported = true; }
                }
                if !self.unsupported {
                    code.emit(if flags & W_QUOTED != 0 { code::QUOTED } else { LIT }, &[start, end])?;
                    code.emit(END_WORD, &[])?;
                    self.word = self.word.checked_add(1).ok_or(Fail::Arguments)?;
                }
            }
        }
        Ok(None)
    }
}
