//! Incremental shell lexer preserving its input cursor across polls.
//! Each step scans at most SCAN_STEP bytes and emits at most one token.
use super::*;
use syntax::{DEPTH_CAP, TOKEN_CAP};
pub(super) const SCAN_STEP: usize = 128;
pub(super) const W_QUOTED: u8 = 1; pub(super) const W_SPECIAL: u8 = 2; pub(super) const W_EQ: u8 = 4; pub(super) const W_DASH: u8 = 8; pub(super) const W_VAR: u8 = 16;
pub(super) const OP_SEMI: u8 = 1; pub(super) const OP_DSEMI: u8 = 2; pub(super) const OP_BIN: u8 = 3; pub(super) const OP_LP: u8 = 4; pub(super) const OP_RP: u8 = 5; pub(super) const OP_REDIR: u8 = 6;
#[derive(Clone, Copy)]
pub(super) enum Tok { Eof(u32, u32), Newline, Op { kind: u8, start: u32, end: u32, line: u32, col: u32 }, Word { start: u32, end: u32, flags: u8, line: u32, col: u32 } }
pub(super) enum LexErr { Mem(MemError), Syntax { line: u32, col: u32, msg: &'static [u8] } }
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
fn op_match(r: &[u8]) -> Option<(u8, usize)> {
    let (a, b, c) = (r.first().copied()?, r.get(1).copied().unwrap_or(0), r.get(2).copied().unwrap_or(0));
    Some(match (a, b, c) {
        (b';', b';', b'&') => (OP_DSEMI, 3), (b';', b';' | b'&', _) => (OP_DSEMI, 2), (b';', _, _) => (OP_SEMI, 1),
        (b'&', b'>', b'>') => (OP_REDIR, 3), (b'&', b'>', _) => (OP_REDIR, 2), (b'&', b'&', _) => (OP_BIN, 2), (b'&', _, _) => (OP_BIN, 1),
        (b'|', b'|' | b'&', _) => (OP_BIN, 2), (b'|', _, _) => (OP_BIN, 1),
        (b'<', b'<', b'<' | b'-') => (OP_REDIR, 3), (b'<', b'<' | b'&' | b'>', _) => (OP_REDIR, 2), (b'<', _, _) => (OP_REDIR, 1),
        (b'>', b'>' | b'&' | b'|', _) => (OP_REDIR, 2), (b'>', _, _) => (OP_REDIR, 1), (b'(', _, _) => (OP_LP, 1), (b')', _, _) => (OP_RP, 1), _ => return None,
    })
}

pub(super) struct Lex {
    pub(super) at: usize, pub(super) line: u32, pub(super) col: u32, pub(super) count: usize,
    mode: u8, tok_s: usize, seg_s: usize, seg_e: usize, tok_l: u32, tok_c: u32, flags: u8, ident: bool, nest: KVec<(u8, u32)>,
}

impl Lex {
    pub(super) fn new(live: &Budget) -> Self {
        Self { at: 0, line: 1, col: 1, count: 0, mode: 0, tok_s: 0, seg_s: 0, seg_e: 0, tok_l: 1, tok_c: 1, flags: 0, ident: false, nest: KVec::new_in(live) }
    }
    fn adv(&mut self, src: &[u8], rem: &mut usize) {
        let s = self.at;
        let Some(&b) = src.get(s) else { return; };
        if b == b'\n' { self.at += 1; self.line += 1; self.col = 1; }
        else if b < 0x80 { self.at += 1; self.col += 1; }
        else if let Some(ch) = src.get(s..(s + 4).min(src.len())).unwrap_or(b"").utf8_chunks().next().and_then(|c| c.valid().chars().next()) {
            self.at += ch.len_utf8(); self.col += ch.len_utf16() as u32;
        } else { self.at += 1; self.col += 1; }
        *rem = rem.saturating_sub(self.at - s);
    }
    fn adv2(&mut self, src: &[u8], rem: &mut usize) { self.adv(src, rem); self.adv(src, rem); }
    fn push(&mut self, close: u8) -> Result<(), LexErr> {
        if self.nest.len() >= DEPTH_CAP as usize { return Err(LexErr::Syntax { line: self.line, col: self.col, msg: b"Maximum parser nesting depth exceeded (200)" }); }
        Ok(self.nest.try_push((close, self.line))?)
    }
    fn emit(&mut self, tok: Tok) -> Result<Option<Tok>, LexErr> {
        self.count += 1;
        if self.count > TOKEN_CAP { return Err(LexErr::Syntax { line: self.line, col: self.col, msg: b"Token limit exceeded" }); }
        self.mode = 0; Ok(Some(tok))
    }
    fn end_word(&mut self) -> Result<Option<Tok>, LexErr> {
        let (s, e) = if self.flags & (W_QUOTED | W_SPECIAL) == W_QUOTED { (self.seg_s, self.seg_e) } else { (self.tok_s, self.at) };
        self.emit(Tok::Word { start: s as u32, end: e as u32, flags: self.flags, line: self.tok_l, col: self.tok_c })
    }
    pub(super) fn step(&mut self, src: &[u8]) -> Result<Option<Tok>, LexErr> {
        let mut rem = SCAN_STEP;
        while rem > 0 {
            let b = src.get(self.at).copied();
            if let Some(&(top, line)) = self.nest.last() {
                match b {
                    None => return Err(LexErr::Syntax { line, col: 0, msg: match top {
                        b'\'' => b"unexpected EOF while looking for matching `''", b'"' => b"unexpected EOF while looking for matching `\"'",
                        b'`' => b"unexpected EOF while looking for matching ``'", b'}' => b"unexpected EOF while looking for matching '}'",
                        _ => b"unexpected EOF while looking for matching `)'",
                    } }),
                    Some(c) if c == top => {
                        if top == b'\'' && self.nest.len() == 1 && self.flags & W_SPECIAL == 0 {
                            self.seg_e = self.at;
                            if self.seg_s < self.seg_e && src.get(self.seg_s) == Some(&b'-') { self.flags |= W_DASH; }
                        }
                        self.nest.pop(); self.adv(src, &mut rem);
                        if top == b'\'' && self.nest.is_empty() {
                            if src.get(self.at).is_none_or(|&x| is_delim(x)) { return self.end_word(); }
                            self.flags |= W_SPECIAL;
                        }
                    }
                    Some(b'\\') if top != b'\'' => self.adv2(src, &mut rem),
                    Some(b'$') if top == b'"' && matches!(src.get(self.at + 1), Some(b'(' | b'{')) => { self.push(if src.get(self.at + 1) == Some(&b'(') { b')' } else { b'}' })?; self.adv2(src, &mut rem); }
                    Some(b'(') if top == b')' => { self.push(b')')?; self.adv(src, &mut rem); }
                    Some(b'{') if top == b'}' => { self.push(b'}')?; self.adv(src, &mut rem); }
                    Some(c @ (b'\'' | b'"')) if matches!(top, b')' | b'}') => { self.push(c)?; self.adv(src, &mut rem); }
                    Some(_) => self.adv(src, &mut rem),
                }
                continue;
            }
            match (self.mode, b) {
                (0 | 1, None) => return self.emit(Tok::Eof(self.line, self.col)),
                (0, Some(b' ' | b'\t' | b'\r')) | (1, Some(_)) if b != Some(b'\n') => self.adv(src, &mut rem),
                (1, Some(b'\n')) => self.mode = 0,
                (0, Some(b'\\')) if src.get(self.at + 1) == Some(&b'\n') => self.adv2(src, &mut rem),
                (0, Some(b'#')) => self.mode = 1,
                (0, Some(b'\n')) => { self.adv(src, &mut rem); return self.emit(Tok::Newline); }
                (0, Some(b'<' | b'>')) if src.get(self.at + 1) == Some(&b'(') => { (self.tok_s, self.tok_l, self.tok_c, self.flags, self.mode) = (self.at, self.line, self.col, W_SPECIAL, 2); self.push(b')')?; self.adv2(src, &mut rem); }
                (0, Some(_)) => if let Some((kind, len)) = op_match(src.get(self.at..).unwrap_or(b"")) {
                    let (start, line, col) = (self.at as u32, self.line, self.col);
                    for _ in 0..len { self.adv(src, &mut rem); }
                    return self.emit(Tok::Op { kind, start, end: self.at as u32, line, col });
                } else { (self.tok_s, self.seg_s, self.seg_e, self.tok_l, self.tok_c, self.flags, self.ident, self.mode) = (self.at, self.at, self.at, self.line, self.col, 0, false, 2); },
                (_, None) => return self.end_word(),
                (_, Some(c)) if is_delim(c) => return self.end_word(),
                (_, Some(c @ (b'\'' | b'"' | b'`'))) => {
                    if c != b'\'' || self.at > self.tok_s { self.flags |= W_SPECIAL; }
                    self.push(c)?; self.adv(src, &mut rem);
                    if c == b'\'' && self.flags & W_SPECIAL == 0 { self.seg_s = self.at; self.flags |= W_QUOTED; }
                }
                (_, Some(b'\\')) => { self.flags |= W_SPECIAL; self.adv2(src, &mut rem); }
                (_, Some(b'$')) if matches!(src.get(self.at + 1), Some(b'(' | b'{')) => { self.flags |= W_SPECIAL | W_VAR; self.push(if src.get(self.at + 1) == Some(&b'(') { b')' } else { b'}' })?; self.adv2(src, &mut rem); }
                (_, Some(c)) => {
                    if self.at == self.tok_s { if c == b'-' { self.flags |= W_DASH; } self.ident = syntax::ident_start(c); }
                    else if c == b'=' && self.flags & W_EQ == 0 { if self.ident { self.flags |= W_EQ; } }
                    else if self.flags & W_EQ == 0 { self.ident &= syntax::ident_byte(c); }
                    if matches!(c, b'*' | b'?' | b'[' | b'$' | b'~' | b'{' | b'}') { self.flags |= W_SPECIAL; }
                    if c == b'$' { self.flags |= W_VAR; }
                    self.adv(src, &mut rem);
                }
            }
        }
        Ok(None)
    }
}
