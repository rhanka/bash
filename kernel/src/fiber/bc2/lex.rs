//! Incremental shell lexer preserving its input cursor across polls.
//! Each step scans at most SCAN_STEP bytes and emits at most one token.
use super::*;
use syntax::TOKEN_CAP;
pub(super) const SCAN_STEP: usize = 128;
pub(super) const W_QUOTED: u8 = 1; pub(super) const W_SPECIAL: u8 = 2; pub(super) const W_EQ: u8 = 4; pub(super) const W_DASH: u8 = 8;
pub(super) const OP_SEMI: u8 = 1; pub(super) const OP_DSEMI: u8 = 2; pub(super) const OP_BIN: u8 = 3; pub(super) const OP_LP: u8 = 4; pub(super) const OP_RP: u8 = 5; pub(super) const OP_REDIR: u8 = 6;
#[derive(Clone, Copy)]
pub(super) enum Tok { Eof(u32, u32), Newline, Op { kind: u8, start: u32, end: u32, line: u32, col: u32 }, Word { start: u32, end: u32, flags: u8, line: u32, col: u32 } }
pub(super) enum LexErr { Mem(MemError), Unsupported, Syntax { line: u32, col: u32, msg: &'static [u8] } }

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
fn is_special(b: u8) -> bool { matches!(b, b'"' | b'`' | b'\\' | b'$' | b'*' | b'?' | b'[' | b'~' | b'{' | b'}') }

pub(super) struct Lex {
    pub(super) at: usize, pub(super) line: u32, pub(super) col: u32, pub(super) count: usize,
    mode: u8, tok_s: usize, seg_s: usize, seg_e: usize, tok_l: u32, tok_c: u32, q_line: u32, flags: u8,
}

impl Lex {
    pub(super) fn new(_live: &Budget) -> Self {
        Self { at: 0, line: 1, col: 1, count: 0, mode: 0, tok_s: 0, seg_s: 0, seg_e: 0, tok_l: 1, tok_c: 1, q_line: 1, flags: 0 }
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
    fn emit(&mut self, tok: Tok) -> Result<Option<Tok>, LexErr> {
        self.count += 1;
        if self.count > TOKEN_CAP { return Err(LexErr::Unsupported); }
        self.mode = 0; Ok(Some(tok))
    }
    fn end_word(&mut self) -> Result<Option<Tok>, LexErr> {
        let (s, e) = if self.flags & W_QUOTED != 0 { (self.seg_s, self.seg_e) } else { (self.tok_s, self.at) };
        self.emit(Tok::Word { start: s as u32, end: e as u32, flags: self.flags, line: self.tok_l, col: self.tok_c })
    }
    pub(super) fn step(&mut self, src: &[u8]) -> Result<Option<Tok>, LexErr> {
        let mut rem = SCAN_STEP;
        while rem > 0 {
            let b = src.get(self.at).copied();
            if self.mode == 3 {
                match b {
                    None => return Err(LexErr::Syntax { line: self.q_line, col: 0, msg: b"unexpected EOF while looking for matching `''" }),
                    Some(b'\'') => {
                        self.seg_e = self.at;
                        if self.seg_s < self.seg_e && src.get(self.seg_s) == Some(&b'-') { self.flags |= W_DASH; }
                        self.adv(src, &mut rem);
                        if src.get(self.at).is_none_or(|&x| is_delim(x)) { return self.end_word(); }
                        return Err(LexErr::Unsupported);
                    }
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
                (0, Some(b';')) => {
                    if matches!(src.get(self.at + 1), Some(b';' | b'&')) { return Err(LexErr::Unsupported); }
                    let (start, line, col) = (self.at as u32, self.line, self.col);
                    self.adv(src, &mut rem);
                    return self.emit(Tok::Op { kind: OP_SEMI, start, end: self.at as u32, line, col });
                }
                (0, Some(b'(')) => {
                    if src.get(self.at + 1) == Some(&b'(') { return Err(LexErr::Unsupported); }
                    let (start, line, col) = (self.at as u32, self.line, self.col);
                    self.adv(src, &mut rem);
                    return self.emit(Tok::Op { kind: OP_LP, start, end: self.at as u32, line, col });
                }
                (0, Some(b'&' | b'|' | b')' | b'<' | b'>')) => return Err(LexErr::Unsupported),
                (0, Some(c)) if is_special(c) => return Err(LexErr::Unsupported),
                (0, Some(b'\'')) => {
                    (self.tok_s, self.tok_l, self.tok_c, self.q_line, self.flags, self.mode) = (self.at, self.line, self.col, self.line, W_QUOTED, 3);
                    self.adv(src, &mut rem);
                    self.seg_s = self.at;
                }
                (0, Some(_)) => (self.tok_s, self.seg_s, self.seg_e, self.tok_l, self.tok_c, self.flags, self.mode) = (self.at, self.at, self.at, self.line, self.col, 0, 2),
                (_, None) => return self.end_word(),
                (_, Some(c)) if is_delim(c) => return self.end_word(),
                (_, Some(b'\'')) => return Err(LexErr::Unsupported),
                (_, Some(c)) if is_special(c) => return Err(LexErr::Unsupported),
                (_, Some(c)) => {
                    if self.at == self.tok_s && c == b'-' { self.flags |= W_DASH; }
                    if c == b'=' { self.flags |= W_EQ; }
                    self.adv(src, &mut rem);
                }
            }
        }
        Ok(None)
    }
}
