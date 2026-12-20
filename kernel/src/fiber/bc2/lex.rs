//! Incremental shell lexer preserving its input cursor across polls.
//! Each step scans at most SCAN_STEP bytes and emits at most one token.
use super::*;
use syntax::{DEPTH_CAP, TOKEN_CAP};
pub(super) const SCAN_STEP: usize = 128;
pub(super) const W_QUOTED: u8 = 1; pub(super) const W_SPECIAL: u8 = 2; pub(super) const W_EQ: u8 = 4; pub(super) const W_IO: u8 = 8; pub(super) const W_VAR: u8 = 16; pub(super) const W_ARITH: u8 = 32;
// Unquoted glob bytes (`*`, `?`, `[`) and an unquoted `{`.
pub(super) const W_GLOB: u8 = 64; pub(super) const W_BRACE: u8 = 128;
// A here-doc body at EOF lacking its trailing newline; only ever set on a redirect
// target flag word, which the compiler widens to u16 (word flags stay u8).
pub(super) const W_EOF_NL: u16 = 256;
pub(super) const OP_SEMI: u8 = 1; pub(super) const OP_REDIR: u8 = 2; pub(super) const OP_BIN: u8 = 3; pub(super) const OP_LP: u8 = 4; pub(super) const OP_RP: u8 = 5; pub(super) const OP_CMP: u8 = 6; pub(super) const OP_CASE: u8 = 7;
const Q_SQ: u8 = b'\''; const Q_DQ: u8 = b'"'; const Q_PAREN: u8 = b')'; const Q_BRACE: u8 = b'}'; const Q_ANSIC: u8 = 1; const Q_BQ: u8 = b'`';

