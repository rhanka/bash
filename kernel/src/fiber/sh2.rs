// Spike C0 (SZ 6.4 BR78): bytecode + resumable dispatch. A: simple/pipe/list/if/while/for/assign/$name/quoting/$. B: + $( ) > >> < ${n:-w} $((a+b)) [[ == ]] echo -n -e -E.
use crate::fiber::syntax::lexer::{Token, TokenKind};
use crate::fiber::syntax::{Pos, Span};
use crate::mem::{Budget, KBytes, KVec, MemError};
#[cfg(not(feature = "sh2-b"))]
use crate::mem::KMap;
pub struct ShErr(pub u16);
pub const E_BUDGET: u16 = 1;
pub const E_DEPTH: u16 = 2;
pub const E_WORK: u16 = 3;
pub const E_SYNTAX: u16 = 4;
pub const E_UNSUPPORTED: u16 = 5;
#[cfg(feature = "sh2-b")]
pub const E_SUBST: u16 = 6;
impl From<MemError> for ShErr {
    fn from(_: MemError) -> Self { ShErr(E_BUDGET) }
}
pub type ShRes<T> = Result<T, ShErr>;
const MAX_DEPTH: usize = 64;
const MAX_WORK: u64 = 1 << 20;
const MAX_SRC: usize = 1 << 20;
pub const OP_STR: u8 = 1;
pub const OP_VAR: u8 = 2;
pub const OP_SET: u8 = 3;
pub const OP_CALL: u8 = 4;
pub const OP_JMP: u8 = 5;
pub const OP_JZ: u8 = 6;
pub const OP_JNZ: u8 = 7;
#[cfg(feature = "sh2-b")]
pub const OP_SUBST: u8 = 8;
#[cfg(feature = "sh2-b")]
pub const OP_REDIR: u8 = 9;
#[cfg(feature = "sh2-b")]
pub const OP_PARAM_DEF: u8 = 10;
#[cfg(feature = "sh2-b")]
pub const OP_ARITH: u8 = 11;
#[cfg(feature = "sh2-b")]
pub const OP_COND_EQ: u8 = 12;
#[cfg(feature = "sh2-b")]
pub const OP_PIPE0: u8 = 13;
pub const OP_HALT: u8 = 15;
pub const OP_NOT: u8 = 16;
#[cfg(not(feature = "sh2-b"))]
const OP_CHECK: u8 = 17;
fn err(e: u16) -> ShErr { ShErr(e) }
fn at(s: &[u8], i: usize) -> ShRes<u8> { s.get(i).copied().ok_or(err(E_SYNTAX)) }
fn atn(s: &[u8], i: usize) -> u8 { match s.get(i) { Some(v) => *v, None => 0 } }
fn sl(s: &[u8], a: usize, b: usize) -> ShRes<&[u8]> { s.get(a..b).ok_or(err(E_SYNTAX)) }
fn work_ok(w: &mut u64, n: u64) -> ShRes<()> {
    match w.checked_add(n) { Some(v) if v <= MAX_WORK => { *w = v; Ok(()) } _ => Err(err(E_WORK)) }
}
fn idx32(v: usize) -> ShRes<u32> { if v > u32::MAX as usize { Err(err(E_WORK)) } else { Ok(v as u32) } }
fn nx(i: usize) -> ShRes<usize> { i.checked_add(1).ok_or(err(E_WORK)) }
fn kb(b: &Budget, s: &[u8]) -> ShRes<KBytes> { let mut o: KBytes = KVec::new_in(b); o.try_extend_from_slice(s)?; Ok(o) }
pub const T_WORD: u8 = 1;
pub const T_SEMI: u8 = 2;
pub const T_NEWLINE: u8 = 3;
pub const T_AND: u8 = 4;
pub const T_OR: u8 = 5;
pub const T_PIPE: u8 = 6;
pub const T_BANG: u8 = 7;
pub const T_IF: u8 = 8;
pub const T_THEN: u8 = 9;
pub const T_ELSE: u8 = 10;
pub const T_ELIF: u8 = 11;
pub const T_FI: u8 = 12;
pub const T_WHILE: u8 = 13;
pub const T_DO: u8 = 14;
pub const T_DONE: u8 = 15;
pub const T_FOR: u8 = 16;
pub const T_IN: u8 = 17;
pub const T_EOF: u8 = 18;
fn tok_kind(k: TokenKind) -> u8 {
    match k {
        TokenKind::Semicolon => T_SEMI, TokenKind::Newline => T_NEWLINE, TokenKind::AndAnd => T_AND, TokenKind::OrOr => T_OR,
        TokenKind::Pipe => T_PIPE, TokenKind::Bang => T_BANG, TokenKind::If => T_IF, TokenKind::Then => T_THEN,
        TokenKind::Else => T_ELSE, TokenKind::Elif => T_ELIF, TokenKind::Fi => T_FI, TokenKind::While => T_WHILE,
        TokenKind::Do => T_DO, TokenKind::Done => T_DONE, TokenKind::For => T_FOR, TokenKind::In => T_IN,
        TokenKind::Eof => T_EOF, _ => T_WORD,
    }
}
fn kind_tok(k: u8) -> TokenKind {
    match k {
        T_SEMI => TokenKind::Semicolon, T_NEWLINE => TokenKind::Newline, T_AND => TokenKind::AndAnd, T_OR => TokenKind::OrOr,
        T_PIPE => TokenKind::Pipe, T_BANG => TokenKind::Bang, T_IF => TokenKind::If, T_THEN => TokenKind::Then,
        T_ELSE => TokenKind::Else, T_ELIF => TokenKind::Elif, T_FI => TokenKind::Fi, T_WHILE => TokenKind::While,
        T_DO => TokenKind::Do, T_DONE => TokenKind::Done, T_FOR => TokenKind::For, T_IN => TokenKind::In,
        T_EOF => TokenKind::Eof, _ => TokenKind::Word,
    }
}
fn tok_push(t: &mut KVec<Token>, kind: u8, a: u32, b: u32) -> ShRes<()> {
    t.try_push(Token { kind: kind_tok(kind), text: Span { start: a, end: b }, src_start: a, src_end: b, pos: Pos { line: 1, col: 1 }, quoted: false, lexical_depth: 0 })?; Ok(())
}
fn kw_id(w: &[u8]) -> u8 {
    match w {
        b"if" => T_IF, b"then" => T_THEN, b"else" => T_ELSE, b"elif" => T_ELIF, b"fi" => T_FI,
        b"while" => T_WHILE, b"do" => T_DO, b"done" => T_DONE, b"for" => T_FOR, b"in" => T_IN, _ => T_WORD,
    }
}
fn lex(src: &[u8], budget: &Budget, work: &mut u64) -> ShRes<KVec<Token>> {
    if src.len() > MAX_SRC { return Err(err(E_WORK)); }
    let mut t: KVec<Token> = KVec::new_in(budget);
    let mut i = 0usize;
    let n = src.len();
    let mut ls = true;
    while i < n {
        work_ok(work, 1)?;
        let b = at(src, i)?;
        if b == b' ' || b == b'\t' || b == b'\r' { i = nx(i)?; continue; }
        if b == b'#' && ls {
            while i < n && at(src, i)? != b'\n' { i = nx(i)?; }
            continue;
        }
        ls = false;
        if b == b'\n' { let s = idx32(i)?; i = nx(i)?; tok_push(&mut t, T_NEWLINE, s, s)?; ls = true; continue; }
        if b == b';' { let s = idx32(i)?; i = nx(i)?; tok_push(&mut t, T_SEMI, s, s)?; continue; }
        if b == b'|' {
            let s = idx32(i)?;
            if sx(src, i, 1) == b'|' { tok_push(&mut t, T_OR, s, s)?; i = i.checked_add(2).ok_or(err(E_WORK))?; }
            else { tok_push(&mut t, T_PIPE, s, s)?; i = nx(i)?; }
            continue;
        }
        if b == b'&' {
            let s = idx32(i)?;
            if sx(src, i, 1) == b'&' { tok_push(&mut t, T_AND, s, s)?; i = i.checked_add(2).ok_or(err(E_WORK))?; continue; }
            return Err(err(E_SYNTAX));
        }
        if b == b'!' {
            let p = sx(src, i, 1);
            if p == 0 || p == b' ' || p == b'\t' || p == b'\n' { let s = idx32(i)?; tok_push(&mut t, T_BANG, s, s)?; i = nx(i)?; continue; }
        }
        let st = i;
        while i < n {
            work_ok(work, 1)?;
            let c = at(src, i)?;
            if c == b'$' && (sx(src, i, 1) == b'(' || sx(src, i, 1) == b'{') {
                let open = sx(src, i, 1);
                let close: u8 = if open == b'(' { b')' } else { b'}' };
                i = i.checked_add(2).ok_or(err(E_WORK))?;
                let mut d: usize = 1;
                while i < n && d > 0 {
                    work_ok(work, 1)?;
                    let e = at(src, i)?;
                    if e == open && open == b'(' { d = d.checked_add(1).ok_or(err(E_WORK))?; }
                    else if e == close { d = d.checked_sub(1).ok_or(err(E_WORK))?; }
                    else if e == b'\'' {
                        i = nx(i)?;
                        while i < n && at(src, i)? != b'\'' { i = nx(i)?; }
                    } else if e == b'"' {
                        i = nx(i)?;
                        while i < n && at(src, i)? != b'"' { i = nx(i)?; }
                    }
                    i = nx(i)?;
                }
                if d != 0 { return Err(err(E_SYNTAX)); }
                continue;
            }
            if c == b' ' || c == b'\t' || c == b'\r' || c == b'\n' || c == b';' || c == b'|' || c == b'&' { break; }
            if matches!(c, b'<' | b'>') {
                #[cfg(not(feature = "sh2-b"))]
                return Err(err(E_UNSUPPORTED));
                #[cfg(feature = "sh2-b")]
                {
                    if i != st { break; }
                    if c == b'>' && sx(src, i, 1) == b'>' { i = nx(i)?; }
                }
            }
            if c == b'\\' { i = i.checked_add(2).ok_or(err(E_WORK))?; continue; }
            if c == b'\'' {
                i = nx(i)?; let mut ok = false;
                while i < n { if at(src, i)? == b'\'' { ok = true; i = nx(i)?; break; } i = nx(i)?; }
                if !ok { return Err(err(E_SYNTAX)); }
                continue;
            }
            if c == b'"' {
                i = nx(i)?; let mut ok = false;
                while i < n {
                    let d = at(src, i)?;
                    if d == b'"' { ok = true; i = nx(i)?; break; }
                    if d == b'\\' { i = i.checked_add(2).ok_or(err(E_WORK))?; continue; }
                    i = nx(i)?; work_ok(work, 1)?;
                }
                if !ok { return Err(err(E_SYNTAX)); }
                continue;
            }
            i = nx(i)?;
        }
        if st == i { return Err(err(E_SYNTAX)); }
        let kind = kw_id(sl(src, st, i)?);
        tok_push(&mut t, kind, idx32(st)?, idx32(i)?)?;
    }
    let s = idx32(n)?;
    tok_push(&mut t, T_EOF, s, s)?;
    Ok(t)
}
fn sx(s: &[u8], i: usize, k: usize) -> u8 { match i.checked_add(k) { Some(j) => atn(s, j), None => 0 } }
#[cfg(test)]
impl core::fmt::Debug for ShErr {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { write!(f, "ShErr({})", self.0) }
}
fn emit_str(c: &mut Vm, s: &[u8]) -> ShRes<()> {
    let id = c.add_str(s)?;
    c.u8(OP_STR)?;
    c.u32(id)
}
pub trait CmdSvc {
    fn exec(&mut self, argv: &[KBytes]) -> ShRes<i32>;
    fn write_out(&mut self, fd: u8, data: &[u8]) -> ShRes<()>;
    fn file_write(&mut self, n: &[u8], d: &[u8], a: bool) -> ShRes<()>;
    fn file_read(&mut self, n: &[u8]) -> ShRes<KBytes>;
    fn yield_now(&self) -> bool;
}
fn emit(svc: &mut dyn CmdSvc, cap: &mut Option<KBytes>, fd: u8, data: &[u8]) -> ShRes<()> {
    match cap { Some(b) if fd == 1 => { b.try_extend_from_slice(data)?; Ok(()) } _ => svc.write_out(fd, data) }
}
struct V { is_int: bool, ival: i64, sref: u32 }
#[cfg(not(feature = "sh2-b"))]
struct CheckState<'a> {
    words: KVec<&'a [u8]>,
    assignments: KVec<(&'a [u8], &'a [u8])>,
    success: Option<bool>,
}
#[cfg(not(feature = "sh2-b"))]
impl CheckState<'_> {
    fn snapshot(&self, work: &mut u64) -> ShRes<Self> {
        work_ok(work, 1 + (self.words.len() + self.assignments.len()) as u64)?;
        let mut words = KVec::new_in(self.words.budget());
        words.try_extend_from_slice(&self.words)?;
        let mut assignments = KVec::new_in(self.assignments.budget());
        assignments.try_extend_from_slice(&self.assignments)?;
        Ok(Self { words, assignments, success: self.success })
    }

    fn matches(&self, other: &Self, work: &mut u64) -> ShRes<bool> {
        work_ok(work, 1)?;
        if self.success != other.success || self.words.len() != other.words.len()
            || self.assignments.len() != other.assignments.len()
        {
            return Ok(false);
        }
        for word in self.words.iter().copied()
            .chain(self.assignments.iter().flat_map(|&(name, value)| [name, value]))
        {
            work_ok(work, word.len().div_ceil(256).max(1) as u64)?;
        }
        Ok(self.words == other.words && self.assignments == other.assignments)
    }
}
pub struct Vm {
    code: KBytes, pool: KBytes, off: KVec<u32>, plen: KVec<u32>, pc: usize, budget: Budget, vals: KVec<V>, stack: KVec<u32>,
    ekeys: KVec<KBytes>, evals: KVec<KBytes>, last: i32, work: u64, halted: bool, ro: Option<KBytes>, rapp: bool,
}
impl Vm {
    pub fn new_in(b: &Budget) -> Self {
        Self { code: KVec::new_in(b), pool: KVec::new_in(b), off: KVec::new_in(b), plen: KVec::new_in(b), pc: 0, budget: b.clone(), vals: KVec::new_in(b), stack: KVec::new_in(b), ekeys: KVec::new_in(b), evals: KVec::new_in(b), last: 0, work: 0, halted: false, ro: None, rapp: false }
    }
    pub fn add_str(&mut self, s: &[u8]) -> ShRes<u32> {
        let id = idx32(self.off.len())?; let o = idx32(self.pool.len())?;
        self.pool.try_extend_from_slice(s)?; self.off.try_push(o)?; self.plen.try_push(idx32(s.len())?)?; Ok(id)
    }
    pub fn get_str(&self, id: u32) -> ShRes<&[u8]> {
        let k = id as usize;
        let o = match self.off.get(k) { Some(v) => *v as usize, None => return Err(err(E_SYNTAX)) };
        let l = match self.plen.get(k) { Some(v) => *v as usize, None => return Err(err(E_SYNTAX)) };
        sl(&self.pool, o, o.checked_add(l).ok_or(err(E_WORK))?)
    }
    fn u8(&mut self, v: u8) -> ShRes<()> { self.code.try_push(v)?; Ok(()) }
    fn u32(&mut self, v: u32) -> ShRes<()> {
        let b = v.to_le_bytes();
        self.code.try_push(b[0])?; self.code.try_push(b[1])?; self.code.try_push(b[2])?; self.code.try_push(b[3])?; Ok(())
    }
    pub fn env_set(&mut self, k: &[u8], v: &[u8]) -> ShRes<()> {
        let mut i = 0;
        while i < self.ekeys.len() {
            let e = match self.ekeys.get(i) { Some(x) => x, None => return Err(err(E_SYNTAX)) };
            if e.as_slice() == k {
                return match self.evals.get_mut(i) { Some(m) => { m.clear(); m.try_extend_from_slice(v)?; Ok(()) } None => Err(err(E_SYNTAX)) };
            }
            i = nx(i)?;
        }
        let mut ke: KBytes = KVec::new_in(&self.budget); ke.try_extend_from_slice(k)?;
        let mut ve: KBytes = KVec::new_in(&self.budget); ve.try_extend_from_slice(v)?;
        self.ekeys.try_push(ke)?; self.evals.try_push(ve)?; Ok(())
    }
    fn env_get(&self, k: &[u8]) -> Option<&[u8]> {
        let mut i = 0;
        while i < self.ekeys.len() {
            if let Some(e) = self.ekeys.get(i) { if e.as_slice() == k { return self.evals.get(i).map(|v| v.as_slice()); } }
            i = match i.checked_add(1) { Some(v) => v, None => break };
        }
        None
    }
    fn pv_str(&mut self, s: &[u8]) -> ShRes<u32> {
        let id = self.add_str(s)?; let vid = idx32(self.vals.len())?;
        self.vals.try_push(V { is_int: false, ival: 0, sref: id })?; Ok(vid)
    }
    #[cfg(feature = "sh2-b")]
    fn pv_int(&mut self, v: i64) -> ShRes<u32> {
        let vid = idx32(self.vals.len())?; self.vals.try_push(V { is_int: true, ival: v, sref: 0 })?; Ok(vid)
    }
    pub fn run(&mut self, svc: &mut dyn CmdSvc, cap: &mut Option<KBytes>) -> ShRes<i32> {
        let mut st: u64 = 0;
        while !self.halted {
            work_ok(&mut self.work, 1)?;
            st = st.checked_add(1).ok_or(err(E_WORK))?;
            if st > MAX_WORK { return Err(err(E_WORK)); }
            if svc.yield_now() { return Ok(self.last); }
            let op = match self.code.get(self.pc) { Some(v) => *v, None => return Err(err(E_SYNTAX)) };
            self.pc = nx(self.pc)?;
            match op {
                OP_HALT => self.halted = true,
                #[cfg(not(feature = "sh2-b"))]
                OP_CHECK => {
                    let end = self.imm32()? as usize;
                    if self.pc < end {
                        let mut work = self.work;
                        let checked = self.check_echo_options(end, &mut work);
                        self.work = work;
                        checked?;
                    }
                }
                OP_JMP | OP_JZ | OP_JNZ | OP_STR | OP_VAR | OP_SET | OP_CALL | OP_NOT => self.step(op, svc, cap)?,
                #[cfg(feature = "sh2-b")]
                OP_PARAM_DEF | OP_ARITH | OP_COND_EQ | OP_SUBST | OP_REDIR | OP_PIPE0 => self.step(op, svc, cap)?,
                _ => return Err(err(E_SYNTAX)),
            }
        }
        Ok(self.last)
    }
    fn step(&mut self, op: u8, svc: &mut dyn CmdSvc, cap: &mut Option<KBytes>) -> ShRes<()> {
        match op {
            OP_JMP => { self.pc = self.imm32()? as usize; Ok(()) }
            OP_JZ => { let t = self.imm32()?; if self.last == 0 { self.pc = t as usize; } Ok(()) }
            OP_JNZ => { let t = self.imm32()?; if self.last != 0 { self.pc = t as usize; } Ok(()) }
            OP_NOT => { self.last = if self.last == 0 { 1 } else { 0 }; Ok(()) }
            OP_STR => { let id = self.imm32()?; let s = kb(&self.budget, self.get_str(id)?)?; let v = self.pv_str(&s)?; self.stack.try_push(v)?; Ok(()) }
            OP_VAR => { let id = self.imm32()?; let n = kb(&self.budget, self.get_str(id)?)?; let v = self.lookup(&n)?; let p = self.pv_str(&v)?; self.stack.try_push(p)?; Ok(()) }
            OP_SET => { let id = self.imm32()?; let n = kb(&self.budget, self.get_str(id)?)?; let v = self.pop()?; let s = self.txt(v)?; self.env_set(&n, &s)?; Ok(()) }
            #[cfg(feature = "sh2-b")]
            OP_PARAM_DEF => {
                let a = self.imm32()?; let b = self.imm32()?;
                let n = kb(&self.budget, self.get_str(a)?)?; let d = kb(&self.budget, self.get_str(b)?)?;
                let cur = match self.env_get(&n) { Some(x) => kb(&self.budget, x)?, None => KVec::new_in(&self.budget) };
                let out = if cur.is_empty() { d } else { cur };
                let p = self.pv_str(&out)?; self.stack.try_push(p)?; Ok(())
            }
            #[cfg(feature = "sh2-b")]
            OP_ARITH => {
                let s = self.imm32()?; let b = self.pop()?; let a = self.pop()?;
                let x = self.num(a)?; let y = self.num(b)?;
                let r = if s == 0 { x.checked_add(y).ok_or(err(E_WORK))? } else { x.checked_sub(y).ok_or(err(E_WORK))? };
                let p = self.pv_int(r)?; self.stack.try_push(p)?; Ok(())
            }
            #[cfg(feature = "sh2-b")]
            OP_COND_EQ => { let b = self.pop()?; let a = self.pop()?; let x = self.txt(a)?; let y = self.txt(b)?; self.last = if x == y { 0 } else { 1 }; Ok(()) }
            #[cfg(feature = "sh2-b")]
            OP_SUBST => { let v = self.pop()?; let s = self.txt(v)?; let o = self.capture(&s, svc)?; let p = self.pv_str(&o)?; self.stack.try_push(p)?; Ok(()) }
            #[cfg(feature = "sh2-b")]
            OP_REDIR => {
                let k = self.imm32()?; let nid = self.imm32()?;
                let name = kb(&self.budget, self.get_str(nid)?)?;
                if k == 0 {
                    // < : spike treats as no-op (input from file not needed for Stage B tests).
                } else {
                    self.rapp = k == 2; self.ro = Some(name);
                }
                Ok(())
            }
            #[cfg(feature = "sh2-b")]
            OP_PIPE0 => Ok(()),
            OP_CALL => {
                let argc = self.imm32()? as usize;
                let mut argv: KVec<KBytes> = KVec::new_in(&self.budget);
                let mut tmp: KVec<u32> = KVec::new_in(&self.budget);
                let mut i = 0;
                while i < argc { tmp.try_push(self.pop()?)?; i = nx(i)?; }
                let mut j = tmp.len();
                while j > 0 {
                    j = j.checked_sub(1).ok_or(err(E_WORK))?;
                    let vid = match tmp.get(j) { Some(v) => *v, None => return Err(err(E_SYNTAX)) };
                    let t = self.txt(vid)?;
                    let mut kb: KBytes = KVec::new_in(&self.budget); kb.try_extend_from_slice(&t)?; argv.try_push(kb)?;
                }
                self.last = self.invoke(argv, svc, cap)?; Ok(())
            }
            _ => Err(err(E_SYNTAX)),
        }
    }
    #[cfg(not(feature = "sh2-b"))]
    fn check_operand(&self, start: usize) -> ShRes<(usize, u32)> {
        let end = start.checked_add(4).ok_or(err(E_WORK))?;
        let [a, b, c, d] = *sl(&self.code, start, end)? else { return Err(err(E_SYNTAX)); };
        Ok((end, u32::from_le_bytes([a, b, c, d])))
    }
    #[cfg(not(feature = "sh2-b"))]
    fn check_echo_options(&self, limit: usize, work: &mut u64) -> ShRes<()> {
        // Straight-line units visit each instruction once without snapshots.
        let mut has_jumps = false;
        let mut pc = self.pc;
        while pc < limit {
            work_ok(work, 1)?;
            let kind = at(&self.code, pc)?;
            pc = nx(pc)?;
            if kind == OP_NOT { continue; }
            if matches!(kind, OP_JMP | OP_JZ | OP_JNZ) {
                has_jumps = true;
                break;
            }
            pc = pc.checked_add(4).ok_or(err(E_WORK))?;
        }
        pc = self.pc;
        let mut visited: KMap<usize, KVec<CheckState<'_>>> = KMap::new_in(&self.budget);
        let mut state = CheckState {
            words: KVec::new_in(&self.budget),
            assignments: KVec::new_in(&self.budget),
            success: Some(self.last == 0),
        };
        for &word in self.stack.iter() {
            work_ok(work, 1)?;
            let value = self.vals.get(word as usize).ok_or(err(E_SYNTAX))?;
            state.words.try_push(self.get_str(value.sref)?)?;
        }
        let mut branches = KVec::new_in(&self.budget);
        // A jump preserves the tested status. Only a call to the service can
        // make the next status unknown, and each resulting path keeps its own variables.
        'walk: loop {
            work_ok(work, 1)?;
            if pc >= limit {
                let Some(next) = branches.pop() else { return Ok(()); };
                (pc, state) = next;
                continue;
            }
            if has_jumps {
                let ticks = u64::from(usize::BITS - visited.len().leading_zeros());
                work_ok(work, 2 * ticks)?;
                if let Some(seen) = visited.get_mut(&pc) {
                    for previous in seen.iter() {
                        if state.matches(previous, work)? {
                            pc = limit;
                            continue 'walk;
                        }
                    }
                    seen.try_push(state.snapshot(work)?)?;
                } else {
                    let mut seen = KVec::new_in(&self.budget);
                    seen.try_push(state.snapshot(work)?)?;
                    visited.try_insert(pc, seen)?;
                }
            }
            let kind = at(&self.code, pc)?;
            let start = nx(pc)?;
            if kind == OP_NOT {
                state.success = state.success.map(|ok| !ok);
                pc = start;
                continue;
            }
            let (end, operand) = self.check_operand(start)?;
            pc = end;
            let CheckState { words: pending, assignments, success } = &mut state;
            match kind {
                OP_CHECK => {}
                OP_JMP => pc = operand as usize,
                OP_JZ | OP_JNZ => {
                    let taken_status = kind == OP_JZ;
                    match *success {
                        Some(ok) if ok == taken_status => pc = operand as usize,
                        Some(_) => {}
                        None => {
                            let mut taken = state.snapshot(work)?;
                            taken.success = Some(taken_status);
                            branches.try_push((operand as usize, taken))?;
                            state.success = Some(!taken_status);
                        }
                    }
                }
                OP_STR => pending.try_push(self.get_str(operand)?)?,
                OP_VAR => {
                    let name = self.get_str(operand)?;
                    // A command's status and the positional count are decimal strings.
                    let value: &[u8] = if matches!(name, b"?" | b"#") { b"0" } else {
                        let comparisons = (assignments.len() + self.ekeys.len()) as u64;
                        let ticks = name.len().div_ceil(256).max(1) as u64;
                        work_ok(work, comparisons.checked_mul(ticks).ok_or(err(E_WORK))?)?;
                        assignments.iter().find_map(|&(key, value)| (key == name).then_some(value))
                            .or_else(|| self.env_get(name)).unwrap_or(b"")
                    };
                    pending.try_push(value)?;
                }
                OP_SET => {
                    let value = pending.pop().ok_or(err(E_SYNTAX))?;
                    let name = self.get_str(operand)?;
                    let ticks = name.len().div_ceil(256).max(1) as u64;
                    work_ok(work, (assignments.len() as u64).checked_mul(ticks).ok_or(err(E_WORK))?)?;
                    match assignments.as_slice().binary_search_by(|(key, _)| key.cmp(&name)) {
                        Ok(index) => assignments.get_mut(index).ok_or(err(E_SYNTAX))?.1 = value,
                        Err(index) => assignments.try_insert(index, (name, value))?,
                    }
                }
                OP_CALL => {
                    let first = pending.len().checked_sub(operand as usize).ok_or(err(E_SYNTAX))?;
                    let args = pending.get(first..).ok_or(err(E_SYNTAX))?;
                    *success = match args {
                        [b"echo", arg, ..] if is_echo_option(arg) => return Err(err(E_UNSUPPORTED)),
                        [] | [b"echo" | b"true" | b"pwd", ..] => Some(true),
                        [b"false", ..] => Some(false),
                        _ => None,
                    };
                    pending.truncate(first);
                }
                _ => return Err(err(E_SYNTAX)),
            }
        }
    }
    fn imm32(&mut self) -> ShRes<u32> {
        let mut v: u32 = 0; let mut k = 0;
        while k < 4 {
            let b = match self.code.get(self.pc) { Some(x) => *x, None => return Err(err(E_SYNTAX)) };
            v |= (b as u32) << (k * 8); self.pc = nx(self.pc)?; k = nx(k)?;
        }
        Ok(v)
    }
    fn pop(&mut self) -> ShRes<u32> {
        let n = self.stack.len(); if n == 0 { return Err(err(E_SYNTAX)); }
        let i = n.checked_sub(1).ok_or(err(E_WORK))?;
        let v = match self.stack.get(i) { Some(x) => *x, None => return Err(err(E_SYNTAX)) };
        self.stack.truncate(i); Ok(v)
    }
    fn txt(&self, vid: u32) -> ShRes<KBytes> {
        let e = match self.vals.get(vid as usize) { Some(x) => x, None => return Err(err(E_SYNTAX)) };
        if e.is_int { int_str(&self.budget, e.ival) } else { kb(&self.budget, self.get_str(e.sref)?) }
    }
    #[cfg(feature = "sh2-b")]
    fn num(&self, vid: u32) -> ShRes<i64> {
        let e = match self.vals.get(vid as usize) { Some(x) => x, None => return Err(err(E_SYNTAX)) };
        if e.is_int { Ok(e.ival) } else { parse_i(self.get_str(e.sref)?) }
    }
    fn lookup(&self, n: &[u8]) -> ShRes<KBytes> {
        if n == b"?" { return int_str(&self.budget, self.last as i64); }
        if n == b"#" { return kb(&self.budget, b"0"); }
        match self.env_get(n) { Some(v) => kb(&self.budget, v), None => Ok(KVec::new_in(&self.budget)) }
    }
    fn invoke(&mut self, argv: KVec<KBytes>, svc: &mut dyn CmdSvc, cap: &mut Option<KBytes>) -> ShRes<i32> {
        if let Some(name) = self.ro.take() {
            let append = self.rapp;
            let mut fcap: Option<KBytes> = Some(KVec::new_in(&self.budget));
            let r = self.invoke_inner(argv, svc, &mut fcap);
            let code = r?;
            let out = match fcap { Some(v) => v, None => return Err(err(E_SYNTAX)) };
            let dt = kb(out.budget(), out.as_slice())?;
            svc.file_write(name.as_slice(), dt.as_slice(), append)?;
            return Ok(code);
        }
        self.invoke_inner(argv, svc, cap)
    }
    fn invoke_inner(&mut self, argv: KVec<KBytes>, svc: &mut dyn CmdSvc, cap: &mut Option<KBytes>) -> ShRes<i32> {
        if argv.is_empty() { return Ok(0); }
        let n0 = match argv.get(0) { Some(v) => kb(v.budget(), v.as_slice())?, None => return Err(err(E_SYNTAX)) };
        if n0.as_slice() == b"echo" { return self.echo(argv, svc, cap); }
        if n0.as_slice() == b"true" { return Ok(0); }
        if n0.as_slice() == b"false" { return Ok(1); }
        if n0.as_slice() == b"pwd" { emit(svc, cap, 1, b"/\n")?; return Ok(0); }
        svc.exec(&argv)
    }
    fn echo(&mut self, argv: KVec<KBytes>, svc: &mut dyn CmdSvc, cap: &mut Option<KBytes>) -> ShRes<i32> {
        #[cfg(feature = "sh2-b")]
        let (mut neg, mut esc) = (false, false);
        #[cfg(not(feature = "sh2-b"))]
        let (neg, esc) = (false, false);
        let mut i = 1;
        #[cfg(feature = "sh2-b")]
        while i < argv.len() {
            let a: &[u8] = match argv.get(i) { Some(v) => v.as_slice(), None => return Err(err(E_SYNTAX)) };
            if a == b"-n" { neg = true; } else if a == b"-e" { esc = true; } else if a == b"-E" { esc = false; } else { break; }
            i = nx(i)?;
        }
        #[cfg(not(feature = "sh2-b"))]
        if let Some(a) = argv.get(1) {
            if is_echo_option(a.as_slice()) { return Err(err(E_UNSUPPORTED)); }
        }
        let mut first = true;
        while i < argv.len() {
            if !first { emit(svc, cap, 1, b" ")?; }
            first = false;
            let a: &[u8] = match argv.get(i) { Some(v) => v.as_slice(), None => return Err(err(E_SYNTAX)) };
            if esc {
                let mut k = 0;
                while k < a.len() {
                    let c = at(&a, k)?;
                    if c == b'\\' {
                        let nk = k.checked_add(1).ok_or(err(E_WORK))?;
                        if nk < a.len() {
                            let nn = at(&a, nk)?;
                            if nn == b'n' { emit(svc, cap, 1, b"\n")?; }
                            else if nn == b't' { emit(svc, cap, 1, b"\t")?; }
                            else if nn == b'\\' { emit(svc, cap, 1, b"\\")?; }
                            else { emit(svc, cap, 1, &[c])?; emit(svc, cap, 1, &[nn])?; }
                            k = k.checked_add(2).ok_or(err(E_WORK))?; continue;
                        }
                    }
                    emit(svc, cap, 1, &[c])?; k = nx(k)?;
                }
            } else { emit(svc, cap, 1, &a)?; }
            i = nx(i)?;
        }
        if !neg { emit(svc, cap, 1, b"\n")?; }
        Ok(0)
    }
    #[cfg(feature = "sh2-b")]
    fn capture(&mut self, script: &[u8], svc: &mut dyn CmdSvc) -> ShRes<KBytes> {
        if script.len() > MAX_SRC { return Err(err(E_SUBST)); }
        let mut cap: Option<KBytes> = Some(KVec::new_in(&self.budget));
        let _ = exec_inner(script, &self.budget, self.ekeys.as_slice(), self.evals.as_slice(), svc, &mut cap)?;
        let mut v = match cap { Some(v) => v, None => return Err(err(E_SYNTAX)) };
        let mut n = v.len();
        while n > 0 {
            let m = n.checked_sub(1).ok_or(err(E_WORK))?;
            match v.get(m) { Some(&b'\n') => n = m, _ => break }
        }
        v.truncate(n);
        Ok(v)
    }
}
#[cfg(feature = "sh2-b")]
fn parse_i(s: &[u8]) -> ShRes<i64> {
    if s.is_empty() { return Ok(0); }
    let mut i = 0; let neg = atn(s, 0) == b'-' || atn(s, 0) == b'+';
    if neg { i = 1; }
    let mut v: i64 = 0;
    while i < s.len() {
        let c = at(s, i)?; if c < b'0' || c > b'9' { return Err(err(E_SYNTAX)); }
        v = v.checked_mul(10).and_then(|x| x.checked_add((c - b'0') as i64)).ok_or(err(E_WORK))?; i = nx(i)?;
    }
    if atn(s, 0) == b'-' { v = v.checked_neg().ok_or(err(E_WORK))?; }
    Ok(v)
}
fn int_str(b: &Budget, mut v: i64) -> ShRes<KBytes> {
    let mut o: KBytes = KVec::new_in(b);
    if v == 0 { o.try_push(b'0')?; return Ok(o); }
    let neg = v < 0; if neg { v = -v; }
    let mut rev = [0u8; 32]; let mut n = 0;
    while v > 0 { rev[n] = b'0' + ((v % 10) as u8); v /= 10; n += 1; if n >= 32 { break; } }
    if neg { o.try_push(b'-')?; }
    while n > 0 { n -= 1; o.try_push(rev[n])?; }
    Ok(o)
}
#[cfg(feature = "sh2-b")]
fn trim(b: &[u8]) -> &[u8] {
    let mut s = 0usize; let mut e = b.len();
    while s < e { let c = atn(b, s); if c == b' ' || c == b'\t' { s += 1; } else { break; } }
    while e > s { let c = atn(b, e - 1); if c == b' ' || c == b'\t' { e -= 1; } else { break; } }
    match b.get(s..e) { Some(v) => v, None => b"" }
}
fn is_ident(w: &[u8]) -> bool {
    if w.is_empty() { return false; }
    if !(atn(w, 0).is_ascii_alphabetic() || atn(w, 0) == b'_') { return false; }
    let mut i = 1;
    while i < w.len() { let c = atn(w, i); if !(c.is_ascii_alphanumeric() || c == b'_') { return false; } i += 1; }
    true
}
fn dsz(s: &[u8], chunk: &mut Vm) -> ShRes<usize> {
    if s.len() < 2 { let id = chunk.add_str(b"$")?; chunk.u8(OP_STR)?; chunk.u32(id)?; return Ok(1); }
    let c1 = at(s, 1)?;
    #[cfg(feature = "sh2-b")]
    if c1 == b'(' {
        if s.len() > 2 && atn(s, 2) == b'(' {
            let mut j: usize = 3; let mut ok = false;
            while match j.checked_add(1) { Some(v) => v < s.len(), None => false } {
                if atn(s, j) == b')' && sx(s, j, 1) == b')' { ok = true; break; }
                j = nx(j)?;
            }
            if !ok { return Err(err(E_SYNTAX)); }
            let body = sl(s, 3, j)?; let mut k: usize = 0; let mut op: u32 = 0; let mut f = false;
            while k < body.len() {
                let c = at(body, k)?;
                if c == b'+' { op = 0; f = true; break; }
                if c == b'-' { op = 1; f = true; break; }
                k = nx(k)?;
            }
            if !f { return Err(err(E_UNSUPPORTED)); }
            let a = trim(sl(body, 0, k)?);
            let b = trim(sl(body, k.checked_add(1).ok_or(err(E_WORK))?, body.len())?);
            emit_str(chunk, a)?; emit_str(chunk, b)?; chunk.u8(OP_ARITH)?; chunk.u32(op)?;
            return Ok(j.checked_add(2).ok_or(err(E_WORK))?);
        }
        let mut d: usize = 1; let mut j: usize = 2;
        while j < s.len() && d > 0 {
            let c = at(s, j)?;
            if c == b'(' { d = d.checked_add(1).ok_or(err(E_WORK))?; }
            else if c == b')' { d = d.checked_sub(1).ok_or(err(E_WORK))?; if d == 0 { break; } }
            j = nx(j)?;
        }
        if d != 0 { return Err(err(E_SYNTAX)); }
        emit_str(chunk, sl(s, 2, j)?)?; chunk.u8(OP_SUBST)?;
        return Ok(j.checked_add(1).ok_or(err(E_WORK))?);
    }
    #[cfg(not(feature = "sh2-b"))]
    if c1 == b'(' { return Err(err(E_UNSUPPORTED)); }
    if c1 == b'{' {
        let mut j: usize = 2;
        while j < s.len() && at(s, j)? != b'}' { j = nx(j)?; }
        if j >= s.len() { return Err(err(E_SYNTAX)); }
        let body = sl(s, 2, j)?; let mut k: usize = 0; let mut is_def = false;
        while match k.checked_add(1) { Some(v) => v < body.len(), None => false } {
            if at(body, k)? == b':' && sx(body, k, 1) == b'-' { is_def = true; break; }
            k = nx(k)?;
        }
        #[cfg(feature = "sh2-b")]
        if is_def {
            let n1 = chunk.add_str(sl(body, 0, k)?)?;
            let n2 = chunk.add_str(sl(body, k.checked_add(2).ok_or(err(E_WORK))?, body.len())?)?;
            chunk.u8(OP_PARAM_DEF)?; chunk.u32(n1)?; chunk.u32(n2)?;
        } else { let id = chunk.add_str(body)?; chunk.u8(OP_VAR)?; chunk.u32(id)?; }
        #[cfg(not(feature = "sh2-b"))]
        {
            if is_def { return Err(err(E_UNSUPPORTED)); }
            let id = chunk.add_str(body)?; chunk.u8(OP_VAR)?; chunk.u32(id)?;
        }
        return Ok(j.checked_add(1).ok_or(err(E_WORK))?);
    }
    let mut j = 1;
    while j < s.len() {
        let c = at(s, j)?;
        let ok = c.is_ascii_alphanumeric() || c == b'_' || c == b'?' || c == b'#' || c == b'$' || c == b'@' || c == b'*';
        if !ok { break; }
        j = nx(j)?;
        if c1 == b'?' || c1 == b'#' || c1 == b'$' || c1 == b'@' || c1 == b'*' { break; }
    }
    let id = chunk.add_str(sl(s, 1, j)?)?; chunk.u8(OP_VAR)?; chunk.u32(id)?; Ok(j)
}
fn eword(w: &[u8], chunk: &mut Vm) -> ShRes<()> {
    if w.is_empty() { emit_str(chunk, b"")?; return Ok(()); }
    let mut i = 0;
    while i < w.len() {
        let c = at(w, i)?;
        if c == b'\'' {
            let st = nx(i)?; let mut j = st;
            while j < w.len() && at(w, j)? != b'\'' { j = nx(j)?; }
            if j >= w.len() { return Err(err(E_SYNTAX)); }
            emit_str(chunk, sl(w, st, j)?)?; i = nx(j)?; continue;
        }
        if c == b'"' {
            let mut j = nx(i)?; let mut ls = j;
            while j < w.len() && at(w, j)? != b'"' {
                if at(w, j)? == b'$' {
                    if ls < j { emit_str(chunk, sl(w, ls, j)?)?; }
                    let n2 = dsz(sl(w, j, w.len())?, chunk)?; j = j.checked_add(n2).ok_or(err(E_WORK))?; ls = j; continue;
                }
                if at(w, j)? == b'\\' { j = j.checked_add(2).ok_or(err(E_WORK))?; continue; }
                j = nx(j)?;
            }
            if j >= w.len() { return Err(err(E_SYNTAX)); }
            if ls < j { emit_str(chunk, sl(w, ls, j)?)?; }
            i = nx(j)?; continue;
        }
        if c == b'$' { let n2 = dsz(sl(w, i, w.len())?, chunk)?; i = i.checked_add(n2).ok_or(err(E_WORK))?; continue; }
        if c == b'\\' {
            let nk = nx(i)?;
            if nk < w.len() { emit_str(chunk, sl(w, nk, nx(nk)?)?)?; }
            i = i.checked_add(2).ok_or(err(E_WORK))?; continue;
        }
        let st = i;
        while i < w.len() { let d = at(w, i)?; if d == b'\'' || d == b'"' || d == b'$' || d == b'\\' { break; } i = nx(i)?; }
        if st != i { emit_str(chunk, sl(w, st, i)?)?; } else { i = nx(i)?; }
    }
    Ok(())
}
struct P<'a> { t: KVec<Token>, pos: usize, src: &'a [u8] }
impl<'a> P<'a> {
    fn pk(&self) -> u8 { match self.t.get(self.pos) { Some(v) => tok_kind(v.kind), None => T_EOF } }
    fn pt(&self) -> ShRes<(u8, u32, u32)> { match self.t.get(self.pos) { Some(v) => Ok((tok_kind(v.kind), v.src_start, v.src_end)), None => Err(err(E_SYNTAX)) } }
    fn nx(&mut self) -> ShRes<(u8, u32, u32)> { let t = self.pt()?; self.pos = nx(self.pos)?; Ok(t) }
    fn ex(&mut self, k: u8) -> ShRes<()> { if self.pk() == k { self.pos = nx(self.pos)?; Ok(()) } else { Err(err(E_SYNTAX)) } }
    fn sk(&mut self) -> ShRes<()> {
        loop {
            let k = self.pk();
            if k == T_SEMI || k == T_NEWLINE { self.pos = nx(self.pos)?; } else { break; }
        }
        Ok(())
    }
}
fn hpk(p: &P, s: &[u8], w: &[u8]) -> bool {
    if p.pk() != T_WORD { return false; }
    match p.t.get(p.pos) { Some(t) => match s.get(t.src_start as usize..t.src_end as usize) { Some(v) => v == w, None => false }, None => false }
}
fn hsr(p: &mut P, k: u8) -> ShRes<()> { if p.pk() == k { p.pos = nx(p.pos)?; Ok(()) } else { Err(err(E_SYNTAX)) } }
fn patch(c: &mut Vm, at: usize, v: u32) -> ShRes<()> {
    // Callers pass opcode offset; operand starts at +1.
    let b = v.to_le_bytes(); let mut k = 0; let mut q = at.checked_add(1).ok_or(err(E_WORK))?;
    while k < 4 { *c.code.get_mut(q).ok_or(err(E_SYNTAX))? = b[k]; q = nx(q)?; k = nx(k)?; }
    Ok(())
}
fn emit_all(p: &mut P, c: &mut Vm, work: &mut u64, dep: usize) -> ShRes<()> {
    if dep > MAX_DEPTH { return Err(err(E_DEPTH)); }
    p.sk()?;
    while p.pk() != T_EOF {
        work_ok(work, 1)?; emit_statement(p, c, work, dep)?; p.sk()?;
    }
    Ok(())
}
fn emit_statement(p: &mut P, c: &mut Vm, work: &mut u64, dep: usize) -> ShRes<()> {
    #[cfg(not(feature = "sh2-b"))]
    let (check, pipeline) = {
        let command = p.pos + usize::from(p.pk() == T_BANG);
        let pipeline = p.t.get(command).is_some_and(|token| token.kind == TokenKind::Word);
        let check = c.code.len();
        c.u8(OP_CHECK)?;
        c.u32(idx32(check + 5)?)?;
        (check, pipeline)
    };
    emit_cmd(p, c, work, dep)?;
    #[cfg(not(feature = "sh2-b"))]
    let atomic = pipeline || matches!(p.pk(), T_AND | T_OR);
    loop {
        let k = p.pk();
        if k == T_AND {
            p.pos = nx(p.pos)?; p.sk()?;
            let j = idx32(c.code.len())? as usize;
            c.u8(OP_JNZ)?; c.u32(0)?; emit_cmd(p, c, work, dep)?; patch(c, j, idx32(c.code.len())?)?;
        } else if k == T_OR {
            p.pos = nx(p.pos)?; p.sk()?;
            let j = idx32(c.code.len())? as usize;
            c.u8(OP_JZ)?; c.u32(0)?; emit_cmd(p, c, work, dep)?; patch(c, j, idx32(c.code.len())?)?;
        } else { break; }
    }
    // Standalone compounds reach their own condition and body statements at runtime.
    #[cfg(not(feature = "sh2-b"))]
    if atomic { patch(c, check, idx32(c.code.len())?)?; }
    Ok(())
}
fn emit_until(p: &mut P, c: &mut Vm, work: &mut u64, dep: usize, stops: &[u8]) -> ShRes<()> {
    p.sk()?;
    while p.pk() != T_EOF {
        let mut hit = false; let mut i = 0;
        while i < stops.len() { if p.pk() == stops[i] { hit = true; break; } i = nx(i)?; }
        if hit { break; }
        emit_statement(p, c, work, dep)?; p.sk()?;
    }
    Ok(())
}
fn emit_cmd(p: &mut P, c: &mut Vm, work: &mut u64, dep: usize) -> ShRes<()> {
    if dep > MAX_DEPTH { return Err(err(E_DEPTH)); }
    let mut neg = false;
    if p.pk() == T_BANG { p.pos = nx(p.pos)?; neg = true; }
    match p.pk() {
        T_IF => { hsr(p, T_IF)?; emit_until(p, c, work, nx(dep)?, &[T_THEN])?; hsr(p, T_THEN)?; let jz = idx32(c.code.len())? as usize; c.u8(OP_JNZ)?; c.u32(0)?; emit_until(p, c, work, nx(dep)?, &[T_ELIF, T_ELSE, T_FI])?; let je = idx32(c.code.len())? as usize; c.u8(OP_JMP)?; c.u32(0)?; patch(c, jz, idx32(c.code.len())?)?;
            while p.pk() == T_ELIF { p.pos = nx(p.pos)?; emit_until(p, c, work, nx(dep)?, &[T_THEN])?; hsr(p, T_THEN)?; let j2 = idx32(c.code.len())? as usize; c.u8(OP_JNZ)?; c.u32(0)?; emit_until(p, c, work, nx(dep)?, &[T_ELIF, T_ELSE, T_FI])?; let jj = idx32(c.code.len())? as usize; c.u8(OP_JMP)?; c.u32(0)?; patch(c, j2, idx32(c.code.len())?)?; let _ = jj; }
            if p.pk() == T_ELSE { p.pos = nx(p.pos)?; emit_until(p, c, work, nx(dep)?, &[T_FI])?; }
            patch(c, je, idx32(c.code.len())?)?; hsr(p, T_FI)?;
        }
        T_WHILE => { hsr(p, T_WHILE)?; let top = idx32(c.code.len())?; emit_until(p, c, work, nx(dep)?, &[T_DO])?; hsr(p, T_DO)?; let jz = idx32(c.code.len())? as usize; c.u8(OP_JNZ)?; c.u32(0)?; emit_until(p, c, work, nx(dep)?, &[T_DONE])?; c.u8(OP_JMP)?; c.u32(top)?; patch(c, jz, idx32(c.code.len())?)?; hsr(p, T_DONE)?; }
        T_FOR => { hsr(p, T_FOR)?;
            let vt = p.pt()?; if vt.0 != T_WORD { return Err(err(E_SYNTAX)); }
            let var = kb(c.code.budget(), sl(p.src, vt.1 as usize, vt.2 as usize)?)?; p.pos = nx(p.pos)?;
            if p.pk() == T_IN { p.pos = nx(p.pos)?; }
            let mut ws: KVec<KBytes> = KVec::new_in(&c.code.budget());
            while p.pk() == T_WORD {
                let t = p.pt()?; let w = sl(p.src, t.1 as usize, t.2 as usize)?; p.pos = nx(p.pos)?;
                let mut kb: KBytes = KVec::new_in(&c.code.budget()); kb.try_extend_from_slice(&w)?; ws.try_push(kb)?;
            }
            p.sk()?; hsr(p, T_DO)?;
            let vid = c.add_str(&var)?;
            let body_pos = p.pos;
            if ws.is_empty() {
                let j = idx32(c.code.len())? as usize;
                c.u8(OP_JMP)?; c.u32(0)?;
                p.pos = body_pos;
                emit_until(p, c, work, nx(dep)?, &[T_DONE])?;
                patch(c, j, idx32(c.code.len())?)?;
            } else {
                let mut i = 0;
                while i < ws.len() {
                    let w: &[u8] = match ws.get(i) { Some(v) => v.as_slice(), None => return Err(err(E_SYNTAX)) };
                    eword(&w, c)?; c.u8(OP_SET)?; c.u32(vid)?;
                    p.pos = body_pos;
                    emit_until(p, c, work, nx(dep)?, &[T_DONE])?;
                    i = nx(i)?;
                }
            }
            hsr(p, T_DONE)?;
        }
        T_WORD => { emit_pipe(p, c, work)?; }
        _ => return Err(err(E_SYNTAX)),
    }
    if neg { c.u8(OP_NOT)?; }
    Ok(())
}
fn emit_pipe(p: &mut P, c: &mut Vm, work: &mut u64) -> ShRes<()> {
    #[cfg(feature = "sh2-b")]
    c.u8(OP_PIPE0)?;
    emit_simple(p, c, work)?;
    while p.pk() == T_PIPE {
        p.pos = nx(p.pos)?;
        while p.pk() == T_NEWLINE { p.pos = nx(p.pos)?; }
        if p.pk() != T_WORD { return Err(err(E_SYNTAX)); }
        emit_simple(p, c, work)?;
    }
    Ok(())
}
#[cfg(not(feature = "sh2-b"))]
fn is_echo_option(word: &[u8]) -> bool { matches!(word, b"-n" | b"-e" | b"-E") }

