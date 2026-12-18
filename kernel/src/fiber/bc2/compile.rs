//! Incremental preflight, syntax verification and command, list and loop lowering.
use super::*;
use code::{Patch, ITER, JNZ, JUMP, JZ, MARK, M_FOR, M_IF, M_POP, M_SAVE, M_STMT, M_TOP, QUOTED, QVAR, SET, STATUS, VAR};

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

const EOF_MSGS: [&[u8]; 8] = [
    b"Expected RPAREN, got EOF", b"Expected RBRACE, got EOF", b"Expected THEN, got EOF", b"syntax error near unexpected token `fi'",
    b"Expected DO, got EOF", b"syntax error near unexpected token `done'", b"Expected ESAC, got EOF", b"Expected DBRACK_END, got EOF",
];
pub(super) enum End { Unsupported, Syntax(u32, u32, &'static [u8]), Unexpected(u32, u32, u32, u32) }
pub(super) struct Front {
    pub(super) stage: u8, at: usize, pub(super) units: u64, pub(super) blank: bool, pub(super) ascii: bool, pub(super) has_nl: bool,
    line_start: bool, norm_q: u8, norm_esc: bool, norm_cmt: bool, norm_sp: bool, pub(super) norm: KBytes,
    pub(super) lex: lex::Lex, pub(super) pending: Option<lex::Tok>,
    frames: KVec<u8>, word: usize, had_cmd: bool, echo_cmd: bool, unsupported: bool, redir: bool,
    opens: KVec<Open>, ends: KVec<Patch>, sc: Option<Patch>, scan: Option<Scan>,
    depth: u32, count: u32, asg: bool, closed: bool, fst: u8, stmt: bool,
}
// One open compound: pending false branch, end patch base, loop head and for header.
#[derive(Default)]
struct Open { site: Option<Patch>, base: usize, top: u32, n: u32, slot: u32, name: (u32, u32), els: bool, until: bool, is_for: bool }
// A word scan in progress: cursor, pending run, quote state and destination.
#[derive(Clone, Copy)]
struct Scan { at: usize, end: usize, run: usize, q: u8, dqe: bool, kind: u8, name: (u32, u32) }
const K_ARG: u8 = 0;
const K_ASG: u8 = 1;
const K_LIST: u8 = 2;

fn plain(name: &[u8]) -> bool {
    name.len() <= 128 && (syntax::identifier(name) || matches!(name, b"?" | b"#" | b"@" | b"*")
        || (!name.is_empty() && name.iter().all(u8::is_ascii_digit)))
}

// Name offsets after the dollar sign and the bytes consumed, for plain parameters only.
fn param(rest: &[u8]) -> Option<(usize, usize, usize)> {
    let first = *rest.first()?;
    if first == b'{' {
        let close = rest.iter().take(130).position(|&c| c == b'}')?;
        return plain(rest.get(1..close)?).then_some((1, close, close + 1));
    }
    let n = if syntax::ident_start(first) { rest.iter().take(129).take_while(|&&c| syntax::ident_byte(c)).count() } else { 1 };
    plain(rest.get(..n)?).then_some((0, n, n))
}
impl Front {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            stage: 0, at: 0, units: 0, blank: true, ascii: true, has_nl: false, line_start: true, norm_q: 0,
            norm_esc: false, norm_cmt: false, norm_sp: true, norm: KBytes::new_in(live), lex: lex::Lex::new(live),
            pending: None, frames: KVec::new_in(live), word: 0, had_cmd: false, echo_cmd: false, unsupported: false, redir: false,
            opens: KVec::new_in(live), ends: KVec::new_in(live), sc: None, scan: None, depth: 0, count: 0, asg: false, closed: false, fst: 0, stmt: false,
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
        self.frames.try_push(k)?; self.opens.try_push(Open::default())?; Ok(None)
    }
    fn pop_frame(&mut self) -> Result<Open, Fail> {
        self.frames.pop();
        self.count += 1;
        (self.closed, self.had_cmd, self.stmt) = (true, true, true);
        Ok(self.opens.pop().ok_or(code::Fault::Invalid)?)
    }
    fn flush_cmd(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        if self.word > 0 || self.asg {
            (self.count, self.stmt) = (self.count + 1, true);
            if !self.unsupported {
                if self.word > 0 { code.emit(INVOKE, &[self.depth, u32::try_from(self.word).map_err(|_| Fail::Arguments)?])?; }
                else { code.emit(STATUS, &[0])?; }
                if let Some(site) = self.sc.take() { code.patch(site, code.pc()?)?; }
            }
        }
        (self.word, self.echo_cmd, self.asg) = (0, false, false); Ok(())
    }
    fn end_stmt(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        self.flush_cmd(code)?;
        if self.stmt && self.frames.is_empty() && !self.unsupported { code.emit(MARK, &[M_STMT])?; }
        self.stmt &= !self.frames.is_empty();
        Ok(())
    }
    fn fin(&mut self, kind: u8, name: (u32, u32), code: &mut Emitter) -> Result<(), Fail> {
        if self.unsupported { if kind == K_ARG { self.word += 1; } return Ok(()); }
        code.emit(END_WORD, &[])?;
        match kind {
            K_ASG => code.emit(SET, &[name.0, name.1])?,
            K_LIST => self.depth = self.depth.checked_add(1).ok_or(Fail::Arguments)?,
            _ => self.word = self.word.checked_add(1).ok_or(Fail::Arguments)?,
        }
        Ok(())
    }
    // Plain and single-quoted words emit one span. Others scan one block per poll.
    fn word(&mut self, tok: lex::Tok, w: (u32, u32, u8), kind: u8, name: (u32, u32), src: &[u8], code: &mut Emitter) -> Result<(), Fail> {
        use lex::{W_QUOTED, W_SPECIAL, W_VAR};
        let (start, end, flags) = w;
        if self.unsupported { return self.fin(kind, name, code); }
        if flags & W_SPECIAL == 0 {
            if start < end || kind != K_ASG { code.emit(if flags & W_QUOTED != 0 { QUOTED } else { LIT }, &[start, end])?; }
            return self.fin(kind, name, code);
        }
        if flags & W_VAR != 0 && kind != K_ASG { code.emit(LIT, &[start, start])?; }
        self.scan = Some(Scan { at: start as usize, end: end as usize, run: start as usize, q: 0, dqe: false, kind, name });
        if !self.scan_word(src, code)? { self.pending = Some(tok); }
        Ok(())
    }
    // Splits a word into literal, quoted and parameter pieces. Returns true at its end.
    fn scan_word(&mut self, src: &[u8], code: &mut Emitter) -> Result<bool, Fail> {
        let mut s = self.scan.take().ok_or(code::Fault::Invalid)?;
        let emit = |code: &mut Emitter, op: u8, a: usize, b: usize| code.emit(op, &[a as u32, b as u32]);
        let mut rem = lex::SCAN_STEP;
        while rem > 0 && s.at < s.end {
            rem -= 1;
            let b = *src.get(s.at).ok_or(code::Fault::Invalid)?;
            let quoted = s.q == 1;
            if s.q == 2 {
                if b == b'\'' { emit(code, QUOTED, s.run, s.at)?; (s.q, s.run) = (0, s.at + 1); }
                s.at += 1;
                continue;
            }
            if !matches!(b, b'"' | b'\\' | b'$' | b'`') && (quoted || !matches!(b, b'\'' | b'*' | b'?' | b'[' | b'~' | b'{' | b'}')) {
                s.at += 1;
                continue;
            }
            if s.run < s.at { emit(code, if quoted { QUOTED } else { LIT }, s.run, s.at)?; s.dqe |= quoted; }
            let rest = src.get(s.at + 1..s.end).unwrap_or(b"");
            let mut len = 1;
            match (b, rest.first().copied()) {
                (b'\'', _) => s.q = 2,
                (b'"', _) => {
                    if quoted && !s.dqe { emit(code, QUOTED, s.at, s.at)?; }
                    (s.q, s.dqe) = (s.q ^ 1, false);
                }
                (b'\\', Some(b'\n')) => len = 2,
                (b'\\', Some(c)) if !quoted || matches!(c, b'$' | b'`' | b'"' | b'\\') => {
                    let w = match c { 0xF0.. => 4, 0xE0.. => 3, 0xC0.. => 2, _ => 1 }.min(rest.len());
                    emit(code, QUOTED, s.at + 1, s.at + 1 + w)?;
                    (s.dqe, len) = (s.dqe | quoted, 1 + w);
                }
                (b'\\', Some(_)) => { s.run = s.at; s.at += 1; continue; }
                (b'$', _) => match param(rest) {
                    Some((a, e, used)) if !matches!(rest.get(a..e), Some(b"@" | b"*")) || (quoted && (s.kind != K_ASG || rest.get(a..e) == Some(b"*"))) => {
                        emit(code, if quoted || s.kind == K_ASG { QVAR } else { VAR }, s.at + 1 + a, s.at + 1 + e)?;
                        (s.dqe, len) = (s.dqe | quoted, 1 + used);
                    }
                    _ if quoted && rest.first() == Some(&b'"') => { s.run = s.at; s.at += 1; continue; }
                    _ => self.unsupported = true,
                },
                _ => self.unsupported = true,
            }
            if self.unsupported { return self.fin(s.kind, s.name, code).map(|_| true); }
            s.at += len;
            s.run = s.at;
        }
        if s.at < s.end { self.scan = Some(s); return Ok(false); }
        if s.run < s.at { emit(code, LIT, s.run, s.at)?; }
        self.fin(s.kind, s.name, code).map(|_| true)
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
        let op = match text { b"if" => M_IF, b"while" => 1, b"until" => 2, b"for" => M_FOR, b"case" => 6, b"{" => 7, b"[[" => 8, _ => 9 };
        let closing = matches!(text, b"then" | b"elif" | b"else" | b"fi" | b"do" | b"done" | b"esac");
        if op == 9 && !closing && !matches!(text, b"!" | b"time" | b"function" | b"coproc" | b"}") { return Ok(None); }
        self.unsupported |= self.sc.is_some();
        let live = !self.unsupported;
        let (count, depth) = (self.count, self.depth);
        let unexpected = Ok(Some(Some(End::Unexpected(line, col, start, end))));
        if op < 9 {
            let k = [2, 4, 4, 4, 0, 0, 6, 1, 7][op as usize];
            if let Some(e) = self.push_frame(k, line, col)? { return Ok(Some(Some(e))); }
            self.unsupported |= op > M_FOR;
            self.fst = if op == M_FOR { 1 } else { 0 };
            let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
            (o.n, o.slot, o.until, o.is_for, o.base) = (count, depth, op == 2, op == M_FOR, self.ends.len());
            if live && op <= M_FOR {
                code.emit(MARK, &[op])?;
                o.top = code.pc()?;
                if k == 4 && op != M_FOR { code.emit(MARK, &[M_TOP])?; }
            }
            return Ok(Some(None));
        }
        let Some(o) = self.opens.last_mut() else { return if closing { unexpected } else { Ok(None) } };
        let next = match (text, top) {
            (b"then", Some(2)) => {
                if count == o.n { self.unsupported = true; }
                if !self.unsupported { o.site = Some(code.branch(JNZ, 0)?); }
                3
            }
            (b"elif" | b"else", Some(3)) => {
                if o.els { return Ok(Some(Some(End::Syntax(line, col, if text == b"else" { b"Expected FI, got ELSE" } else { b"Expected FI, got ELIF" })))); }
                if count == o.n { return unexpected; }
                if live {
                    self.ends.try_push(code.branch(JUMP, 0)?)?;
                    if let Some(site) = o.site.take() { code.patch(site, code.pc()?)?; }
                }
                o.els = text == b"else";
                if o.els { 3 } else { 2 }
            }
            (b"fi", Some(3)) | (b"done", Some(5)) => {
                if count == o.n { return unexpected; }
                let base = o.base;
                if live && text == b"fi" && !o.els {
                    self.ends.try_push(code.branch(JUMP, 0)?)?;
                    if let Some(site) = o.site.take() { code.patch(site, code.pc()?)?; }
                    code.emit(STATUS, &[0])?;
                } else if live && text == b"done" {
                    code.emit(MARK, &[M_SAVE])?;
                    code.emit(JUMP, &[o.top])?;
                    if let Some(site) = o.site.take() { code.patch(site, code.pc()?)?; }
                    code.emit(MARK, &[M_POP])?;
                    self.depth = o.slot;
                }
                if live { self.close_ends(base, code)?; }
                self.pop_frame()?;
                return Ok(Some(None));
            }
            (b"do", Some(4)) => {
                if o.is_for {
                    self.unsupported |= self.fst != 4 || depth == o.slot;
                    self.fst = 0;
                    if !self.unsupported {
                        o.top = code.pc()?;
                        o.site = Some(code.branch(ITER, o.slot)?);
                        code.emit(SET, &[o.name.0, o.name.1])?;
                    }
                } else {
                    if count == o.n { self.unsupported = true; }
                    if !self.unsupported { o.site = Some(code.branch(if o.until { JZ } else { JNZ }, 0)?); }
                }
                5
            }
            (b"esac", Some(6)) | (b"}", Some(1)) => { self.pop_frame()?; return Ok(Some(None)); }
            (b"!" | b"time" | b"function" | b"coproc" | b"}", _) => { self.unsupported = true; return Ok(Some(None)); }
            _ if closing => return unexpected,
            _ => return Ok(None),
        };
        o.n = self.count;
        if let Some(k) = self.frames.last_mut() { *k = next; }
        Ok(Some(None))
    }
    pub(super) fn step_tok(&mut self, tok: lex::Tok, src: &[u8], shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{Tok, OP_BIN, OP_DSEMI, OP_LP, OP_REDIR, OP_RP, OP_SEMI, W_DASH, W_EQ, W_QUOTED, W_SPECIAL};
        if self.scan.is_some() {
            if !self.scan_word(src, code)? { self.pending = Some(tok); }
            return Ok(None);
        }
        let header = matches!(self.fst, 1..=3);
        match tok {
            Tok::Eof(l, c) => {
                if self.redir { return Ok(Some(End::Syntax(l, c, b"Expected redirection target"))); }
                if let Some(&top) = self.frames.last() {
                    let body = self.word > 0 || self.asg || self.opens.last().is_some_and(|o| o.n != self.count);
                    return Ok(Some(End::Syntax(l, c, match top {
                        3 if body => b"Expected FI, got EOF",
                        5 if body => b"Expected DONE, got EOF",
                        4 if self.fst == 1 => b"Expected NAME, got EOF",
                        _ => EOF_MSGS.get(top as usize).copied().unwrap_or(b"syntax error"),
                    })));
                }
                self.end_stmt(code)?;
                if self.unsupported || self.sc.is_some() { return Ok(Some(End::Unsupported)); }
                code.emit(RETURN, &[EXIT])?; self.stage = 3;
            }
            Tok::Newline | Tok::Op { kind: OP_SEMI, .. } if header => {
                if self.fst == 3 { self.fst = 4; } else { self.unsupported = true; }
            }
            Tok::Newline => {
                if self.redir { return Ok(Some(End::Syntax(self.lex.line, self.lex.col, b"Expected redirection target"))); }
                self.end_stmt(code)?; (self.had_cmd, self.closed) = (false, false);
            }
            Tok::Op { kind, start, end, line, col } => {
                if self.redir { return Ok(Some(End::Syntax(line, col, b"Expected redirection target"))); }
                self.closed = false;
                let and = src.get(start as usize..end as usize) == Some(b"&&");
                match kind {
                    _ if header => self.unsupported = true,
                    OP_SEMI if self.had_cmd => { self.end_stmt(code)?; self.had_cmd = false; }
                    OP_DSEMI if self.frames.last() == Some(&6) => (self.unsupported, self.word, self.had_cmd) = (true, 0, false),
                    OP_BIN if self.had_cmd && (and || src.get(start as usize..end as usize) == Some(b"||")) => {
                        self.flush_cmd(code)?;
                        if !self.unsupported { self.sc = Some(code.branch(if and { JNZ } else { JZ }, 0)?); }
                        self.had_cmd = false;
                    }
                    OP_BIN if self.had_cmd => (self.unsupported, self.word, self.had_cmd) = (true, 0, false),
                    OP_LP if self.frames.last() == Some(&6) => self.unsupported = true,
                    OP_LP if !self.had_cmd || (self.word == 1 && src.get(end as usize) == Some(&b')')) => {
                        if let Some(e) = self.push_frame(0, line, col)? { return Ok(Some(e)); }
                        (self.unsupported, self.word, self.had_cmd) = (true, 0, false);
                    }
                    OP_RP if self.frames.last() == Some(&0) => { self.pop_frame()?; (self.unsupported, self.word) = (true, 0); }
                    OP_RP => (self.unsupported, self.word, self.had_cmd) = (true, 0, false),
                    OP_REDIR => (self.unsupported, self.redir) = (true, true),
                    _ => return Ok(Some(End::Unexpected(line, col, start, end))),
                }
            }
            Tok::Word { start, end, flags, line, col } => {
                if self.redir { (self.redir, self.had_cmd) = (false, true); return Ok(None); }
                let text = src.get(start as usize..end as usize).ok_or(code::Fault::Invalid)?;
                let bare = flags & (W_QUOTED | W_SPECIAL | W_EQ) == 0;
                match self.fst {
                    1 => { self.unsupported |= !bare || !syntax::identifier(text); self.fst = 2; self.opens.last_mut().ok_or(code::Fault::Invalid)?.name = (start, end); return Ok(None); }
                    2 => { self.unsupported |= !bare || text != b"in"; self.fst = 3; return Ok(None); }
                    3 => { self.word(tok, (start, end, flags), K_LIST, (0, 0), src, code)?; return Ok(None); }
                    _ => {}
                }
                if self.closed { self.unsupported = true; }
                if !self.had_cmd && flags & W_QUOTED == 0 && text.len() <= 8 {
                    if let Some(end) = self.keyword(text, (start, end, line, col), code)? { return Ok(end); }
                }
                if self.frames.last() == Some(&7) && flags & W_QUOTED == 0 && text == b"]]" { self.pop_frame()?; return Ok(None); }
                self.had_cmd = true;
                if self.word == 0 && flags & (W_EQ | W_QUOTED) == W_EQ {
                    let eq = start + text.iter().position(|&b| b == b'=').ok_or(code::Fault::Invalid)? as u32;
                    if !self.unsupported { code.emit(QUOTED, &[eq + 1, eq + 1])?; }
                    self.asg = true;
                    return self.word(tok, (eq + 1, end, flags), K_ASG, (start, eq), src, code).map(|_| None);
                }
                if self.word == 0 {
                    self.echo_cmd = text == b"echo" && !shell.is_custom(text);
                    if self.asg || flags & W_SPECIAL != 0 || !(matches!(text, b"echo" | b"cat" | b"true" | b"false") || shell.is_custom(text)) { self.unsupported = true; }
                } else if self.word == 1 && self.echo_cmd && flags & W_DASH != 0 { self.unsupported = true; }
                self.word(tok, (start, end, flags), K_ARG, (0, 0), src, code)?;
            }
        }
        Ok(None)
    }
}
