//! Incremental preflight, syntax verification and command, list and loop lowering.
use super::*;
use code::{Patch, CAPTURE, CHILD, ITER, JNZ, JUMP, JZ, MARK, M_COND, M_FOR, M_IF, M_PIPE, M_PIPE_END, M_PIPE_ONE, M_POP, M_SAVE, M_STAGE_END, M_STMT, M_TOP, NOT, QUOTED, QVAR, REDIRECT, SET, STAGE, STATUS, TEST, VAR};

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
            let rem = self.vm.bc.end.saturating_sub(self.work.get());
            if need > 1 && rem < 16 && rem < need { return Ok(Some(Step::OutOfFuel)); }
            self.charge_work(need)?;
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
                    let eof = matches!(tok, lex::Tok::Eof(_, _));
                    if let Some(end) = m.front.step_tok(tok, &m.source, &self.shell, &self.cwd, self.opts.noclobber, code)? {
                        if !eof && !matches!(end, End::Unsupported) {
                            m.front.err = Some(end);
                            continue;
                        }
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

const EOF_MSGS: [&[u8]; 6] = [
    b"Expected RPAREN, got EOF", b"Expected RBRACE, got EOF", b"Expected THEN, got EOF",
    b"syntax error near unexpected token `fi'", b"Expected DO, got EOF", b"syntax error near unexpected token `done'",
];
pub(super) enum End { Unsupported, Syntax(u32, u32, &'static [u8]), Unexpected(u32, u32, u32, u32) }
pub(super) struct Front {
    pub(super) stage: u8, at: usize, pub(super) units: u64, pub(super) blank: bool, pub(super) ascii: bool, pub(super) has_nl: bool,
    line_start: bool, norm_q: u8, norm_esc: bool, norm_cmt: bool, norm_lt: bool, pub(super) norm_hd: bool, pub(super) norm: KBytes,
    pub(super) lex: lex::Lex, pub(super) pending: Option<lex::Tok>,
    frames: KVec<u8>, word: usize, had_cmd: bool, set_st: u8, expect_lp_eof: bool,
    opens: KVec<Open>, ends: KVec<Patch>, sc: Option<Patch>, scan: Option<Scan>, pipe: PipeState, err: Option<End>,
    child: Option<KBox<Front>>, capture: bool, nest: u8, csite: Option<Patch>, cond: u8,
    redir_fd: Option<u32>, expect_redir: Option<(u32, u32)>, redirs: KVec<(u32, u32, u32, u32, u8)>, redir_idx: usize, has_redir: bool,
    depth: u32, count: u32, asg: bool, closed: bool, fst: u8, stmt: bool,
}
// Pending pipeline entry jump, stage start, multi-stage flag, `!` negation and simple marker.
#[derive(Default)]
struct PipeState { jump: Option<Patch>, start: u32, active: bool, neg: bool, simple: bool }
// One open compound: pending false branch, end patch base, loop head, for header and outer pipe.
#[derive(Default)]
struct Open { site: Option<Patch>, base: usize, top: u32, n: u32, slot: u32, name: (u32, u32), els: bool, until: bool, is_for: bool, pipe: PipeState }
// A word scan in progress: cursor, pending run, quote state, $/continuation bits and destination.
#[derive(Clone, Copy)]
struct Scan { at: usize, end: usize, run: usize, q: u8, dqe: bool, var_nl: u8, kind: u8, name: (u32, u32) }
const K_ARG: u8 = 0;
const K_ASG: u8 = 1;
const K_LIST: u8 = 2;
// Operands of `[[ a == b ]]`: neither splits nor globs. A pattern admits no unquoted name.
const K_COND: u8 = 3;
const K_PAT: u8 = 4;
const K_REDIR: u8 = 5;

// Rejects non-literal, /dev/* and host-mount redirect targets before any command executes.
fn static_redir_bad(src: &[u8], w: (u32, u32, u8), shell: &Shell, cwd: &[u8], live: &Budget) -> Result<bool, Fail> {
    let (start, end, flags) = w;
    if flags & lex::W_VAR != 0 { return Ok(true); }
    let raw = src.get(start as usize..end as usize).ok_or(code::Fault::Invalid)?;
    let mut unq = KBytes::new_in(live);
    let target = if flags & lex::W_SPECIAL == 0 { raw } else {
        if raw.len() > 2048 { return Ok(true); }
        let (mut i, mut q) = (0, 0u8);
        while let Some(&b) = raw.get(i) {
            if q == 2 { if b == b'\'' { q = 0; } else { unq.try_push(b)?; } i += 1; continue; }
            match (b, raw.get(i + 1).copied()) {
                (b'\'', _) if q == 0 => { q = 2; i += 1; }
                (b'"', _) => { q ^= 1; i += 1; }
                (b'\\', Some(b'\n')) => i += 2,
                (b'\\', Some(c)) if q == 0 || matches!(c, b'$' | b'`' | b'"' | b'\\') => { unq.try_push(c)?; i += 2; }
                (b'$' | b'`', _) => return Ok(true),
                _ if q == 0 && matches!(b, b'*' | b'?' | b'[' | b'~' | b'{' | b'}') => return Ok(true),
                _ => { unq.try_push(b)?; i += 1; }
            }
        }
        unq.as_slice()
    };
    if target.len() > 1024 || target.contains(&0) { return Ok(false); }
    Ok(shell.root.resolve(cwd, target).is_ok_and(|p| p.starts_with(b"/dev/") || shell.root.resolve_host_mount(&p).is_some()))
}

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
        return (plain(name) && (name.len() == inner.len() || !matches!(name, b"@" | b"*" | b"#"))).then_some((1, close, close + 1));
    }
    let n = if syntax::ident_start(first) { rest.iter().take(129).take_while(|&&c| syntax::ident_byte(c)).count() } else { 1 };
    plain(rest.get(..n)?).then_some((0, n, n))
}
impl Front {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            stage: 0, at: 0, units: 0, blank: true, ascii: true, has_nl: false, line_start: true, norm_q: 0,
            norm_esc: false, norm_cmt: false, norm_lt: false, norm_hd: false, norm: KBytes::new_in(live), lex: lex::Lex::new(live),
            pending: None, frames: KVec::new_in(live), word: 0, had_cmd: false, set_st: 0, expect_lp_eof: false,
            opens: KVec::new_in(live), ends: KVec::new_in(live), sc: None, scan: None, pipe: PipeState::default(), err: None,
            child: None, capture: false, nest: 0, csite: None, cond: 0,
            redir_fd: None, expect_redir: None, redirs: KVec::new_in(live), redir_idx: 0, has_redir: false,
            depth: 0, count: 0, asg: false, closed: false, fst: 0, stmt: false,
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
            if b == b'\n' { (self.line_start, self.norm_cmt, self.norm_esc, self.norm_lt) = (self.norm_q == 0, false, false, false); }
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
                        (0, b'<') if was_lt => { self.norm_hd = true; return Ok(true); }
                        (0, b'<') => self.norm_lt = true,
                        _ => {}
                    }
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
    fn push_frame(&mut self, k: u8) -> Result<Option<End>, Fail> {
        if self.frames.len() >= syntax::DEPTH_CAP as usize || self.count >= syntax::TOP_STMT_CAP as u32 { return Ok(Some(End::Unsupported)); }
        self.frames.try_push(k)?;
        let pipe = core::mem::take(&mut self.pipe);
        self.opens.try_push(Open { pipe, ..Open::default() })?;
        Ok(None)
    }
    fn pop_frame(&mut self) -> Result<Open, Fail> {
        self.frames.pop();
        self.count += 1;
        (self.closed, self.had_cmd, self.stmt) = (true, true, true);
        let mut o = self.opens.pop().ok_or(code::Fault::Invalid)?;
        self.pipe = core::mem::take(&mut o.pipe);
        Ok(o)
    }
    fn flush_cmd(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if self.set_st == 2 { return Ok(Some(End::Unsupported)); }
        if self.word > 0 || self.asg || self.has_redir {
            if self.count >= syntax::TOP_STMT_CAP as u32 { return Ok(Some(End::Unsupported)); }
            (self.count, self.stmt, self.pipe.simple) = (self.count + 1, true, true);
            if self.word > 0 { code.emit(INVOKE, &[self.depth, u32::try_from(self.word).map_err(|_| Fail::Arguments)?])?; }
            else { code.emit(STATUS, &[code::ASSIGNED])?; }
        }
        (self.word, self.set_st, self.asg, self.has_redir) = (0, 0, false, false); Ok(None)
    }
    fn end_pipe(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if let Some(e) = self.flush_cmd(code)? { return Ok(Some(e)); }
        let ran = self.pipe.active || self.pipe.jump.is_some();
        if !ran {
            return Ok(self.pipe.neg.then_some(End::Unsupported));
        }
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
        if self.pipe.neg {
            code.emit(NOT, &[])?;
            self.pipe.neg = false;
        }
        if let Some(site) = self.sc.take() { code.patch(site, code.pc()?)?; }
        Ok(None)
    }
    fn end_stmt(&mut self, code: &mut Emitter) -> Result<Option<End>, Fail> {
        if let Some(e) = self.end_pipe(code)? { return Ok(Some(e)); }
        if self.stmt && self.frames.is_empty() { code.emit(MARK, &[M_STMT])?; }
        self.stmt &= !self.frames.is_empty();
        Ok(None)
    }
    fn fin(&mut self, kind: u8, name: (u32, u32), code: &mut Emitter) -> Result<(), Fail> {
        code.emit(END_WORD, &[])?;
        match kind {
            K_ASG => code.emit(SET, &[name.0, name.1])?,
            K_REDIR => code.emit(REDIRECT, &[name.0, self.depth.checked_add(self.word as u32).ok_or(Fail::Arguments)?])?,
            K_LIST => self.depth = self.depth.checked_add(1).ok_or(Fail::Arguments)?,
            _ => self.word = self.word.checked_add(1).ok_or(Fail::Arguments)?,
        }
        Ok(())
    }
    // Plain and single-quoted words emit one span. Others scan one block per poll.
    fn word(&mut self, tok: lex::Tok, w: (u32, u32, u8), kind: u8, name: (u32, u32), src: &[u8], code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{W_QUOTED, W_SPECIAL, W_VAR};
        let (start, end, flags) = w;
        if flags & W_SPECIAL == 0 || (flags & W_QUOTED == 0 && src.get(start as usize..end as usize) == Some(b"[")) {
            if start < end || kind != K_ASG { code.emit(if flags & W_QUOTED != 0 { QUOTED } else { LIT }, &[start, end])?; }
            self.fin(kind, name, code)?;
            return Ok(None);
        }
        if flags & W_VAR != 0 && (kind == K_ARG || kind == K_LIST) { code.emit(LIT, &[start, start])?; }
        self.scan = Some(Scan { at: start as usize, end: end as usize, run: start as usize, q: 0, dqe: false, var_nl: 0, kind, name });
        match self.scan_word(src, code)? {
            Ok(false) => { self.pending = Some(tok); Ok(None) }
            Ok(true) => Ok(None),
            Err(e) => Ok(Some(e)),
        }
    }
    // Splits a word into literal, quoted and parameter pieces. Returns Ok(true) at its end.
    fn scan_word(&mut self, src: &[u8], code: &mut Emitter) -> Result<Result<bool, End>, Fail> {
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
                (b'\\', Some(b'\n')) => {
                    s.var_nl |= 2;
                    if s.var_nl == 3 { return Ok(Err(End::Unsupported)); }
                    len = 2;
                }
                (b'\\', Some(c)) if !quoted || matches!(c, b'$' | b'`' | b'"' | b'\\') => {
                    let w = match c { 0xF0.. => 4, 0xE0.. => 3, 0xC0.. => 2, _ => 1 }.min(rest.len());
                    emit(code, QUOTED, s.at + 1, s.at + 1 + w)?;
                    (s.dqe, len) = (s.dqe | quoted, 1 + w);
                }
                (b'\\', Some(_)) => { s.run = s.at; s.at += 1; continue; }
                (b'$', _) => {
                    s.var_nl |= 1;
                    if s.var_nl == 3 || s.kind == K_REDIR { return Ok(Err(End::Unsupported)); }
                    if rest.first() == Some(&b'(') {
                        match arith(rest) {
                            // Value errors in a list or a condition are reported with another context.
                            Some(used) if s.kind <= K_ASG => {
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
                                return Ok(Ok(false));
                            }
                            _ => return Ok(Err(End::Unsupported)),
                        }
                        s.at += len;
                        s.run = s.at;
                        continue;
                    }
                    match param(rest) {
                        Some((a, e, used)) if match rest.get(a..e).unwrap_or(b"*") {
                            n @ (b"@" | b"*") => quoted && s.kind != K_COND && s.kind != K_PAT && s.kind != K_REDIR && (s.kind != K_ASG || n == b"*"),
                            // A split default is not modeled.
                            n if split && n.contains(&b':') => false,
                            n => s.kind != K_PAT || quoted || matches!(n, b"?" | b"#"),
                        } => {
                            emit(code, if split { VAR } else { QVAR }, s.at + 1 + a, s.at + 1 + e)?;
                            (s.dqe, len) = (s.dqe | quoted, 1 + used);
                        }
                        _ if quoted && rest.first() == Some(&b'"') => { s.run = s.at; s.at += 1; continue; }
                        _ => return Ok(Err(End::Unsupported)),
                    }
                }
                _ => return Ok(Err(End::Unsupported)),
            }
            s.at += len;
            s.run = s.at;
        }
        if s.at < s.end { self.scan = Some(s); return Ok(Ok(false)); }
        if s.run < s.at { emit(code, LIT, s.run, s.at)?; }
        self.fin(s.kind, s.name, code)?;
        Ok(Ok(true))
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
            code.emit(MARK, &[M_COND])?;
            self.cond = 1;
            return Ok(Some(None));
        }
        if op == 9 && !closing {
            return Ok(RESERVED.contains(&text).then_some(Some(End::Unsupported)));
        }
        if self.sc.is_some() || (closing && (self.pipe.active || self.pipe.neg)) { return Ok(Some(Some(End::Unsupported))); }
        let (count, depth) = (self.count, self.depth);
        let unexpected = Ok(Some(Some(End::Unexpected(line, col, start, end))));
        if op < 9 {
            let k = [2, 4, 4, 4][op as usize];
            self.begin_stage(code)?;
            if let Some(e) = self.push_frame(k)? { return Ok(Some(Some(e))); }
            self.fst = if op == M_FOR { 1 } else { 0 };
            let o = self.opens.last_mut().ok_or(code::Fault::Invalid)?;
            (o.n, o.slot, o.until, o.is_for, o.base) = (count, depth, op == 2, op == M_FOR, self.ends.len());
            code.emit(MARK, &[op])?;
            o.top = code.pc()?;
            if k == 4 && op != M_FOR { code.emit(MARK, &[M_TOP])?; }
            return Ok(Some(None));
        }
        let Some(o) = self.opens.last_mut() else { return if closing { unexpected } else { Ok(None) } };
        let next = match (text, top) {
            (b"then", Some(2)) => {
                if count == o.n { return Ok(Some(Some(End::Unsupported))); }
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
                if o.els { 3 } else { 2 }
            }
            (b"fi", Some(3)) | (b"done", Some(5)) => {
                if count == o.n { return unexpected; }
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
                return Ok(Some(None));
            }
            (b"do", Some(4)) => {
                if o.is_for {
                    if self.fst != 4 { return Ok(Some(Some(End::Unsupported))); }
                    self.fst = 0;
                    o.top = code.pc()?;
                    o.site = Some(code.branch(ITER, o.slot)?);
                    code.emit(SET, &[o.name.0, o.name.1])?;
                } else {
                    if count == o.n { return Ok(Some(Some(End::Unsupported))); }
                    o.site = Some(code.branch(if o.until { JZ } else { JNZ }, 0)?);
                }
                5
            }
            _ if closing => return Ok(Some(Some(End::Unsupported))),
            _ => return Ok(None),
        };
        o.n = self.count;
        if let Some(k) = self.frames.last_mut() { *k = next; }
        Ok(Some(None))
    }
    // One poll of a substitution body lexes or compiles one token, as at top level.
    // Any end inside the body, even a diagnostic, leaves the script unsupported.
    fn step_child(&mut self, src: &[u8], shell: &Shell, cwd: &[u8], noclobber: bool, code: &mut Emitter) -> Result<Option<End>, Fail> {
        let end = self.scan.as_ref().ok_or(code::Fault::Invalid)?.end;
        let c = self.child.as_mut().ok_or(code::Fault::Invalid)?;
        if let Some(tok) = c.pending.take() {
            if c.step_tok(tok, src, shell, cwd, noclobber, code)?.is_some() { return Ok(Some(End::Unsupported)); }
        } else {
            match c.lex.step(src) {
                Ok(t) => c.pending = t,
                Err(lex::LexErr::Mem(e)) => return Err(Fail::Mem(e)),
                Err(_) => return Ok(Some(End::Unsupported)),
            }
        }
        if c.lex.at > end { return Ok(Some(End::Unsupported)); }
        if c.stage != 3 { return Ok(None); }
        let at = c.lex.at;
        self.child = None;
        let mut s = self.scan.take().ok_or(code::Fault::Invalid)?;
        code.patch(self.csite.take().ok_or(code::Fault::Invalid)?, code.pc()?.checked_sub(10).ok_or(code::Fault::Invalid)?)?;
        code.emit(QVAR, &[s.at as u32 + 1, at as u32])?;
        (s.at, s.run) = (at, at);
        self.scan = Some(s);
        Ok(None)
    }
    pub(super) fn step_tok(&mut self, tok: lex::Tok, src: &[u8], shell: &Shell, cwd: &[u8], noclobber: bool, code: &mut Emitter) -> Result<Option<End>, Fail> {
        use lex::{Tok, OP_BIN, OP_LP, OP_REDIR, OP_RP, OP_SEMI, W_EQ, W_IO, W_QUOTED, W_SPECIAL};
        if self.err.is_some() {
            return Ok(matches!(tok, Tok::Eof(_, _)).then(|| self.err.take()).flatten());
        }
        // A substitution body ends at its first closing parenthesis, never at the end of input.
        let tok = match tok {
            Tok::Op { kind: OP_RP, line, col, .. } if self.capture => Tok::Eof(line, col),
            Tok::Op { kind: OP_RP, .. } => return Ok(Some(End::Unsupported)),
            Tok::Eof(..) if self.capture => return Ok(Some(End::Unsupported)),
            t => t,
        };
        if self.child.is_some() {
            let e = self.step_child(src, shell, cwd, noclobber, code)?;
            self.pending = Some(tok);
            return Ok(e);
        }
        if self.expect_lp_eof {
            return Ok(match tok {
                Tok::Newline(..) => None,
                Tok::Eof(l, c) => Some(End::Syntax(l, c, EOF_MSGS[0])),
                _ => Some(End::Unsupported),
            });
        }
        if self.scan.is_some() {
            let requeue = self.scan.as_ref().is_some_and(|s| s.kind == K_REDIR);
            return match self.scan_word(src, code)? {
                Ok(false) => { self.pending = Some(tok); Ok(None) }
                Ok(true) => { if requeue { self.pending = Some(tok); } Ok(None) }
                Err(e) => Ok(Some(e)),
            };
        }
        if let Some((mode_fd, op_end)) = self.expect_redir.take() {
            return match tok {
                Tok::Word { start, end, flags, .. } => {
                    if (noclobber && (mode_fd >> 4) == 0)
                        || static_redir_bad(src, (start, end, flags), shell, cwd, self.frames.budget())?
                    { return Ok(Some(End::Unsupported)); }
                    self.redirs.try_push((mode_fd, op_end, start, end, flags))?; self.has_redir = true; Ok(None)
                }
                Tok::Eof(l, c) | Tok::Newline(l, c) | Tok::Op { line: l, col: c, .. } => Ok(Some(End::Syntax(l, c, b"Expected redirection target"))),
            };
        }
        if self.redir_fd.is_some() && !matches!(tok, Tok::Op { kind: OP_REDIR, .. }) { return Ok(Some(End::Unsupported)); }
        let header = self.fst != 0;
        if self.cond != 0 {
            let Tok::Word { start, end, flags, .. } = tok else { return Ok(Some(End::Unsupported)) };
            if flags & W_IO != 0 { return Ok(Some(End::Unsupported)); }
            let text = src.get(start as usize..end as usize).ok_or(code::Fault::Invalid)?;
            let bare = flags & (W_QUOTED | W_SPECIAL) == 0;
            match self.cond {
                2 => if !bare || !matches!(text, b"==" | b"=") { return Ok(Some(End::Unsupported)); },
                4 => {
                    if !bare || text != b"]]" || self.count >= syntax::TOP_STMT_CAP as u32 { return Ok(Some(End::Unsupported)); }
                    code.emit(TEST, &[self.depth, 2])?;
                    (self.count, self.stmt, self.closed, self.had_cmd, self.word, self.cond) = (self.count + 1, true, true, true, 0, 0);
                    return Ok(None);
                }
                // An unquoted `!` or unary test operator on the left is outside this grammar.
                c => {
                    if bare && (text == b"]]" || (c == 1 && (text == b"!" || (text.len() == 2 && text.first() == Some(&b'-'))))) { return Ok(Some(End::Unsupported)); }
                    self.cond += 1;
                    return self.word(tok, (start, end, flags), if c == 1 { K_COND } else { K_PAT }, (0, 0), src, code);
                }
            }
            self.cond += 1;
            return Ok(None);
        }
        if !header && !self.redirs.is_empty() && matches!(tok, Tok::Eof(..) | Tok::Newline(..) | Tok::Op { kind: OP_SEMI | OP_BIN, .. }) {
            if let Some(&(mode_fd, op_end, start, end, flags)) = self.redirs.get(self.redir_idx) {
                self.redir_idx += 1;
                code.emit(QUOTED, &[op_end, op_end])?;
                if let Some(e) = self.word(tok, (start, end, flags), K_REDIR, (mode_fd, 0), src, code)? { return Ok(Some(e)); }
                if self.pending.is_none() { self.pending = Some(tok); }
                return Ok(None);
            }
            self.redirs.clear();
            self.redir_idx = 0;
        }
        match tok {
            Tok::Eof(l, c) => {
                if let Some(&top) = self.frames.last() {
                    if self.sc.is_some() || self.pipe.active || self.pipe.neg { return Ok(Some(End::Unsupported)); }
                    let body = self.word > 0 || self.asg || self.has_redir || self.opens.last().is_some_and(|o| o.n != self.count);
                    if self.fst == 2 || self.fst == 3 { return Ok(Some(End::Unsupported)); }
                    return Ok(Some(End::Syntax(l, c, match top {
                        3 if body => b"Expected FI, got EOF",
                        5 if body => b"Expected DONE, got EOF",
                        4 if self.fst == 1 => b"Expected NAME, got EOF",
                        _ => EOF_MSGS.get(top as usize).copied().unwrap_or(b"syntax error"),
                    })));
                }
                if let Some(e) = self.end_stmt(code)? { return Ok(Some(e)); }
                if self.sc.is_some() { return Ok(Some(End::Unsupported)); }
                if self.capture { code.emit(MARK, &[M_STAGE_END])?; code.emit(RETURN, &[CAPTURE])?; } else { code.emit(RETURN, &[EXIT])?; }
                self.stage = 3;
            }
            Tok::Newline(..) | Tok::Op { kind: OP_SEMI, .. } if header => {
                if self.fst == 3 { self.fst = 4; } else { return Ok(Some(End::Unsupported)); }
            }
            Tok::Newline(..) => {
                if self.pipe.neg && !self.had_cmd { return Ok(Some(End::Unsupported)); }
                if (self.pipe.active || self.sc.is_some()) && !self.had_cmd { return Ok(None); }
                if let Some(e) = self.end_stmt(code)? { return Ok(Some(e)); }
                (self.had_cmd, self.closed) = (false, false);
            }
            Tok::Op { kind, start, end, line, col } => {
                let op = src.get(start as usize..end as usize);
                if kind == OP_REDIR {
                    if header || self.closed { return Ok(Some(End::Unsupported)); }
                    if !self.had_cmd { self.begin_stage(code)?; self.had_cmd = true; }
                    let (mode, def) = match op { Some(b">") => (0, 1), Some(b">>") => (1, 1), Some(b"<") => (2, 0), _ => return Err(code::Fault::Invalid.into()) };
                    self.expect_redir = Some(((mode << 4) | self.redir_fd.take().unwrap_or(def), end));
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
                        return Ok(Some(End::Unsupported));
                    }
                    OP_BIN if self.had_cmd && op == Some(b"|") => {
                        if let Some(e) = self.flush_cmd(code)? { return Ok(Some(e)); }
                        self.finish_stage(true, code)?;
                        self.had_cmd = false;
                    }
                    OP_BIN if self.had_cmd && matches!(op, Some(b"&&" | b"||")) => {
                        if let Some(e) = self.end_pipe(code)? { return Ok(Some(e)); }
                        self.sc = Some(code.branch(if op == Some(b"&&") { JNZ } else { JZ }, 0)?);
                        self.had_cmd = false;
                    }
                    OP_BIN => return Ok(Some(End::Unsupported)),
                    OP_LP if !self.had_cmd && !self.pipe.active && !self.pipe.neg && self.frames.is_empty() && self.count < syntax::TOP_STMT_CAP as u32 => {
                        self.expect_lp_eof = true;
                    }
                    OP_LP => return Ok(Some(End::Unsupported)),
                    _ => return Ok(Some(End::Unexpected(line, col, start, end))),
                }
            }
            Tok::Word { start, end, flags, line, col } => {
                let text = src.get(start as usize..end as usize).ok_or(code::Fault::Invalid)?;
                let bare = flags & (W_QUOTED | W_SPECIAL | W_EQ) == 0;
                if flags & W_IO != 0 {
                    if header || self.closed { return Ok(Some(End::Unsupported)); }
                    let Some(fd) = crate::util::parse_u64(text).filter(|&v| v < 16) else { return Ok(Some(End::Unsupported)); };
                    self.redir_fd = Some(fd as u32);
                    return Ok(None);
                }
                match self.fst {
                    1 => {
                        if !bare || !syntax::identifier(text) || RESERVED.contains(&text) || matches!(text, b"LINENO" | b"PIPESTATUS") {
                            return Ok(Some(End::Unsupported));
                        }
                        self.fst = 2; self.opens.last_mut().ok_or(code::Fault::Invalid)?.name = (start, end); return Ok(None);
                    }
                    2 => { if !bare || text != b"in" { return Ok(Some(End::Unsupported)); } self.fst = 3; return Ok(None); }
                    3 => return self.word(tok, (start, end, flags), K_LIST, (0, 0), src, code),
                    4 => if !bare || text != b"do" { return Ok(Some(End::Unsupported)); }
                    _ => {}
                }
                if self.closed { return Ok(Some(End::Unsupported)); }
                if !self.had_cmd && flags & W_QUOTED == 0 && text.len() <= 8 {
                    if let Some(end) = self.keyword(text, (start, end, line, col), code)? { return Ok(end); }
                }
                if !self.had_cmd { self.begin_stage(code)?; }
                self.had_cmd = true;
                if self.word == 0 && flags & (W_EQ | W_QUOTED) == W_EQ {
                    let eq = start + text.iter().position(|&b| b == b'=').ok_or(code::Fault::Invalid)? as u32;
                    let name = src.get(start as usize..eq as usize).unwrap_or(b"");
                    if !syntax::identifier(name) || matches!(name, b"LINENO" | b"PIPESTATUS") { return Ok(Some(End::Unsupported)); }
                    code.emit(QUOTED, &[eq + 1, eq + 1])?;
                    self.asg = true;
                    return self.word(tok, (eq + 1, end, flags), K_ASG, (start, eq), src, code);
                }
                if self.word == 0 {
                    let custom = shell.is_custom(text);
                    self.set_st = u8::from(text == b"set");
                    let bad_builtin = !custom && Fiber::bc_is_builtin(text)
                        && !matches!(text, b"echo" | b"printf" | b"pwd" | b":" | b"true" | b"false" | b"[" | b"test" | b"set" | b"exit");
                    let bad_nested = !custom && matches!(text, b"bash" | b"sh" | b"env" | b"timeout" | b"xargs" | b"time");
                    if self.asg || (flags & W_SPECIAL != 0 && text != b"[") || text.contains(&b'/') || bad_builtin || bad_nested || (bare && RESERVED.contains(&text)) {
                        return Ok(Some(End::Unsupported));
                    }
                } else if self.set_st != 0 {
                    if flags & W_SPECIAL != 0 { return Ok(Some(End::Unsupported)); }
                    self.set_st = match self.set_st {
                        1 if text == b"--" => 0,
                        1 if matches!(text, b"-o" | b"+o") => 2,
                        1 if matches!(text.first(), Some(b'-' | b'+')) => return Ok(Some(End::Unsupported)),
                        1 => 0,
                        _ if text == b"pipefail" => 1,
                        _ => return Ok(Some(End::Unsupported)),
                    };
                }
                return self.word(tok, (start, end, flags), K_ARG, (0, 0), src, code);
            }
        }
        Ok(None)
    }
}

const RESERVED: [&[u8]; 22] = [
    b"!", b"[[", b"]]", b"{", b"}", b"case", b"coproc", b"do", b"done", b"elif", b"else",
    b"esac", b"fi", b"for", b"function", b"if", b"in", b"select", b"then", b"time", b"until", b"while",
];