#[derive(Clone, Copy)]
pub(super) enum Tok { Eof(u32, u32), Newline(u32, u32), Op { kind: u8, start: u32, end: u32, line: u32, col: u32 }, Word { start: u32, end: u32, flags: u8, line: u32, col: u32 } }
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
pub(super) fn is_var_start(b: u8) -> bool {
    syntax::ident_start(b) || matches!(b, b'{' | b'(' | b'[' | b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-' | b'0'..=b'9')
}
// The end of an arithmetic body before its closing `))`: at most one scan step of
// operators, digits and names, never a quote, expansion or line or position variable.
// Only a command body (a C-style for header) may hold `;`.
pub(super) fn arith_end(b: &[u8], semi: bool) -> Option<usize> {
    let mut depth = 0u32;
    for (k, &c) in b.iter().enumerate().take(SCAN_STEP) {
        match c {
            b')' if depth == 0 => {
                let mut names = b.get(..k)?.split(|c| !c.is_ascii_alphanumeric() && *c != b'_');
                return (b.get(k + 1) == Some(&b')') && names.all(|w| !matches!(w, b"LINENO" | b"PIPESTATUS"))).then_some(k);
            }
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ if c.is_ascii_alphanumeric() || b" \t_+-*/%<>=!&|^~?:,#".contains(&c) || (semi && c == b';') => {}
            _ => return None,
        }
    }
    None
}
// An arithmetic command body the shipped lexer reads otherwise: two words apart
// (nested subshells), a comment, or blank runs it would join with one space.
fn arith_cmd_odd(b: &[u8]) -> bool {
    let (b, mut st) = (b.trim_ascii(), 0u8);
    b.windows(2).any(|w| w[0] == b'\t' || (w[0] == b' ' && matches!(w[1], b' ' | b'#'))) || b.first() == Some(&b'#')
        || b.iter().any(|&c| {
            st = match c { _ if syntax::ident_byte(c) => if st == 2 { return true } else { 1 }, b' ' if st > 0 => 2, _ => 0 };
            false
        })
}
// Inside `[[ ]]` a single `<` or `>` compares strings.
fn op_match(a: u8, b: u8, third: bool, cond: bool) -> Result<Option<(u8, usize)>, LexErr> {
    Ok(match (a, b) {
        (b'<' | b'>', c) if cond && !matches!(c, b'<' | b'>' | b'(' | b'&' | b'|') => Some((OP_CMP, 1)),
        // Descriptor, both-stream, read-write and clobber operators; `&>>` takes a third byte.
        (b'&', b'>') if !cond => Some((OP_REDIR, 2 + usize::from(third))),
        (b'<', b'&' | b'>') | (b'>', b'&' | b'|') if !cond => Some((OP_REDIR, 2)),
        (b'&', b'>') | (b'|', b'&') | (b'(', b'(')
        | (b'<', b'<' | b'&' | b'>' | b'(') | (b'>', b'&' | b'|' | b'(') => return Err(LexErr::Unsupported),
        (b';', _) => Some((OP_SEMI, 1)),
        (b'&', b'&') => Some((OP_BIN, 2)),
        (b'&', _) => return Err(LexErr::Unsupported),
        (b'|', b'|') => Some((OP_BIN, 2)),
        (b'|', _) => Some((OP_BIN, 1)),
        (b'>', b'>') => Some((OP_REDIR, 2)),
        (b'>' | b'<', _) => Some((OP_REDIR, 1)),
        (b'(', _) => Some((OP_LP, 1)),
        (b')', _) => Some((OP_RP, 1)),
        _ => None,
    })
}

// A here-doc body located ahead of the line: delimiter token, inner delimiter span,
// tab stripping, cursor, line and body starts, matched delimiter bytes and phase.
struct Hd { tok: Tok, d: (usize, usize), strip: bool, at: usize, line_s: usize, body_s: usize, k: usize, dead: bool, lines: bool }

pub(super) struct Lex {
    pub(super) at: usize, pub(super) end: usize, pub(super) line: u32, pub(super) col: u32, pub(super) count: usize,
    mode: u8, tok_s: usize, seg_s: usize, seg_e: usize, tok_l: u32, tok_c: u32, flags: u8,
    ident: bool, prev_dollar: bool, paren_ws: bool, paren_cmt: bool,
    pooled: bool, pool_s: usize, copy_at: usize, copy_end: usize, nest: KVec<(u8, u32)>, pub(super) cond: bool,
    // Pending here-doc operator, body look-ahead, last body span, trailing-nl flag, skip target at the line end.
    hd_op: u8, hd: Option<Hd>, pub(super) body: (u32, u32), pub(super) body_nl: bool, resume: usize, hd_lines: u32, hd_col: u32,
}

impl Lex {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            at: 0, end: 0, line: 1, col: 1, count: 0, mode: 0, tok_s: 0, seg_s: 0, seg_e: 0,
            tok_l: 1, tok_c: 1, flags: 0, ident: false, prev_dollar: false, paren_ws: false, paren_cmt: false,
            pooled: false, pool_s: 0, copy_at: 0, copy_end: 0, nest: KVec::new_in(live), cond: false,
            hd_op: 0, hd: None, body: (0, 0), body_nl: false, resume: 0, hd_lines: 0, hd_col: 0,
        }
    }
    fn byte(&self, pool: &Pool, pos: usize) -> Option<u8> { (pos < self.end).then(|| pool.byte(pos)).flatten() }
    fn adv(&mut self, pool: &mut Pool, rem: &mut usize, keep: bool) -> Result<(), LexErr> {
        let s = self.at;
        let Some(b) = self.byte(pool, s) else { return Ok(()); };
        let mut tmp = [0u8; 4];
        let n = if b == b'\n' {
            // A body line is no word content: the line holding the operators ends first.
            if self.resume != 0 && self.mode != 0 { return Err(LexErr::Unsupported); }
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
    fn adv2(&mut self, pool: &mut Pool, rem: &mut usize, keep: bool) -> Result<(), LexErr> {
        self.adv(pool, rem, keep)?;
        self.adv(pool, rem, keep)
    }
    fn skip_cont(&mut self, pool: &mut Pool, rem: &mut usize) -> Result<(), LexErr> {
        if !self.pooled { (self.pooled, self.pool_s, self.copy_at, self.copy_end) = (true, pool.extra.len(), self.tok_s, self.at); }
        self.adv2(pool, rem, false)
    }
    fn push(&mut self, close: u8) -> Result<(), LexErr> {
        if self.nest.len() >= DEPTH_CAP as usize { return Err(LexErr::Unsupported); }
        self.prev_dollar = false;
        if close == Q_PAREN { (self.paren_ws, self.paren_cmt) = (true, false); }
        Ok(self.nest.try_push((close, self.line))?)
    }
    fn emit(&mut self, tok: Tok) -> Result<Option<Tok>, LexErr> {
        self.count += 1;
        if self.count > TOKEN_CAP { return Err(LexErr::Unsupported); }
        self.hd_op = 0;
        self.mode = 0; Ok(Some(tok))
    }
    fn end_word(&mut self, pool: &Pool) -> Result<Option<Tok>, LexErr> {
        let (s, e) = if self.pooled { (pool.src_len + self.pool_s, pool.len()) }
            else if self.flags & (W_QUOTED | W_SPECIAL) == W_QUOTED { (self.seg_s, self.seg_e) }
            else { (self.tok_s, self.at) };
        let pooled = core::mem::replace(&mut self.pooled, false);
        self.prev_dollar = false;
        if self.hd_op != 0 {
            // A delimiter is NAME, 'NAME' or "NAME" over word bytes and dashes, as the normalizer reads it.
            let raw = pool.slice(s, e).unwrap_or(b"");
            let d = match self.flags {
                0 | W_QUOTED => (s, e),
                _ if raw.len() > 2 && raw.first() == Some(&b'"') && raw.last() == Some(&b'"') => (s + 1, e - 1),
                _ => (0, 0),
            };
            let name = pool.slice(d.0, d.1).unwrap_or(b"");
            if pooled || name.is_empty() || !name.iter().all(|&c| syntax::ident_byte(c) || c == b'-') { return Err(LexErr::Unsupported); }
            let tok = Tok::Word { start: s as u32, end: e as u32, flags: self.flags, line: self.tok_l, col: self.tok_c };
            let at = if self.resume != 0 { self.resume } else { self.at };
            self.hd = Some(Hd { tok, d, strip: self.hd_op == 2, at, line_s: at, body_s: at, k: 0, dead: false, lines: self.resume != 0 });
            (self.hd_op, self.mode) = (0, 0);
            return Ok(None);
        }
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
            if let Some(h) = self.hd.as_mut() {
                rem -= 1;
                let c = pool.byte(h.at).filter(|_| h.at < self.end);
                if !h.lines {
                    // The body starts after the first newline, never a continued one.
                    match c {
                        None => {
                            (self.body, self.body_nl, self.resume, self.hd_col) = ((h.at as u32, h.at as u32), false, h.at, 0);
                            let tok = h.tok;
                            self.hd = None;
                            return self.emit(tok);
                        }
                        Some(b'\\') if pool.byte(h.at + 1) == Some(b'\n') => return Err(LexErr::Unsupported),
                        Some(b'\n') => (h.lines, h.line_s, h.body_s) = (true, h.at + 1, h.at + 1),
                        _ => {}
                    }
                    h.at += 1;
                    continue;
                }
                if c.is_some_and(|c| c != b'\n') {
                    let c = c.unwrap_or(0);
                    if !h.dead && !(h.strip && h.k == 0 && c == b'\t') {
                        h.dead = h.k >= h.d.1 - h.d.0 || pool.byte(h.d.0 + h.k) != Some(c);
                        h.k += 1;
                    }
                    h.at += 1;
                    continue;
                }
                let closed = !h.dead && h.k == h.d.1 - h.d.0;
                if c.is_some() { h.at += 1; self.hd_lines += 1; }
                if !closed {
                    if c.is_none() {
                        // Shipped appends a newline to a non-empty EOF-terminated body lacking one.
                        (self.body, self.body_nl, self.resume, self.hd_col) = (
                            (h.body_s as u32, h.at as u32),
                            h.at > h.body_s && pool.byte(h.at - 1) != Some(b'\n'),
                            h.at,
                            if h.at >= h.line_s { (h.at - h.line_s) as u32 } else { 0 },
                        );
                        let tok = h.tok;
                        self.hd = None;
                        return self.emit(tok);
                    }
                    (h.line_s, h.k, h.dead) = (h.at, 0, false);
                    continue;
                }
                // A closing line at the end of input leaves the column after it.
                (self.body, self.body_nl, self.resume, self.hd_col) = ((h.body_s as u32, h.line_s as u32), false, h.at, if c.is_none() { (h.at - h.line_s) as u32 } else { 0 });
                let tok = h.tok;
                self.hd = None;
                return self.emit(tok);
            }
            let b = self.byte(pool, self.at);
            let next = self.byte(pool, self.at + 1);
            if let Some(&(top, line)) = self.nest.last() {
                if top == Q_PAREN && self.paren_cmt {
                    match b {
                        None => return Err(LexErr::Syntax { line: self.line, col: self.col, msg: b"unexpected EOF while looking for matching `)'" }),
                        Some(b'\n') => { (self.paren_cmt, self.paren_ws) = (false, true); self.adv(pool, &mut rem, true)?; }
                        Some(_) => self.adv(pool, &mut rem, true)?,
                    }
                    continue;
                }
                match b {
                    None => return Err(match top {
                        Q_SQ | Q_ANSIC => LexErr::Syntax { line, col: u32::MAX, msg: b"unexpected EOF while looking for matching `''" },
                        Q_DQ => LexErr::Syntax { line, col: u32::MAX, msg: b"unexpected EOF while looking for matching `\"'" },
                        Q_PAREN => LexErr::Syntax { line: self.line, col: self.col, msg: b"unexpected EOF while looking for matching `)'" },
                        Q_BRACE => LexErr::Syntax { line: 0, col: 0, msg: b"unexpected EOF while looking for matching '}'" },
                        _ => LexErr::Unsupported,
                    }),
                    Some(b'\'') if top == Q_ANSIC => { self.nest.pop(); self.prev_dollar = false; self.adv(pool, &mut rem, true)?; }
                    Some(b'\\') if top == Q_ANSIC => self.adv2(pool, &mut rem, true)?,
                    Some(c) if c == top => {
                        if top == Q_SQ && self.nest.len() == 1 && self.flags & W_SPECIAL == 0 { self.seg_e = self.at; }
                        self.nest.pop(); self.prev_dollar = false; self.adv(pool, &mut rem, true)?;
                        if top == Q_PAREN { self.paren_ws = false; }
                        if top == Q_SQ && self.nest.is_empty() {
                            if !self.cond && matches!(self.byte(pool, self.at), Some(b'<' | b'>')) && self.byte(pool, self.at + 1) == Some(b'(') { return Err(LexErr::Unsupported); }
                            if self.byte(pool, self.at).is_none_or(is_delim) { return self.end_word(pool); }
                            self.flags |= W_SPECIAL;
                        }
                    }
                    // A backquoted span skips quotes and escaped bytes up to its closing backquote.
                    Some(b'\\') if top == Q_BQ && next == Some(b'\n') => return Err(LexErr::Unsupported),
                    Some(b'`') if matches!(top, Q_DQ | Q_PAREN) => { if top == Q_PAREN { self.paren_ws = false; } self.push(Q_BQ)?; self.adv(pool, &mut rem, true)?; }
                    Some(b'`') if top != Q_SQ && top != Q_ANSIC => return Err(LexErr::Unsupported),
                    Some(b'\\') if top != Q_SQ && top != Q_ANSIC && next == Some(b'\n') => self.skip_cont(pool, &mut rem)?,
                    Some(b'\\') if top != Q_SQ && top != Q_ANSIC => { if top == Q_PAREN { self.paren_ws = false; } self.prev_dollar = false; self.adv2(pool, &mut rem, true)?; }
                    Some(b'$') if top == Q_DQ && matches!(next, Some(b'(' | b'{')) => { self.push(if next == Some(b'(') { Q_PAREN } else { Q_BRACE })?; self.adv2(pool, &mut rem, true)?; }
                    Some(b'$') if matches!(top, Q_PAREN | Q_BRACE) && matches!(next, Some(b'\'' | b'"' | b'(' | b'{')) => {
                        let c = match next { Some(b'\'') => Q_ANSIC, Some(b'"') => Q_DQ, Some(b'(') => Q_PAREN, _ => Q_BRACE };
                        if top == Q_PAREN { self.paren_ws = false; }
                        self.push(c)?; self.adv2(pool, &mut rem, true)?;
                    }
                    Some(b'(') if top == Q_PAREN => { self.push(Q_PAREN)?; self.adv(pool, &mut rem, true)?; }
                    Some(b'{') if top == Q_BRACE => { self.push(Q_BRACE)?; self.adv(pool, &mut rem, true)?; }
                    Some(c @ (b'\'' | b'"')) if matches!(top, Q_PAREN | Q_BRACE) => { if c == b'\'' && self.prev_dollar { return Err(LexErr::Unsupported); } if top == Q_PAREN { self.paren_ws = false; } self.push(c)?; self.adv(pool, &mut rem, true)?; }
                    Some(b'#') if top == Q_PAREN && self.paren_ws => { self.paren_cmt = true; self.adv(pool, &mut rem, true)?; }
                    Some(c) => { if top == Q_PAREN { (self.paren_ws, self.prev_dollar) = (is_delim(c), c == b'$'); } else if top == Q_BRACE { self.prev_dollar = c == b'$'; } self.adv(pool, &mut rem, true)?; }
                }
                continue;
            }
            match (self.mode, b) {
                (0 | 1, None) => return self.emit(Tok::Eof(self.line, self.col)),
                (0, Some(b' ' | b'\t' | b'\r')) | (1, Some(_)) if b != Some(b'\n') => self.adv(pool, &mut rem, false)?,
                (1, Some(b'\n')) => self.mode = 0,
                (0, Some(b'\\')) if next == Some(b'\n') => { if self.resume != 0 { return Err(LexErr::Unsupported); } self.adv2(pool, &mut rem, false)? }
                (0, Some(b'#')) => self.mode = 1,
                (0, Some(b'\n')) => {
                    let (l, c) = (self.line, self.col);
                    self.adv(pool, &mut rem, false)?;
                    if self.resume != 0 { (self.at, self.line, self.col, self.resume, self.hd_lines) = (self.resume, self.line + self.hd_lines, 1 + self.hd_col, 0, 0); }
                    return self.emit(Tok::Newline(l, c));
                }
                // Here-doc and here-string operators; a waiting body makes a later `;` a shipped error.
                (0, Some(b'<')) if !self.cond && next == Some(b'<') => {
                    let third = self.byte(pool, self.at + 2);
                    let (start, line, col) = (self.at as u32, self.line, self.col);
                    for _ in 0..2 + usize::from(matches!(third, Some(b'<' | b'-'))) { self.adv(pool, &mut rem, false)?; }
                    let tok = self.emit(Tok::Op { kind: OP_REDIR, start, end: self.at as u32, line, col })?;
                    if third != Some(b'<') { self.hd_op = 1 + u8::from(third == Some(b'-')); }
                    return Ok(tok);
                }
                (0, Some(b';')) if self.resume != 0 => return Err(LexErr::Unsupported),
                // Case terminators: `;;`, `;&` and `;;&`.
                (0, Some(b';')) if matches!(next, Some(b';' | b'&')) => {
                    let (start, line, col) = (self.at as u32, self.line, self.col);
                    let len = 2 + usize::from(next == Some(b';') && self.byte(pool, self.at + 2) == Some(b'&'));
                    for _ in 0..len { self.adv(pool, &mut rem, false)?; }
                    return self.emit(Tok::Op { kind: OP_CASE, start, end: self.at as u32, line, col });
                }
                // An arithmetic command is one token: its ASCII body fits one scan step.
                (0, Some(b'(')) if !self.cond && next == Some(b'(') => {
                    let body = pool.slice((self.at + 2).min(self.end), self.end).unwrap_or(b"");
                    let k = arith_end(body, true).ok_or(LexErr::Unsupported)?;
                    let end = self.at + 4 + k;
                    if self.byte(pool, end).is_some_and(|c| !is_delim(c)) || arith_cmd_odd(body.get(..k).unwrap_or(b"")) { return Err(LexErr::Unsupported); }
                    let (start, line, col) = (self.at as u32, self.line, self.col);
                    while self.at < end { self.adv(pool, &mut rem, false)?; }
                    return self.emit(Tok::Word { start, end: end as u32, flags: W_SPECIAL | W_ARITH, line, col });
                }
                // A process substitution starts an argument or redirect target word (`<(...)` or `>(...)`).
                (0, Some(b'<' | b'>')) if !self.cond && next == Some(b'(') => {
                    (self.tok_s, self.seg_s, self.seg_e, self.tok_l, self.tok_c, self.flags, self.ident, self.prev_dollar, self.mode) = (self.at, self.at, self.at, self.line, self.col, W_SPECIAL | W_VAR, false, false, 2);
                    self.push(Q_PAREN)?; self.adv2(pool, &mut rem, true)?;
                }
                (0, Some(c)) => if let Some((kind, len)) = op_match(c, next.unwrap_or(0), self.byte(pool, self.at + 2) == Some(b'>'), self.cond)? {
                    let (start, line, col) = (self.at as u32, self.line, self.col);
                    for _ in 0..len { self.adv(pool, &mut rem, false)?; }
                    return self.emit(Tok::Op { kind, start, end: self.at as u32, line, col });
                } else { (self.tok_s, self.seg_s, self.seg_e, self.tok_l, self.tok_c, self.flags, self.ident, self.prev_dollar, self.mode) = (self.at, self.at, self.at, self.line, self.col, 0, false, false, 2); },
                (_, None) => return self.end_word(pool),
                (_, Some(c)) if is_delim(c) => {
                    if !self.cond && matches!(c, b'<' | b'>') {
                        // Shipped joins a following `<(` or `>(` to some words and splits others.
                        if next == Some(b'(') { return Err(LexErr::Unsupported); }
                        let raw = pool.slice(self.tok_s, self.at).unwrap_or(b"");
                        if self.pooled { return Err(LexErr::Unsupported); }
                        if self.flags == 0 && !raw.is_empty() && raw.iter().all(u8::is_ascii_digit) { self.flags |= W_IO; }
                        else if self.flags & W_QUOTED == 0 && raw.strip_prefix(b"{").and_then(|s| s.strip_suffix(b"}")).is_some_and(syntax::identifier) {
                            return Err(LexErr::Unsupported);
                        }
                    }
                    return self.end_word(pool);
                }
                (_, Some(b'`')) => {
                    (self.flags, self.ident, self.prev_dollar) = (self.flags | W_SPECIAL | W_VAR, false, false);
                    self.push(Q_BQ)?; self.adv(pool, &mut rem, true)?;
                }
                (_, Some(b'\\')) if next == Some(b'\n') => self.skip_cont(pool, &mut rem)?,
                (_, Some(b'\\')) => { (self.flags, self.ident, self.prev_dollar) = (self.flags | W_QUOTED | W_SPECIAL, false, false); self.adv2(pool, &mut rem, true)?; }
                // A quote, escape or expansion before `=` makes the word a command name.
                (_, Some(c @ (b'\'' | b'"'))) => {
                    if c == b'\'' && self.prev_dollar { return Err(LexErr::Unsupported); }
                    if c != b'\'' || self.at > self.tok_s || self.pooled { self.flags |= W_SPECIAL; }
                    (self.flags, self.ident, self.prev_dollar) = (self.flags | W_QUOTED, false, false);
                    self.push(c)?; self.adv(pool, &mut rem, true)?;
                    if c == b'\'' && self.flags & W_SPECIAL == 0 { self.seg_s = self.at; }
                }
                (_, Some(b'$')) if matches!(next, Some(b'\'' | b'"')) => {
                    let q = if next == Some(b'\'') { Q_ANSIC } else { Q_DQ };
                    (self.flags, self.ident, self.prev_dollar) = (self.flags | W_QUOTED | W_SPECIAL, false, false);
                    self.push(q)?; self.adv2(pool, &mut rem, true)?;
                }
                (_, Some(b'$')) if matches!(next, Some(b'(' | b'{')) => {
                    (self.flags, self.ident, self.prev_dollar) = (self.flags | W_SPECIAL | W_VAR, false, false);
                    self.push(if next == Some(b'(') { Q_PAREN } else { Q_BRACE })?; self.adv2(pool, &mut rem, true)?;
                }
                (_, Some(b'$')) => {
                    let var = next.is_some_and(is_var_start);
                    (self.flags, self.ident, self.prev_dollar) = (self.flags | W_SPECIAL | if var { W_VAR } else { 0 }, false, !var);
                    self.adv(pool, &mut rem, true)?;
                }
                (_, Some(c)) => {
                    if self.prev_dollar { if is_var_start(c) { self.flags |= W_VAR; } self.prev_dollar = false; }
                    if self.at == self.tok_s { self.ident = syntax::ident_start(c); }
                    else if c == b'=' && self.flags & W_EQ == 0 { if self.ident { self.flags |= W_EQ; } }
                    else if self.flags & W_EQ == 0 { self.ident &= syntax::ident_byte(c); }
                    if matches!(c, b'*' | b'?' | b'[' | b'~' | b'{' | b'}') { self.flags |= W_SPECIAL | match c { b'{' => W_BRACE, b'~' | b'}' => 0, _ => W_GLOB }; }
                    self.adv(pool, &mut rem, true)?;
                }
            }
        }
        Ok(None)
    }
}
