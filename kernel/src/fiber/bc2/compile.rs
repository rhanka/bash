//! Incremental preflight, syntax verification and command, list and loop lowering.
use super::*;
use code::{Patch, CAPTURE, CHILD, ITER, JNZ, JUMP, JZ, MARK, M_COND, M_FOR, M_IF, M_PIPE, M_PIPE_END, M_POP, M_SAVE, M_STAGE_END, M_STMT, M_TOP, NOT, QUOTED, QVAR, SET, STAGE, STATUS, TEST, VAR};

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
                if check.step()? { m.chunk = Some(m.checking.take().ok_or(code::Fault::Invalid)?.finish()?); }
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
                    // A long inherited IFS would load its delimiters in one tick.
                    if m.front.stage == 3 && m.front.num && self.env.get(b"IFS").is_some_and(|e| e.value.len() > 256) { return Ok(Some(self.unsupported())); }
                    let m = &mut self.vm.bc;
                    if m.front.stage == 3 { m.checking = Some(Check::begin(m.writing.take().ok_or(code::Fault::Invalid)?, ROOT, m.source.len())?); }
                } else {
                    match m.front.lex.step(&m.source) {
                        Ok(tok) => m.front.pending = tok,
                        Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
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
    frames: KVec<u8>, word: usize, had_cmd: bool, unsupported: bool, expect_eof: u8, err: (u32, u32), stmts: usize,
    opens: KVec<Open>, ends: KVec<Patch>, sc: Option<Patch>, scan: Option<Scan>, pipe: PipeState,
    child: Option<KBox<Front>>, capture: bool, nest: u8, csite: Option<Patch>, cond: u8, depth: u32, count: u32, asg: bool, closed: bool, fst: u8, stmt: bool, pub(super) num: bool, ifs: bool,
}
// Pending pipeline entry jump, stage start, multi-stage flag and `!` negation.
#[derive(Default)]
struct PipeState { jump: Option<Patch>, start: u32, active: bool, neg: bool }
// One open compound: pending false branch, end patch base, loop head, for header and outer pipe.
#[derive(Default)]
struct Open { site: Option<Patch>, base: usize, top: u32, n: u32, slot: u32, name: (u32, u32), els: bool, until: bool, is_for: bool, pipe: PipeState }
// A word scan in progress: cursor, pending run, quote state and destination.
#[derive(Clone, Copy)]
struct Scan { at: usize, end: usize, run: usize, q: u8, dqe: bool, kind: u8, name: (u32, u32) }
const K_ARG: u8 = 0;
const K_ASG: u8 = 1;
const K_LIST: u8 = 2;
// Operands of `[[ a == b ]]`: neither splits nor globs. A pattern admits no unquoted name.
const K_COND: u8 = 3;
const K_PAT: u8 = 4;

// Line and pipeline status variables are not maintained by this engine yet.
fn plain(name: &[u8]) -> bool {
    name.len() <= 128 && !matches!(name, b"LINENO" | b"PIPESTATUS") && (syntax::identifier(name) || matches!(name, b"?" | b"#" | b"@" | b"*")
        || (!name.is_empty() && name.iter().all(u8::is_ascii_digit)))
}

// One addition or subtraction of a decimal literal or name, evaluated by the
// shared arithmetic, which reports value errors: the bytes after the dollar sign.
fn arith(rest: &[u8]) -> Option<usize> {
    let body = rest.strip_prefix(b"((")?;
    let close = body.iter().take(64).position(|&c| c == b')')?;
    let e = body.get(..close)?;
    let op = e.iter().position(|&c| c == b'+' || c == b'-')?;
    let ok = |t: &[u8]| {
        let t = t.trim_ascii();
        !t.is_empty() && (t.iter().all(u8::is_ascii_digit) || (plain(t) && syntax::identifier(t)))
    };
    (body.get(close..close + 2)? == b"))" && ok(e.get(..op)?) && ok(e.get(op + 1..)?)).then_some(close + 4)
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
            _ => inner,
        };
        return (plain(name) && (name.len() == inner.len() || !matches!(name, b"@" | b"*"))).then_some((1, close, close + 1));
    }
    let n = if syntax::ident_start(first) { rest.iter().take(129).take_while(|&&c| syntax::ident_byte(c)).count() } else { 1 };
    plain(rest.get(..n)?).then_some((0, n, n))
}
impl Front {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            stage: 0, at: 0, units: 0, blank: true, ascii: true, has_nl: false, line_start: true, norm_q: 0,
            norm_esc: false, norm_cmt: false, norm_lt: false, norm_hd: false, norm: KBytes::new_in(live), lex: lex::Lex::new(live),
            pending: None, frames: KVec::new_in(live), word: 0, had_cmd: false, unsupported: false, expect_eof: 0, err: (0, 0), stmts: 0,
            opens: KVec::new_in(live), ends: KVec::new_in(live), sc: None, scan: None, pipe: PipeState::default(), child: None, capture: false, nest: 0, csite: None, cond: 0, depth: 0, count: 0, asg: false, closed: false, fst: 0, stmt: false, num: false, ifs: false,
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
    fn begin_stage(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        if self.pipe.jump.is_none() {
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
    fn push_frame(&mut self, k: u8) -> Result<(), Fail> {
        self.unsupported |= self.frames.len() >= syntax::DEPTH_CAP as usize;
        self.frames.try_push(k)?;
        let pipe = core::mem::take(&mut self.pipe);
        Ok(self.opens.try_push(Open { pipe, ..Open::default() })?)
    }
    fn pop_frame(&mut self) -> Result<Open, Fail> {
        self.frames.pop();
        self.count += 1;
        (self.closed, self.had_cmd, self.stmt) = (true, true, true);
        let mut o = self.opens.pop().ok_or(code::Fault::Invalid)?;
        self.pipe = core::mem::take(&mut o.pipe);
        Ok(o)
    }
    fn flush_cmd(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        if self.word > 0 || self.asg {
            (self.count, self.stmt) = (self.count + 1, true);
            if self.word > 0 { code.emit(INVOKE, &[self.depth, u32::try_from(self.word).map_err(|_| Fail::Arguments)?])?; }
            else { code.emit(STATUS, &[code::ASSIGNED])?; }
        }
        (self.word, self.asg) = (0, false); Ok(())
    }
    fn end_pipe(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        self.flush_cmd(code)?;
        if self.pipe.active {
            if self.pipe.jump.is_none() { self.unsupported = true; return Ok(()); }
            self.finish_stage(false, code)?;
            code.emit(MARK, &[M_PIPE_END])?;
            self.pipe.active = false;
        } else if let Some(jump) = self.pipe.jump.take() {
            code.patch(jump, self.pipe.start)?;
        } else {
            self.unsupported |= self.pipe.neg;
            return Ok(());
        }
        if self.pipe.neg { code.emit(NOT, &[])?; self.pipe.neg = false; }
        if let Some(site) = self.sc.take() { code.patch(site, code.pc()?)?; }
        Ok(())
    }
    fn end_stmt(&mut self, code: &mut Emitter) -> Result<(), Fail> {
        self.end_pipe(code)?;
        if self.stmt && self.frames.is_empty() { code.emit(MARK, &[M_STMT])?; }
        self.stmt &= !self.frames.is_empty();
        Ok(())
    }
    fn fin(&mut self, kind: u8, name: (u32, u32), code: &mut Emitter) -> Result<(), Fail> {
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
        if flags & W_SPECIAL == 0 || (flags & W_QUOTED == 0 && src.get(start as usize..end as usize) == Some(b"[")) {
            if start < end || kind != K_ASG { code.emit(if flags & W_QUOTED != 0 { QUOTED } else { LIT }, &[start, end])?; }
            return self.fin(kind, name, code);
        }
        if flags & W_VAR != 0 && (kind == K_ARG || kind == K_LIST) { code.emit(LIT, &[start, start])?; }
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
            let split = !quoted && (s.kind == K_ARG || s.kind == K_LIST);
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
                // Unquoted expansions are limited to values that never glob nor hold separators.
                (b'$', Some(b'(')) => match arith(rest) {
                    // Value errors in a list or a condition are reported with another context.
                    Some(used) if s.kind <= K_ASG => {
                        self.num |= split;
                        emit(code, if split { VAR } else { QVAR }, s.at + 1, s.at + 1 + used)?;
                        (s.dqe, len) = (s.dqe | quoted, 1 + used);
                    }
                    // A substitution body compiles inline, at most three levels deep, before its capture.
                    None if self.nest < 3 && rest.get(1) != Some(&b'(') && (quoted || matches!(s.kind, K_ASG | K_COND)) => {
                        emit(code, QUOTED, s.at, s.at)?;
                        self.csite = Some(code.branch(CHILD, 0)?);
                        let live = self.frames.budget();
                        let mut c = KBox::try_new_in(Front::new(live), live).map_err(|(_, e)| e)?;
                        (c.capture, c.nest, c.stage, c.lex.at, s.dqe) = (true, self.nest + 1, 2, s.at + 2, s.dqe | quoted);
                        (self.child, self.scan) = (Some(c), Some(s));
                        return Ok(false);
                    }
                    _ => self.unsupported = true,
                },
                (b'$', _) => match param(rest) {
                    Some((a, e, used)) if match rest.get(a..e).unwrap_or(b"*") {
                        b"*" => false, b"@" => quoted && (s.kind == K_ARG || s.kind == K_LIST),
                        n => quoted || s.kind == K_ASG || s.kind == K_COND || matches!(n, b"?" | b"#"),
                    } => {
                        self.num |= split;
                        emit(code, if split { VAR } else { QVAR }, s.at + 1 + a, s.at + 1 + e)?;
                        (s.dqe, len) = (s.dqe | quoted, 1 + used);
                    }
                    _ if quoted && rest.first() == Some(&b'"') => { s.run = s.at; s.at += 1; continue; }
                    _ => self.unsupported = true,
                },
                _ => self.unsupported = true,
            }
            if self.unsupported { return Ok(true); }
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
    // Compound words at a command start. Returns None for an ordinary word.
    fn keyword(&mut self, text: &[u8], code: &mut Emitter) -> Result<Option<()>, Fail> {
        let top = self.frames.last().copied();
        let op = match text { b"if" => M_IF, b"while" => 1, b"until" => 2, b"for" => M_FOR, _ => 9 };
        if text == b"!" {
            self.unsupported |= self.pipe.active;
            self.pipe.neg = !self.pipe.neg;
            return Ok(Some(()));
        }
        if text == b"[[" {
            self.begin_stage(code)?;
            code.emit(MARK, &[M_COND])?;
            self.cond = 1;
            return Ok(Some(()));
        }
        if op == 9 && !matches!(text, b"then" | b"elif" | b"else" | b"fi" | b"do" | b"done") {
            self.unsupported |= RESERVED.contains(&text);
            return Ok(self.unsupported.then_some(()));
        }
        self.unsupported |= self.sc.is_some() || (op == 9 && (self.pipe.active || self.pipe.neg));
        let (count, depth) = (self.count, self.depth);
        if op < 9 {
            self.begin_stage(code)?;
            self.push_frame(if op == M_IF { 2 } else { 4 })?;
            self.fst = if op == M_FOR { 1 } else { 0 };
            let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
            (o.n, o.slot, o.until, o.is_for, o.base) = (count, depth, op == 2, op == M_FOR, self.ends.len());
            code.emit(MARK, &[op])?;
            o.top = code.pc()?;
            if op == 1 || op == 2 { code.emit(MARK, &[M_TOP])?; }
            return Ok(Some(()));
        }
        // Anything but a closing word with a non-empty part before it is left to the shipped parser.
        let Some(o) = self.opens.last_mut() else { self.unsupported = true; return Ok(Some(())) };
        let next = match (text, top) {
            (b"then", Some(2)) if count != o.n => { o.site = Some(code.branch(JNZ, 0)?); 3 }
            (b"elif" | b"else", Some(3)) if !o.els && count != o.n => {
                self.ends.try_push(code.branch(JUMP, 0)?)?;
                if let Some(site) = o.site.take() { code.patch(site, code.pc()?)?; }
                o.els = text == b"else";
                if o.els { 3 } else { 2 }
            }
            (b"fi", Some(3)) | (b"done", Some(5)) if count != o.n => {
                let base = o.base;
                if text == b"fi" && !o.els {
                    self.ends.try_push(code.branch(JUMP, 0)?)?;
                    if let Some(site) = o.site.take() { code.patch(site, code.pc()?)?; }
                    code.emit(STATUS, &[0])?;
                } else if text == b"done" {
                    code.emit(MARK, &[M_SAVE])?;
                    code.emit(JUMP, &[o.top])?;
                    if let Some(site) = o.site.take() { code.patch(site, code.pc()?)?; }
                    code.emit(MARK, &[M_POP])?;
                    self.depth = o.slot;
                }
                self.close_ends(base, code)?;
                self.pop_frame()?;
                return Ok(Some(()));
            }
            (b"do", Some(4)) if o.is_for && self.fst == 4 => {
                self.fst = 0;
                o.top = code.pc()?;
                o.site = Some(code.branch(ITER, o.slot)?);
                code.emit(SET, &[o.name.0, o.name.1])?;
                5
            }
            (b"do", Some(4)) if !o.is_for && count != o.n => { o.site = Some(code.branch(if o.until { JZ } else { JNZ }, 0)?); 5 }
            _ => { self.unsupported = true; return Ok(Some(())); }
        };
        o.n = self.count;
        if let Some(k) = self.frames.last_mut() { *k = next; }
        Ok(Some(()))
    }
    // One poll of a substitution body lexes or compiles one token, as at top level.
    fn step_child(&mut self, src: &[u8], shell: &Shell, code: &mut Emitter) -> Result<(), Fail> {
        let end = self.scan.as_ref().ok_or(code::Fault::Invalid)?.end;
        let c = self.child.as_mut().ok_or(code::Fault::Invalid)?;
        if let Some(tok) = c.pending.take() {
            self.unsupported |= c.step_tok(tok, src, shell, code)?.is_some();
        } else {
            match c.lex.step(src) {
                Ok(t) => c.pending = t,
                Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
                Err(_) => self.unsupported = true,
            }
        }
        self.unsupported |= c.lex.at > end;
        if c.stage != 3 || self.unsupported { return Ok(()); }
        let (at, num, ifs) = (c.lex.at, c.num, c.ifs);
        (self.child, self.num, self.ifs) = (None, self.num | num, self.ifs | ifs);
        let mut s = self.scan.take().ok_or(code::Fault::Invalid)?;
        code.patch(self.csite.take().ok_or(code::Fault::Invalid)?, code.pc()?.checked_sub(10).ok_or(code::Fault::Invalid)?)?;
        code.emit(QVAR, &[s.at as u32 + 1, at as u32])?;
        (s.at, s.run) = (at, at);
        self.scan = Some(s);
        Ok(())
    }
    // Any construct or error outside the modeled grammar ends with unsupported.
    pub(super) fn step_tok(&mut self, tok: lex::Tok, src: &[u8], shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        let end = self.step_inner(tok, src, shell, code)?;
        Ok(if self.unsupported { Some(End::Unsupported) } else { end })
    }
    fn step_inner(&mut self, tok: lex::Tok, src: &[u8], shell: &Shell, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{Tok, OP_BIN, OP_LP, OP_RP, OP_SEMI, W_EQ, W_QUOTED, W_SPECIAL};
        // A substitution body ends at its first closing parenthesis, never at the end of input.
        let tok = match tok {
            Tok::Op { kind: OP_RP, line, col, .. } if self.capture => Tok::Eof(line, col),
            Tok::Eof(..) if self.capture => { self.unsupported = true; return Ok(None) }
            t => t,
        };
        if self.child.is_some() {
            self.step_child(src, shell, code)?;
            self.pending = Some(tok);
            return Ok(None);
        }
        if self.scan.is_some() {
            if !self.scan_word(src, code)? { self.pending = Some(tok); }
            return Ok(None);
        }
        if self.expect_eof != 0 {
            return Ok(match tok {
                Tok::Newline => None,
                Tok::Eof(l, c) if self.expect_eof == 1 => Some(End::Syntax(l, c, b"Expected RPAREN, got EOF")),
                Tok::Eof(..) => Some(End::Syntax(self.err.0, self.err.1, b"syntax error near unexpected token `;'")),
                _ => Some(End::Unsupported),
            });
        }
        let header = self.fst != 0;
        if self.cond != 0 {
            let Tok::Word { start, end, flags } = tok else { self.unsupported = true; return Ok(None) };
            let text = src.get(start as usize..end as usize).ok_or(code::Fault::Invalid)?;
            let bare = flags & (W_QUOTED | W_SPECIAL) == 0;
            match self.cond {
                2 => self.unsupported |= !bare || !matches!(text, b"==" | b"="),
                4 => {
                    self.unsupported |= !bare || text != b"]]";
                    code.emit(TEST, &[self.depth, 2])?;
                    (self.count, self.stmt, self.closed, self.had_cmd, self.word, self.cond) = (self.count + 1, true, true, true, 0, 0);
                    return Ok(None);
                }
                c => {
                    self.unsupported |= bare && text == b"]]";
                    self.word(tok, (start, end, flags), if c == 1 { K_COND } else { K_PAT }, (0, 0), src, code)?;
                }
            }
            self.cond += 1;
            return Ok(None);
        }
        match tok {
            Tok::Eof(l, c) => {
                // Only a lone top-level `if` has a known diagnostic at the end.
                if !self.frames.is_empty() {
                    let lone = self.frames.len() == 1 && self.frames.first() == Some(&2) && self.word == 0 && !self.asg
                        && self.ends.is_empty() && self.opens.first().is_some_and(|o| o.n == self.count);
                    return Ok(Some(if lone { End::Syntax(l, c, b"Expected THEN, got EOF") } else { End::Unsupported }));
                }
                self.end_stmt(code)?;
                self.unsupported |= self.sc.is_some() || (self.num && self.ifs);
                if self.capture { code.emit(MARK, &[M_STAGE_END])?; code.emit(RETURN, &[CAPTURE])?; } else { code.emit(RETURN, &[EXIT])?; }
                self.stage = 3;
            }
            Tok::Newline | Tok::Op { kind: OP_SEMI, .. } if header => {
                if self.fst == 3 { self.fst = 4; } else { self.unsupported = true; }
            }
            Tok::Newline if self.pipe.active && !self.had_cmd => {}
            Tok::Newline => {
                self.unsupported |= self.sc.is_some() || (self.pipe.neg && !self.had_cmd);
                self.end_stmt(code)?; (self.had_cmd, self.closed) = (false, false);
            }
            Tok::Op { kind, start, end, line, col } => {
                self.closed = false;
                let op = src.get(start as usize..end as usize);
                let lead = self.frames.is_empty() && self.sc.is_none() && !self.had_cmd && !self.pipe.active && !self.pipe.neg && self.stmts < syntax::TOP_STMT_CAP;
                match kind {
                    _ if header => self.unsupported = true,
                    OP_SEMI if self.had_cmd => { self.end_stmt(code)?; self.had_cmd = false; }
                    OP_SEMI | OP_LP if lead => (self.expect_eof, self.err) = (if kind == OP_SEMI { 3 } else { 1 }, (line, col)),
                    OP_BIN if self.had_cmd && op == Some(b"|") => {
                        self.flush_cmd(code)?;
                        self.finish_stage(true, code)?;
                        self.had_cmd = false;
                    }
                    OP_BIN if self.had_cmd && matches!(op, Some(b"&&" | b"||")) => {
                        self.end_pipe(code)?;
                        self.sc = Some(code.branch(if op == Some(b"&&") { JNZ } else { JZ }, 0)?);
                        self.had_cmd = false;
                    }
                    _ => self.unsupported = true,
                }
            }
            Tok::Word { start, end, flags, .. } => {
                let text = src.get(start as usize..end as usize).ok_or(code::Fault::Invalid)?;
                let bare = flags & (W_QUOTED | W_SPECIAL | W_EQ) == 0;
                match self.fst {
                    1 => {
                        self.unsupported |= !bare || !syntax::identifier(text) || RESERVED.contains(&text);
                        self.fst = 2; self.opens.last_mut().ok_or(code::Fault::Invalid)?.name = (start, end); return Ok(None);
                    }
                    2 => { self.unsupported |= !bare || text != b"in"; self.fst = 3; return Ok(None); }
                    3 => { self.word(tok, (start, end, flags), K_LIST, (0, 0), src, code)?; return Ok(None); }
                    4 => self.unsupported |= !bare || text != b"do",
                    _ => {}
                }
                self.unsupported |= self.closed;
                if self.unsupported { return Ok(None); }
                if !self.had_cmd {
                    self.stmts += 1;
                    self.unsupported |= self.stmts > syntax::TOP_STMT_CAP;
                    if flags & W_QUOTED == 0 && self.keyword(text, code)?.is_some() { return Ok(None); }
                    self.begin_stage(code)?;
                }
                self.had_cmd = true;
                if self.word == 0 && flags & (W_EQ | W_QUOTED) == W_EQ {
                    let eq = start + text.iter().position(|&b| b == b'=').ok_or(code::Fault::Invalid)? as u32;
                    let name = src.get(start as usize..eq as usize).unwrap_or(b"");
                    self.unsupported |= !syntax::identifier(name);
                    self.ifs |= name == b"IFS";
                    code.emit(QUOTED, &[eq + 1, eq + 1])?;
                    self.asg = true;
                    return self.word(tok, (eq + 1, end, flags), K_ASG, (start, eq), src, code).map(|_| None);
                }
                if self.word == 0 {
                    let bad_builtin = !shell.is_custom(text) && Fiber::bc_is_builtin(text)
                        && !matches!(text, b"echo" | b"printf" | b"pwd" | b":" | b"true" | b"false" | b"[" | b"test" | b"set" | b"exit");
                    self.unsupported |= self.asg || (flags & W_SPECIAL != 0 && text != b"[") || text.contains(&b'/') || bad_builtin;
                }
                self.word(tok, (start, end, flags), K_ARG, (0, 0), src, code)?;
            }
        }
        Ok(None)
    }
}

const RESERVED: [&[u8]; 22] = [
    b"!", b"[[", b"]]", b"{", b"}", b"case", b"coproc", b"do", b"done", b"elif", b"else",
    b"esac", b"fi", b"for", b"function", b"if", b"in", b"select", b"then", b"time", b"until", b"while",
];