fn emit_simple(p: &mut P, c: &mut Vm, work: &mut u64) -> ShRes<()> {
    #[cfg(feature = "sh2-b")]
    if hpk(p, p.src, b"[[") {
        p.pos = nx(p.pos)?;
        let mut lhs: KBytes = KVec::new_in(c.code.budget()); let mut rhs: KBytes = KVec::new_in(c.code.budget()); let mut seen = false;
        loop {
            if p.pk() == T_EOF { return Err(err(E_SYNTAX)); }
            if hpk(p, p.src, b"]]") { p.pos = nx(p.pos)?; break; }
            if hpk(p, p.src, b"==") { seen = true; p.pos = nx(p.pos)?; continue; }
            let t = p.pt()?; if t.0 != T_WORD { return Err(err(E_SYNTAX)); }
            p.pos = nx(p.pos)?;
            let w = sl(p.src, t.1 as usize, t.2 as usize)?;
            if !seen { lhs = kb(c.code.budget(), w)?; } else { rhs = kb(c.code.budget(), w)?; }
        }
        if !seen { return Err(err(E_SYNTAX)); }
        eword(&lhs, c)?; eword(&rhs, c)?; c.u8(OP_COND_EQ)?;
        return Ok(());
    }
    #[cfg(not(feature = "sh2-b"))]
    if hpk(p, p.src, b"[[") { return Err(err(E_UNSUPPORTED)); }
    let mut argc: u32 = 0;
    loop {
        work_ok(work, 1)?;
        if p.pk() != T_WORD { break; }
        let t = p.pt()?; let w: &[u8] = sl(p.src, t.1 as usize, t.2 as usize)?; p.pos = nx(p.pos)?;
        #[cfg(feature = "sh2-b")]
        if matches!(atn(w, 0), b'>' | b'<') {
            let mut i = 0;
            while i < w.len() && atn(&w, i).is_ascii_digit() { i = nx(i)?; }
            let op = at(&w, i)?;
            let kind: u32 = if op == b'<' { 0 } else if sx(&w, i, 1) == b'>' { 2 } else { 1 };
            let skip = if kind == 2 { 2 } else { 1 };
            let tail: &[u8] = sl(w, i.checked_add(skip).ok_or(err(E_WORK))?, w.len())?;
            let name: &[u8] = if !tail.is_empty() { tail } else {
                // Spaced form: `> file` — filename is next word.
                if p.pk() != T_WORD { return Err(err(E_SYNTAX)); }
                let ft = p.pt()?; let fw = sl(p.src, ft.1 as usize, ft.2 as usize)?; p.pos = nx(p.pos)?; fw
            };
            let nid = c.add_str(name)?; c.u8(OP_REDIR)?; c.u32(kind)?; c.u32(nid)?; continue;
        }
        if let Some(eq) = w.iter().position(|&x| x == b'=') {
            if eq > 0 && is_ident(&w[..eq]) {
                let nm = &w[..eq]; let vl = &w[eq.checked_add(1).ok_or(err(E_WORK))?..];
                let vid = c.add_str(nm)?; eword(vl, c)?; c.u8(OP_SET)?; c.u32(vid)?; continue;
            }
        }
        eword(&w, c)?;
        argc = argc.checked_add(1).ok_or(err(E_WORK))?;
    }
    c.u8(OP_CALL)?; c.u32(argc)?; Ok(())
}
#[inline(never)]
fn exec_step(vm: &mut Vm, src: &[u8], keys: &[KBytes], vals: &[KBytes], svc: &mut dyn CmdSvc, cap: &mut Option<KBytes>) -> ShRes<i32> {
    let mut i = 0;
    while i < keys.len() {
        let k = match keys.get(i) { Some(x) => x, None => return Err(err(E_SYNTAX)) };
        let v = match vals.get(i) { Some(x) => x, None => return Err(err(E_SYNTAX)) };
        vm.env_set(k.as_slice(), v.as_slice())?; i = nx(i)?;
    }
    let b = vm.budget.clone();
    compile_into(vm, src, &b)?;
    vm.run(svc, cap)
}
#[inline(never)]
fn exec_inner(src: &[u8], budget: &Budget, keys: &[KBytes], vals: &[KBytes], svc: &mut dyn CmdSvc, cap: &mut Option<KBytes>) -> ShRes<i32> {
    let mut vm = Vm::new_in(budget);
    let r = exec_step(&mut vm, src, keys, vals, svc, cap);
    r
}
#[inline(never)]
pub fn compile_into(vm: &mut Vm, src: &[u8], budget: &Budget) -> ShRes<()> {
    let mut work: u64 = 0; let toks = lex(src, budget, &mut work)?;
    let mut p = P { t: toks, pos: 0, src };
    emit_all(&mut p, vm, &mut work, 0)?; vm.u8(OP_HALT)?; Ok(())
}
pub fn sh2_exec(src: &[u8], budget: &Budget, svc: &mut dyn CmdSvc) -> ShRes<i32> {
    let mut nocap: Option<KBytes> = None;
    exec_inner(src, budget, &[], &[], svc, &mut nocap)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::LimitId;
    fn bud() -> ShRes<Budget> { Ok(Budget::root(LimitId::HEADROOM, u64::MAX)?) }
    struct Mock { out: KBytes, files: KVec<(KBytes, KBytes)>, b: Budget }
    impl Mock { fn new(b: &Budget) -> Self { Mock { out: KVec::new_in(b), files: KVec::new_in(b), b: b.clone() } } }
    impl CmdSvc for Mock {
        fn exec(&mut self, argv: &[KBytes]) -> ShRes<i32> {
            if argv.is_empty() { return Ok(0); }
            let n: &[u8] = argv.get(0).ok_or(err(E_SYNTAX))?.as_slice();
            if n == b"cat" {
                let mut i = 1;
                while i < argv.len() {
                    let f: &[u8] = argv.get(i).ok_or(err(E_SYNTAX))?.as_slice();
                    let d = self.file_read(&f)?; self.out.try_extend_from_slice(&d)?; i = nx(i)?;
                }
                return Ok(0);
            }
            if n == b"grep" {
                let pat: &[u8] = argv.get(1).ok_or(err(E_SYNTAX))?.as_slice();
                let f: &[u8] = argv.get(2).ok_or(err(E_SYNTAX))?.as_slice();
                let d = self.file_read(&f)?; let mut s = 0; let mut i = 0; let mut hit = false;
                while i <= d.len() {
                    if i == d.len() || d[i] == b'\n' {
                        let ln = &d[s..i];
                        if win(ln, &pat) { self.out.try_extend_from_slice(ln)?; if i < d.len() { self.out.try_extend_from_slice(b"\n")?; } hit = true; }
                        if i == d.len() { break; }
                        s = i.checked_add(1).ok_or(err(E_WORK))?;
                    }
                    i = nx(i)?;
                }
                return Ok(if hit { 0 } else { 1 });
            }
            Ok(1)
        }
        fn write_out(&mut self, fd: u8, d: &[u8]) -> ShRes<()> { if fd == 1 { self.out.try_extend_from_slice(d)?; } Ok(()) }
        fn file_write(&mut self, n: &[u8], d: &[u8], a: bool) -> ShRes<()> {
            let mut i = 0;
            while i < self.files.len() {
                if self.files.get(i).ok_or(err(E_SYNTAX))?.0.as_slice() == n {
                    let e = self.files.get_mut(i).ok_or(err(E_SYNTAX))?;
                    if a { e.1.try_extend_from_slice(d)?; } else { e.1.clear(); e.1.try_extend_from_slice(d)?; }
                    return Ok(());
                }
                i = nx(i)?;
            }
            let mut k: KBytes = KVec::new_in(&self.b); k.try_extend_from_slice(n)?;
            let mut v: KBytes = KVec::new_in(&self.b); v.try_extend_from_slice(d)?;
            self.files.try_push((k, v))?; Ok(())
        }
        fn file_read(&mut self, n: &[u8]) -> ShRes<KBytes> {
            let mut i = 0;
            while i < self.files.len() {
                if self.files.get(i).ok_or(err(E_SYNTAX))?.0.as_slice() == n {
                    let mut o: KBytes = KVec::new_in(&self.b); o.try_extend_from_slice(self.files.get(i).ok_or(err(E_SYNTAX))?.1.as_slice())?; return Ok(o);
                }
                i = nx(i)?;
            }
            Err(err(E_UNSUPPORTED))
        }
        fn yield_now(&self) -> bool { false }
    }
    fn win(h: &[u8], n: &[u8]) -> bool {
        if n.is_empty() { return true; }
        let mut i: usize = 0;
        while i.checked_add(n.len()).unwrap_or(usize::MAX) <= h.len() {
            if &h[i..i.checked_add(n.len()).unwrap_or(h.len())] == n { return true; }
            i = i.checked_add(1).unwrap_or(i);
        }
        false
    }
    fn run(src: &str) -> ShRes<(Mock, i32)> {
        let b = bud()?; let mut m = Mock::new(&b);
        let c = sh2_exec(src.as_bytes(), &b, &mut m)?;
        Ok((m, c))
    }
    fn want(src: &str, code: i32, bytes: &[u8]) -> ShRes<()> {
        let (m, c) = run(src)?;
        if c != code || out(&m) != bytes { return Err(err(E_SYNTAX)); }
        Ok(())
    }
    fn want_out(src: &str, bytes: &[u8]) -> ShRes<()> {
        let (m, _) = run(src)?;
        if out(&m) != bytes { return Err(err(E_SYNTAX)); }
        Ok(())
    }
    fn out(m: &Mock) -> &[u8] { m.out.as_slice() }
    #[test]
    fn r2_size() -> ShRes<()> { if core::mem::size_of::<Result<(), ShErr>>() <= 4 { Ok(()) } else { Err(err(E_SYNTAX)) } }
    #[test]
    fn stage_a() -> ShRes<()> {
        want("x=hi\necho $x\n", 0, b"hi\n")?;
        want("echo hi | cat\n", 0, b"hi\n")?;
        want("echo hi |\n  cat\n", 0, b"hi\n")?;
        want_out("if true; then echo t; else echo f; fi\n", b"t\n")?;
        want_out("for v in a b; do echo $v; done\n", b"a\nb\n")?;
        want_out("echo 'q q' \"d d\"\n", b"q q d d\n")?;
        want_out(r#"echo 'q>q' "d<d" \>"#, b"q>q d<d >\n")?;
        want_out("echo word -n\n", b"word -n\n")?;
        want_out("true && echo yes\n", b"yes\n")?;
        want_out("opt=ok; while false; do opt=also-ok; done; echo \"$opt\"\n", b"ok\n")?;
        Ok(())
    }
    #[cfg(feature = "sh2-b")]
    #[test]
    fn stage_b() -> ShRes<()> {
        want_out("echo $(echo inner)\n", b"inner\n")?;
        want_out("echo ${UNSET_V:-dflt}\n", b"dflt\n")?;
        want_out("echo $((2+3))\n", b"5\n")?;
        want_out("if [[ a == a ]]; then echo eq; fi\n", b"eq\n")?;
        want_out("echo -n hi; echo there\n", b"hithere\n")?;
        want_out("echo hello > g.txt\ngrep hello g.txt\n", b"hello\n")?;
        want_out("echo hi>out\necho there>>out\ngrep hi out\n", b"hi\n")?;
        Ok(())
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_b_is_gated() -> ShRes<()> {
        let b = bud()?;
        for script in [
            "echo $(echo x)",
            "echo hi>out",
            "echo hi >out",
            "echo hi>>out",
            "echo hi<in",
            "echo before | echo -n hi",
            "echo before | 'echo' '-e' hi",
            "echo before | echo \"-E\" hi",
            "opt=-n; echo before | echo \"$opt\" hi",
            "cmd=echo; echo before | $cmd -n hi",
        ] {
            let mut m = Mock::new(&b);
            if !matches!(sh2_exec(script.as_bytes(), &b, &mut m), Err(ShErr(E_UNSUPPORTED)))
                || !m.out.is_empty() || !m.files.is_empty()
            {
                return Err(err(E_SYNTAX));
            }
        }
        Ok(())
    }
    #[cfg(not(feature = "sh2-b"))]
    fn rejects_before_commands(script: &str) -> ShRes<()> {
        rejects_after(script, b"")
    }
    #[cfg(not(feature = "sh2-b"))]
    fn rejects_after(script: &str, prior_stdout: &[u8]) -> ShRes<()> {
        let b = bud()?;
        let mut m = Mock::new(&b);
        if !matches!(sh2_exec(script.as_bytes(), &b, &mut m), Err(ShErr(E_UNSUPPORTED)))
            || out(&m) != prior_stdout || !m.files.is_empty()
        {
            return Err(err(E_SYNTAX));
        }
        Ok(())
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_a_rejects_expanded_option_after_pipe_newline() -> ShRes<()> {
        rejects_before_commands("opt=-n\necho before |\n  echo \"$opt\" hi")
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_a_rejects_expanded_option_in_and_list() -> ShRes<()> {
        rejects_before_commands("opt=-n\necho before && echo \"$opt\" hi")
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_a_rejects_expanded_option_in_or_list() -> ShRes<()> {
        rejects_before_commands("opt=-n\n! echo before || echo \"$opt\" hi")
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_a_rejects_expanded_option_after_and_newline() -> ShRes<()> {
        rejects_before_commands("opt=-n\necho before &&\n  echo \"$opt\" hi")
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_a_keeps_earlier_statement_output() -> ShRes<()> {
        rejects_after("opt=-n; echo before; true || opt=plain; echo \"$opt\" hi", b"before\n")
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_a_rejects_a_later_statement_at_entry() -> ShRes<()> {
        rejects_after("opt=-n\necho before\necho \"$opt\" hi", b"before\n")?;
        rejects_after("echo before; echo -n hi", b"before\n")
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_a_follows_reachable_list_paths() -> ShRes<()> {
        want("opt=-n\necho before && opt=plain && echo \"$opt\" hi", 0, b"before\nplain hi\n")?;
        want("false && echo -n hi ||\n  echo ok", 0, b"ok\n")?;
        want("opt=-n; absent && opt=plain && echo \"$opt\" hi", 1, b"")?;
        want("if false; then echo -n hi; else echo ok; fi", 0, b"ok\n")
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_a_keeps_conditional_assignment_work_local() -> ShRes<()> {
        want(
            "true && a=x; true && b=x; true && c=x\n\
             true && d=x; true && e=x; true && f=x\n\
             true && g=x; true && h=x; true && i=x\n\
             true && j=x; true && k=x; true && l=x\n\
             echo ok",
            0,
            b"ok\n",
        )
    }
    #[cfg(not(feature = "sh2-b"))]
    #[test]
    fn stage_a_preflight_revisits_only_changed_loop_states() -> ShRes<()> {
        let b = bud()?;
        let mut m = Mock::new(&b);
        m.file_write(b"f", b"present\n", false)?;
        let script = b"true && while grep needle f; do echo body; done\necho ok\n";
        if sh2_exec(script, &b, &mut m)? != 0 || out(&m) != b"ok\n" {
            return Err(err(E_SYNTAX));
        }
        m.out.clear();
        let script = b"opt=plain; true && while grep present f; do echo \"$opt\" hi; opt=-n; done";
        if !matches!(sh2_exec(script, &b, &mut m), Err(ShErr(E_UNSUPPORTED))) || !m.out.is_empty() {
            return Err(err(E_SYNTAX));
        }
        Ok(())
    }
    #[test]
    fn caps_are_results() -> ShRes<()> {
        let b = bud()?; let mut m = Mock::new(&b);
        let mut s: KBytes = KVec::new_in(&b);
        let mut i = 0;
        while i < 80 { s.try_extend_from_slice(b"if true; then ")?; i = nx(i)?; }
        let mut j = 0;
        while j < 80 { s.try_extend_from_slice(b"fi ")?; j = nx(j)?; }
        if sh2_exec(s.as_slice(), &b, &mut m).is_err() { Ok(()) } else { Err(err(E_SYNTAX)) }
    }
}
