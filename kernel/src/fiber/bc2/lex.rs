//! Incremental shell lexer preserving its input cursor across polls.
//! Each step scans at most SCAN_STEP bytes and emits at most one token.
use super::*;
use syntax::{DEPTH_CAP, TOKEN_CAP};
pub(super) const SCAN_STEP: usize = 128;
pub(super) const W_QUOTED: u8 = 1; pub(super) const W_SPECIAL: u8 = 2; pub(super) const W_EQ: u8 = 4; pub(super) const W_VAR: u8 = 16;
pub(super) const OP_SEMI: u8 = 1; pub(super) const OP_BIN: u8 = 3; pub(super) const OP_LP: u8 = 4; pub(super) const OP_RP: u8 = 5;
#[derive(Clone, Copy)]
pub(super) enum Tok { Eof(u32, u32), Newline, Op { kind: u8, start: u32, end: u32, line: u32, col: u32 }, Word { start: u32, end: u32, flags: u8, line: u32, col: u32 } }
pub(super) enum LexErr { Mem(MemError), Unsupported, Syntax { line: u32, col: u32, msg: &'static [u8] } }
impl From<MemError> for LexErr { fn from(e: MemError) -> Self { Self::Mem(e) } }

pub(super) fn step_end(bytes: &[u8], at: usize) -> usize {
    let mut end = at.saturating_add(SCAN_STEP).min(bytes.len());
    if end < bytes.len() {
        let mut back = end;
        while back > at && end - back < 3 && bytes.get(back).is_some_and(|b| b & 0xC0 == 0x80) { back -= 1; }
        if back > at { end = back; }
    }
    end
}
fn is_delim(b: u8) -> bool { matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>') }
fn op_match(a: u8, b: u8) -> Result<Option<(u8, usize)>, LexErr> {
    Ok(match (a, b) {
        (b';', b';' | b'&') | (b'&', b'>') | (b'|', b'&') | (b'<', _) | (b'>', _) | (b'(', b'(') => return Err(LexErr::Unsupported),
        (b';', _) => Some((OP_SEMI, 1)),
        (b'&', b'&') => Some((OP_BIN, 2)),
        (b'&', _) => return Err(LexErr::Unsupported),
        (b'|', b'|') => Some((OP_BIN, 2)),
        (b'|', _) => Some((OP_BIN, 1)),
        (b'(', _) => Some((OP_LP, 1)),
        (b')', _) => Some((OP_RP, 1)),
        _ => None,
    })
}

pub(super) struct Lex {
    pub(super) at: usize, pub(super) end: usize, pub(super) line: u32, pub(super) col: u32, pub(super) count: usize,
    mode: u8, tok_s: usize, seg_s: usize, seg_e: usize, tok_l: u32, tok_c: u32, flags: u8, ident: bool,
    pooled: bool, pool_s: usize, copy_at: usize, copy_end: usize, nest: KVec<(u8, u32)>,
}

impl Lex {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            at: 0, end: 0, line: 1, col: 1, count: 0, mode: 0, tok_s: 0, seg_s: 0, seg_e: 0,
            tok_l: 1, tok_c: 1, flags: 0, ident: false, pooled: false, pool_s: 0, copy_at: 0, copy_end: 0, nest: KVec::new_in(live),
        }
    }
    fn byte(&self, pool: &Pool, pos: usize) -> Option<u8> { (pos < self.end).then(|| pool.byte(pos)).flatten() }
    fn adv(&mut self, pool: &mut Pool, rem: &mut usize, keep: bool) -> Result<(), LexErr> {
        let s = self.at;
        let Some(b) = self.byte(pool, s) else { return Ok(()); };
        let mut tmp = [0u8; 4];
        let n = if b == b'\n' {
            self.at += 1; self.line += 1; self.col = 1; tmp[0] = b; 1
        } else if b < 0x80 {
            self.at += 1; self.col += 1; tmp[0] = b; 1
        } else {
            let sl = pool.slice(s, (s + 4).min(self.end)).unwrap_or(b"");
            if let Some(ch) = sl.utf8_chunks().next().and_then(|c| c.valid().chars().next()) {
                let len = ch.len_utf8();
                self.at += len; self.col += ch.len_utf16() as u32;
                for (d, &x) in tmp.iter_mut().zip(sl.iter().take(len)) { *d = x; }
                len
            } else { self.at += 1; self.col += 1; tmp[0] = b; 1 }
        };
        if keep && self.pooled { pool.extra.try_extend_from_slice(tmp.get(..n).unwrap_or(b""))?; }
        *rem = rem.saturating_sub(n);
        Ok(())
    }
    fn adv2(&mut self, pool: &mut Pool, rem: &mut usize, keep: bool) -> Result<(), LexErr> { self.adv(pool, rem, keep)?; self.adv(pool, rem, keep) }
    fn skip_cont(&mut self, pool: &mut Pool, rem: &mut usize) -> Result<(), LexErr> {
        if !self.pooled { (self.pooled, self.pool_s, self.copy_at, self.copy_end) = (true, pool.extra.len(), self.tok_s, self.at); }
        self.adv2(pool, rem, false)
    }
    fn push(&mut self, close: u8) -> Result<(), LexErr> {
        if self.nest.len() >= DEPTH_CAP as usize { return Err(LexErr::Unsupported); }
        Ok(self.nest.try_push((close, self.line))?)
    }
    fn emit(&mut self, tok: Tok) -> Result<Option<Tok>, LexErr> {
        self.count += 1;
        if self.count > TOKEN_CAP { return Err(LexErr::Unsupported); }
        self.mode = 0; Ok(Some(tok))
    }
    fn end_word(&mut self, pool: &Pool) -> Result<Option<Tok>, LexErr> {
        let (s, e) = if self.pooled { (pool.src_len + self.pool_s, pool.len()) }
            else if self.flags & (W_QUOTED | W_SPECIAL) == W_QUOTED { (self.seg_s, self.seg_e) }
            else { (self.tok_s, self.at) };
        self.pooled = false;
        self.emit(Tok::Word { start: s as u32, end: e as u32, flags: self.flags, line: self.tok_l, col: self.tok_c })
    }
    pub(super) fn step(&mut self, pool: &mut Pool) -> Result<Option<Tok>, LexErr> {
        let mut rem = SCAN_STEP;
        while rem > 0 {
            if self.copy_at < self.copy_end {
                let mut tmp = [0u8; 64];
                let n = rem.min(self.copy_end - self.copy_at).min(tmp.len());
                if let Some(sl) = pool.slice(self.copy_at, self.copy_at + n) {
                    for (d, &x) in tmp.iter_mut().zip(sl.iter()) { *d = x; }
                    pool.extra.try_extend_from_slice(tmp.get(..n).unwrap_or(b""))?;
                }
                self.copy_at += n;
                rem = rem.saturating_sub(n);
                continue;
            }
            let (b, next) = (self.byte(pool, self.at), self.byte(pool, self.at + 1));
            if let Some(&(top, line)) = self.nest.last() {
                match b {
                    None => return Err(match top {
                        _ if self.nest.len() > 1 => LexErr::Unsupported,
                        b'\'' => LexErr::Syntax { line, col: 0, msg: b"unexpected EOF while looking for matching `''" },
                        b'"' => LexErr::Syntax { line, col: 0, msg: b"unexpected EOF while looking for matching `\"'" },
                        _ => LexErr::Unsupported,
                    }),
                    Some(c) if c == top => {
                        if top == b'\'' && self.nest.len() == 1 && self.flags & W_SPECIAL == 0 { self.seg_e = self.at; }
                        self.nest.pop(); self.adv(pool, &mut rem, true)?;
                        if top == b'\'' && self.nest.is_empty() {
                            if self.byte(pool, self.at).is_none_or(is_delim) { return self.end_word(pool); }
                            self.flags |= W_SPECIAL;
                        }
                    }
                    Some(b'`') if top != b'\'' => return Err(LexErr::Unsupported),
                    Some(b'\\') if top != b'\'' && next == Some(b'\n') => self.skip_cont(pool, &mut rem)?,
                    Some(b'\\') if top != b'\'' => self.adv2(pool, &mut rem, true)?,
                    Some(b'$') if top == b'"' && matches!(next, Some(b'(' | b'{')) => { self.push(if next == Some(b'(') { b')' } else { b'}' })?; self.adv2(pool, &mut rem, true)?; }
                    Some(b'(') if top == b')' => { self.push(b')')?; self.adv(pool, &mut rem, true)?; }
                    Some(c @ (b'\'' | b'"')) if top == b')' => { self.push(c)?; self.adv(pool, &mut rem, true)?; }
                    Some(b'{') if top == b'}' => return Err(LexErr::Unsupported),
                    Some(b'\'' | b'"') if top == b'}' => return Err(LexErr::Unsupported),
                    Some(_) => self.adv(pool, &mut rem, true)?,
                }
                continue;
            }
            match (self.mode, b) {
                (0 | 1, None) => return self.emit(Tok::Eof(self.line, self.col)),
                (0, Some(b' ' | b'\t' | b'\r')) | (1, Some(_)) if b != Some(b'\n') => self.adv(pool, &mut rem, false)?,
                (1, Some(b'\n')) => self.mode = 0,
                (0, Some(b'\\')) if next == Some(b'\n') => self.adv2(pool, &mut rem, false)?,
                (0, Some(b'#')) => self.mode = 1,
                (0, Some(b'\n')) => { self.adv(pool, &mut rem, false)?; return self.emit(Tok::Newline); }
                (0, Some(c)) => if let Some((kind, len)) = op_match(c, next.unwrap_or(0))? {
                    let (start, line, col) = (self.at as u32, self.line, self.col);
                    for _ in 0..len { self.adv(pool, &mut rem, false)?; }
                    return self.emit(Tok::Op { kind, start, end: self.at as u32, line, col });
                } else { (self.tok_s, self.seg_s, self.seg_e, self.tok_l, self.tok_c, self.flags, self.ident, self.mode) = (self.at, self.at, self.at, self.line, self.col, 0, false, 2); },
                (_, None) => return self.end_word(pool),
                (_, Some(c)) if is_delim(c) => return self.end_word(pool),
                (_, Some(b'`')) => return Err(LexErr::Unsupported),
                (_, Some(b'$')) if next == Some(b'\'') => return Err(LexErr::Unsupported),
                (_, Some(b'\\')) if next == Some(b'\n') => self.skip_cont(pool, &mut rem)?,
                // A quote, escape or expansion before the sign makes the word a command name.
                (_, Some(c @ (b'\'' | b'"'))) => {
                    if c != b'\'' || self.at > self.tok_s || self.pooled { self.flags |= W_SPECIAL; }
                    self.ident = false;
                    self.push(c)?; self.adv(pool, &mut rem, true)?;
                    if c == b'\'' && self.flags & W_SPECIAL == 0 { self.seg_s = self.at; self.flags |= W_QUOTED; }
                }
                (_, Some(b'\\')) => { (self.flags, self.ident) = (self.flags | W_SPECIAL, false); self.adv2(pool, &mut rem, true)?; }
                (_, Some(b'$')) if matches!(next, Some(b'(' | b'{')) => { (self.flags, self.ident) = (self.flags | W_SPECIAL | W_VAR, false); self.push(if next == Some(b'(') { b')' } else { b'}' })?; self.adv2(pool, &mut rem, true)?; }
                (_, Some(c)) => {
                    if c >= 0x80 && pool.slice(self.at, (self.at + 4).min(self.end)).unwrap_or(b"").utf8_chunks().next()
                        .and_then(|u| u.valid().chars().next()).is_some_and(syntax::space) { return Err(LexErr::Unsupported); }
                    if self.at == self.tok_s { self.ident = syntax::ident_start(c); }
                    else if c == b'=' && self.flags & W_EQ == 0 { if self.ident { self.flags |= W_EQ; } }
                    else if self.flags & W_EQ == 0 { self.ident &= syntax::ident_byte(c); }
                    if matches!(c, b'*' | b'?' | b'[' | b'$' | b'~' | b'{' | b'}') { self.flags |= W_SPECIAL; }
                    if c == b'$' { self.flags |= W_VAR; }
                    self.adv(pool, &mut rem, true)?;
                }
            }
        }
        Ok(None)
    }
}
