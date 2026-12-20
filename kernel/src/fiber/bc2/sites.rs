//! Candidate command-site analysis reusing bc2's lexer/quote helpers without `Ast::parse_analysis`.
use super::super::sites::{Report, Site, SOURCE_CAP};
use super::super::syntax::{ident_start, identifier, ANALYSIS_ARGV, ANALYSIS_DEPTH, Error, Span, TOKEN_CAP};
use super::lex::{is_var_start, SCAN_STEP};
use super::quote::{decode_ansic_step, AnsiRun};
use crate::mem::{Budget, KBytes, KVec};

const FIELD_CAP: usize = 1024;
const SITE_CAP: usize = 128;
const F_SUB: u8 = 1; const F_GRP: u8 = 2; const F_IF: u8 = 3; const F_LOOP: u8 = 4;
const F_SEL: u8 = 5; const F_CASE: u8 = 6; const F_FUNC: u8 = 7; const F_COPR: u8 = 8;

#[derive(Clone, Copy)]
struct Frame { kind: u8, start: usize, phase: u8, has_name: bool }
#[derive(Clone, Copy)]
struct Fold { len: usize, dyn_: bool, pilot: bool, opaque: bool }
struct Hd { delim: KBytes, strip: bool, quoted: bool }
struct Cmd {
    has_word: bool, has_assign: bool, has_redir: bool, span: Span, name: Option<KBytes>,
    pilot: bool, dyn_: bool, opaque: bool, indet: bool, allow_sc: bool,
    args: KVec<Option<KBytes>>, argc: usize, redirs: usize, redir_ok: bool,
}
impl Cmd {
    fn new(b: &Budget) -> Self {
        Self { has_word: false, has_assign: false, has_redir: false, span: Span::new(0, 0),
            name: None, pilot: true, dyn_: false, opaque: false, indet: false, allow_sc: false,
            args: KVec::new_in(b), argc: 0, redirs: 0, redir_ok: true }
    }
}
struct Ctx<'a, 'w> {
    src: &'a [u8], pos: usize, line: u32, col: u32, tokens: usize, depth: u32,
    hd_lim: u64, hd_used: u64, budget: &'a Budget, work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
    report: Report, fns: KVec<Span>, hds: KVec<Hd>, frames: KVec<Frame>,
    in_cond: bool, cond_st: u8, cond_un: bool, cond_bin: bool, cond_grp: u32, stmt_cmd: bool, after_op: u8, pipe_len: usize, pipe_pre: u8,
    expect_redir: Option<(u8, u32)>, redir_fd: Option<u32>, redir_fd_var: bool, cmd: Cmd,
    fbuf: [u8; FIELD_CAP], sbuf: KBytes, in_arr: bool, pending_opaque: Option<Span>, word_opq: bool,
}
fn is_ws(b: u8) -> bool { matches!(b, b' ' | b'\t' | b'\r') }
fn is_delim(b: u8) -> bool { matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>') }
fn is_idb(b: u8) -> bool { b.is_ascii_alphanumeric() || b == b'_' }
fn is_ext(b: u8) -> bool { matches!(b, b'@' | b'+' | b'*' | b'?' | b'!') }
fn is_compound_kw(w: &[u8]) -> bool { matches!(w, b"if" | b"while" | b"until" | b"for" | b"select" | b"case" | b"{" | b"[[") }
fn is_closed(n: &[u8]) -> bool { matches!(n, b":" | b"true" | b"false" | b"[" | b"test" | b"echo" | b"pwd" | b"ls" | b"cat" | b"grep" | b"printf" | b"mcp_read") }
fn is_cond_un(w: &[u8]) -> bool {
    matches!(w, b"-a" | b"-b" | b"-c" | b"-d" | b"-e" | b"-f" | b"-g" | b"-h" | b"-k" | b"-n" | b"-o" | b"-p" | b"-r" | b"-s" | b"-t" | b"-u" | b"-v" | b"-w" | b"-x" | b"-z" | b"-G" | b"-L" | b"-N" | b"-O" | b"-R" | b"-S")
}
fn is_assign(raw: &[u8]) -> Option<bool> {
    let lhs = raw.get(..raw.iter().position(|&c| c == b'=')?)?;
    let base = lhs.strip_suffix(b"+").unwrap_or(lhs);
    let head = base.split(|&c| c == b'[').next().unwrap_or(b"");
    if head.iter().any(|&c| matches!(c, b'\'' | b'"' | b'\\' | b'$' | b'`')) { return None; }
    if identifier(base) { return Some(false); }
    let (lb, mut d, mut esc) = (base.iter().position(|&c| c == b'[')?, 0u32, false);
    if !base.ends_with(b"]") || !identifier(head) { return None; }
    for (i, &c) in base.get(lb..).unwrap_or(b"").iter().enumerate() { if esc { esc = false; } else if c == b'\\' { esc = true; } else if c == b'[' { d += 1; } else if c == b']' { d -= 1; if d == 0 { return (lb + i + 1 == base.len()).then_some(true); } } }
    None
}
fn sl(src: &[u8], s: usize, e: usize) -> &[u8] { src.get(s..e.min(src.len())).unwrap_or(b"") }
fn fpush_bytes(fbuf: &mut [u8], st: &mut Fold, b: &[u8]) { if let Some(slot) = fbuf.get_mut(st.len..st.len + b.len()) { slot.copy_from_slice(b); } st.len += b.len(); }
fn fpush_src(fbuf: &mut [u8], st: &mut Fold, src: &[u8], s: usize, e: usize) { fpush_bytes(fbuf, st, sl(src, s, e)); }
fn parse_i64(s: &[u8]) -> Option<i64> {
    if s.is_empty() { return None; }
    let (neg, d) = s.strip_prefix(b"-").map_or((false, s), |r| (true, r));
    if d.is_empty() || !d.iter().all(u8::is_ascii_digit) { return None; }
    let v = crate::util::parse_u64(d)?;
    if neg { i64::try_from(v).ok().and_then(i64::checked_neg).or(if v == (i64::MAX as u64) + 1 { Some(i64::MIN) } else { None }) }
    else { i64::try_from(v).ok() }
}
fn is_brace_range(s: &[u8]) -> bool {
    let Some(p1) = s.windows(2).position(|w| w == b"..") else { return false; };
    let (Some(a), Some(rest)) = (s.get(..p1), s.get(p1 + 2..)) else { return false; };
    let (b, st) = match rest.windows(2).position(|w| w == b"..") {
        Some(p2) => (rest.get(..p2).unwrap_or(b""), rest.get(p2 + 2..)),
        None => (rest, None),
    };
    if a.is_empty() || b.is_empty() || st.is_some_and(|x| parse_i64(x).is_none()) { return false; }
    (parse_i64(a).is_some() && parse_i64(b).is_some())
        || (a.len() == 1 && b.len() == 1 && a.first().is_some_and(u8::is_ascii_alphabetic) && b.first().is_some_and(u8::is_ascii_alphabetic))
}
fn is_brace_expand(s: &[u8]) -> bool {
    let (inner, mut d, mut comma, mut dots) = (s.strip_prefix(b"{").unwrap_or(b""), 1u32, false, false);
    for (i, &c) in inner.iter().enumerate() {
        if is_delim(c) { return false; }
        match c {
            b'{' => d += 1,
            b'}' => { d -= 1; if d == 0 { return comma || (dots && is_brace_range(sl(inner, 0, i))); } }
            b',' if d == 1 => comma = true,
            b'.' if d == 1 && inner.get(i + 1) == Some(&b'.') => dots = true,
            _ => {}
        }
    }
    false
}
fn has_opq(b: &[u8]) -> bool { b.iter().any(|&c| matches!(c, b'$' | b'`' | b'<' | b'>')) }
fn skip_q(src: &[u8], mut i: usize, lim: usize, q: u8) -> usize {
    while i < lim { match src.get(i) { Some(b'\\') if q == b'"' => i = (i + 2).min(lim), Some(&c) if c == q => return i + 1, _ => i += 1 } }
    i
}
fn find_glob_bracket(raw: &[u8]) -> Option<usize> {
    let mut i = 1 + usize::from(matches!(raw.get(1), Some(b'!' | b'^')));
    if raw.get(i) == Some(&b']') { i += 1; }
    while i < raw.len() {
        match raw.get(i).copied().unwrap_or(0) {
            b'\\' if i + 1 < raw.len() => i += 2,
            b'[' if raw.get(i + 1).is_some_and(|c| matches!(c, b':' | b'.' | b'=')) => { let d = raw[i + 1]; i += 2; while i + 1 < raw.len() && !(raw[i] == d && raw[i + 1] == b']') { i += 1; } i = (i + 2).min(raw.len()); }
            b']' => return Some(i), _ => i += 1,
        }
    }
    None
}
fn sub_assign_end(src: &[u8], start: usize, lim: usize) -> Option<usize> {
    let (mut i, mut d) = (start + 1, 1u32);
    while i < lim && d > 0 { match src.get(i).copied()? { b'\\' => i += 2, q @ (b'\'' | b'"') => i = skip_q(src, i + 1, lim, q), b'[' => { d += 1; i += 1; } b']' => { d -= 1; i += 1; } b'\n' => return None, _ => i += 1 } }
    (d == 0 && matches!(src.get(i..), Some([b'=', ..]) | Some([b'+', b'=', ..]))).then_some(i)
}
fn scan_tok_end(src: &[u8], start: usize, mut i: usize, lim: usize, mut sub_end: usize) -> usize {
    let mut qd = false;
    while i < lim {
        let c = src.get(i).copied().unwrap_or(0); if i >= sub_end && is_delim(c) { break; }
        match c {
            b'\\' => i = (i + 2).min(lim),
            q @ (b'\'' | b'"') => { qd = true; i = skip_q(src, i + 1, lim, q); }
            b'$' if matches!(src.get(i + 1), Some(b'(' | b'{')) => { let (o, cl) = if src.get(i + 1) == Some(&b'(') { (b'(', b')') } else { (b'{', b'}') }; let mut d = 1u32; i += 2; while i < lim && d > 0 { match src.get(i) { Some(b'\\') => i += 2, Some(&x) if x == o => { d += 1; i += 1; } Some(&x) if x == cl => { d -= 1; i += 1; } _ => i += 1 } } }
            b'`' => { i += 1; while i < lim { match src.get(i) { Some(b'\\') => i += 2, Some(b'`') => { i += 1; break; } _ => i += 1 } } }
            b'[' if !qd && i >= sub_end && identifier(sl(src, start, i)) => { if let Some(e) = sub_assign_end(src, i, lim) { sub_end = e; i = e; } else { i += 1; } }
            b'=' if !qd && i >= sub_end && src.get(i + 1) == Some(&b'(') && is_assign(sl(src, start, i + 1)).is_some() => { let mut d = 1u32; i += 2; while i < lim && d > 0 { match src.get(i) { Some(b'\\') => i += 2, Some(b'(') => { d += 1; i += 1; } Some(b')') => { d -= 1; i += 1; } _ => i += 1 } } }
            _ => i += 1,
        }
    }
    i
}

impl<'a, 'w> Ctx<'a, 'w> {
    fn charge(&mut self, n: u64) -> Result<(), Error> { (self.work)(n).map_err(|()| Error::Work) }
    fn err(&self, msg: &'static str) -> Error {
        Error::Parser { line: self.line, col: self.col,
            message: crate::util::bytes_in(msg.as_bytes(), self.budget).unwrap_or_else(|_| KBytes::new_in(self.budget)) }
    }
    fn d_push(&mut self) -> Result<(), Error> { self.depth = self.depth.checked_add(1).ok_or(Error::Work)?; if self.depth > ANALYSIS_DEPTH { Err(Error::Work) } else { Ok(()) } }
    fn d_pop(&mut self) { self.depth = self.depth.saturating_sub(1); }
    fn peek(&self) -> Option<u8> { self.src.get(self.pos).copied() }
    fn peek_at(&self, k: usize) -> Option<u8> { self.src.get(self.pos + k).copied() }
    fn bump(&mut self) -> Option<u8> { let b = *self.src.get(self.pos)?; self.pos += 1; if b == b'\n' { self.line += 1; self.col = 1; } else { self.col += 1; } Some(b) }
    fn bump_u(&mut self) {
        let Some(b) = self.peek() else { return }; if b < 0x80 { self.bump(); return; }
        if let Some(ch) = sl(self.src, self.pos, self.pos + 4).utf8_chunks().next().and_then(|c| c.valid().chars().next()) { self.pos += ch.len_utf8(); self.col += ch.len_utf16() as u32; } else { self.pos += 1; self.col += 1; }
    }
    fn tick(&mut self) -> Result<(), Error> { self.tokens += 1; if self.tokens > TOKEN_CAP { Err(Error::Work) } else { self.charge(1) } }
    fn skip_ws(&mut self) -> Result<(), Error> {
        let mut run = 0u64;
        loop { match self.peek() { Some(b) if is_ws(b) => { self.bump(); run += 1; if run % SCAN_STEP as u64 == 0 { self.charge(1)?; } } Some(b'\\') if self.peek_at(1) == Some(b'\n') => { self.bump(); self.bump(); self.charge(1)?; } Some(b'#') => { while self.peek().is_some_and(|c| c != b'\n') { self.bump(); run += 1; if run % 32 == 0 { self.charge(1)?; } } break; } _ => break } }
        if run > 0 { self.charge(run.div_ceil(32))?; } Ok(())
    }
    fn opaque_site(&mut self, span: Span) -> Result<(), Error> {
        self.report.opaque = true; self.report.pilot = false;
        if span.is_empty() { return Ok(()); }
        for i in 0..self.report.sites.len() { self.charge(1)?; let s = &self.report.sites[i]; if s.span == span && s.name.is_none() && s.args.is_empty() { return Ok(()); } }
        if self.report.sites.len() == SITE_CAP { return Err(Error::Work); }
        Ok(self.report.sites.try_push(Site { span, name: None, args: KVec::new_in(self.budget), dynamic: true, indeterminate: true })?)
    }
    fn flush_pending_opaque(&mut self, end: usize) -> Result<(), Error> {
        if let Some(sp) = self.pending_opaque.take() { let mut e = end; while e > sp.start as usize && is_ws(self.src.get(e - 1).copied().unwrap_or(0)) { e -= 1; } self.opaque_site(Span::new(sp.start as usize, e))?; } Ok(())
    }
    fn shallow(&mut self, path: &[u8]) -> Result<bool, Error> {
        self.charge((path.len() as u64).div_ceil(32))?; if path.contains(&0) { return Ok(false); }
        let (mut d, mut scr) = (usize::from(!path.starts_with(b"/")), false);
        for c in path.split(|&b| b == b'/') { self.charge(1)?; match c { b"" | b"." => {} b".." => d = d.saturating_sub(1), _ => { if d == 0 { scr = c == b"scratch"; } d += 1; } } }
        Ok(!scr || d <= 2)
    }
    fn ffin(&mut self, st: Fold) -> Result<(Option<KBytes>, bool, bool), Error> {
        if st.dyn_ { return Ok((None, st.pilot, st.opaque)); } if st.len > FIELD_CAP { return Err(Error::Work); }
        self.charge((st.len as u64).div_ceil(32))?;
        if self.fbuf.get(..st.len).is_some_and(|b| core::str::from_utf8(b).is_ok()) { Ok((Some(crate::util::bytes_in(self.fbuf.get(..st.len).ok_or(Error::Work)?, self.budget)?), st.pilot, st.opaque)) } else { Ok((None, st.pilot, true)) }
    }
    fn end_pipe(&mut self) {
        if self.after_op == 1 && !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir { self.report.pilot = false; }
        self.after_op = 0;
    }
    fn flush_cmd(&mut self) -> Result<(), Error> {
        self.redir_fd = None; self.redir_fd_var = false;
        if !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir { return Ok(()); }
        let c = core::mem::replace(&mut self.cmd, Cmd::new(self.budget));
        if c.has_assign { self.report.pilot = false; }
        if c.has_redir { self.report.pilot &= c.redirs == 1 && c.redir_ok && !c.has_assign; }
        if !c.has_word { self.report.pilot = false; return Ok(()); }
        if self.report.sites.len() == SITE_CAP || c.argc >= ANALYSIS_ARGV { return Err(Error::Work); }
        self.report.opaque |= c.opaque; self.report.pilot &= c.pilot && !c.indet;
        if c.name.is_none() && c.args.is_empty() && c.dyn_ && c.indet
            && self.report.sites.iter().any(|s| s.span == c.span && s.name.is_none() && s.args.is_empty())
        {
            return Ok(());
        }
        Ok(self.report.sites.try_push(Site { span: c.span, dynamic: c.dyn_, indeterminate: c.indet, name: c.name, args: c.args })?)
    }
    fn close_coproc(&mut self, end: usize) -> Result<(), Error> {
        let mut e = end; while e > 0 && is_ws(self.src.get(e - 1).copied().unwrap_or(0)) { e -= 1; }
        while let Some(f) = self.frames.last().filter(|f| f.kind == F_COPR && f.phase == 2) { let start = f.start; self.frames.pop(); self.d_pop(); self.opaque_site(Span::new(start, e.max(start)))?; }
        Ok(())
    }
    fn heredocs(&mut self) -> Result<(), Error> {
        let hds = core::mem::replace(&mut self.hds, KVec::new_in(self.budget));
        for hd in hds.iter() {
            let (bs, mut be, mut joined, mut found, mut lines) = (self.pos, self.pos, false, false, KVec::<(usize, usize)>::new_in(self.budget));
            while self.pos < self.src.len() {
                let ls = self.pos; while let Some(b) = self.peek() { self.bump(); if b == b'\n' { break; } }
                let (le, nl) = (self.pos, self.pos > ls && self.src.get(self.pos - 1) == Some(&b'\n'));
                let l0 = sl(self.src, ls, le).strip_suffix(b"\n").unwrap_or(sl(self.src, ls, le));
                let l = if hd.strip { let s = l0.iter().position(|&b| b != b'\t').unwrap_or(l0.len()); l0.get(s..).unwrap_or(b"") } else { l0 };
                self.charge(1 + ((le - ls) as u64).div_ceil(32))?; be = le;
                if l == hd.delim.as_slice() { found = true; break; }
                self.hd_used = self.hd_used.saturating_add((le - ls) as u64);
                if self.hd_used > self.hd_lim { return Err(Error::Work); }
                if !hd.quoted { if nl && l.iter().rev().take_while(|&&c| c == b'\\').count() % 2 == 1 { joined = true; } lines.try_push((ls, le))?; }
            }
            if hd.quoted || lines.is_empty() { continue; }
            let sv = (self.pos, self.line, self.col);
            if joined || !found {
                let (mut pd, mut sub) = (false, false);
                for &(ls, le) in lines.iter() {
                    let (mut i, mut esc) = (ls, false);
                    while i < le {
                        let c = self.src.get(i).copied().unwrap_or(0); i += 1;
                        if esc { esc = false; pd = false; continue; }
                        if c == b'\\' { esc = true; continue; }
                        if c == b'`' || (pd && c == b'(' && self.src.get(i).copied() != Some(b'(')) { sub = true; }
                        if pd && c == b'{' && sl(self.src, i, le).iter().take_while(|&&x| x != b'}').any(|&x| x == b'[' || x == b'@') { sub = true; }
                        pd = c == b'$';
                    }
                }
                if sub { self.opaque_site(Span::new(bs, be))?; }
            } else {
                for &(ls, le) in lines.iter() {
                    self.pos = ls;
                    while self.pos < le { match self.peek() { Some(b'\\') => { self.bump(); if self.pos < le { self.bump(); } self.charge(1)?; } Some(b'$') | Some(b'`') if !self.scan_dollar(true, &mut Fold { len: 0, dyn_: true, pilot: false, opaque: false }, le)? => { self.bump(); } Some(b'$') | Some(b'`') => {} _ => { self.bump(); } } }
                }
                if core::mem::take(&mut self.word_opq) { self.opaque_site(Span::new(bs, be))?; }
            }
            (self.pos, self.line, self.col) = sv;
        }
        Ok(())
    }
    // Handles `$(`, `$((`, `${`, `` ` ``; returns false when the byte is not a compound expansion.
    fn scan_dollar(&mut self, dq: bool, st: &mut Fold, lim: usize) -> Result<bool, Error> {
        match (self.peek(), self.peek_at(1), self.peek_at(2)) {
            (Some(b'$'), Some(b'('), Some(b'(')) => { st.dyn_ = true; st.pilot = false; self.report.pilot = false; self.bump(); self.bump(); self.bump(); self.scan_arith(lim, true, false)?; Ok(true) }
            (Some(b'$'), Some(b'('), _) => { st.dyn_ = true; st.pilot = false; self.report.pilot = false; self.bump(); self.bump(); self.scan_subst(b')', lim)?; Ok(true) }
            (Some(b'$'), Some(b'{'), _) => { self.bump(); self.bump(); if dq { self.scan_param(true, st, lim)?; } else { st.dyn_ = true; st.pilot = false; let mut p = *st; self.scan_param(false, &mut p, lim)?; st.opaque |= p.opaque; } Ok(true) }
            (Some(b'`'), _, _) => { st.dyn_ = true; st.pilot = false; self.report.pilot = false; let bs = self.pos; self.bump(); self.scan_bt(bs, dq, lim)?; Ok(true) }
            _ => Ok(false),
        }
    }
    fn scan_bt(&mut self, bs: usize, dq: bool, lim: usize) -> Result<(), Error> {
        self.d_push()?;
        let (mut esc, mut closed) = (false, false);
        while self.pos < lim {
            let b = self.bump().unwrap_or(0); self.charge(1)?;
            if b == b'\\' {
                if let Some(nx) = self.peek() {
                    if matches!(nx, b'$' | b'`' | b'\\') || (dq && nx == b'"') { esc = true; }
                    if self.pos < lim { self.bump(); }
                }
                continue;
            }
            if b == b'`' { closed = true; break; }
        }
        if !closed { self.d_pop(); return Err(self.err("unexpected EOF while looking for matching ``'")); }
        let be = self.pos;
        if esc { self.d_pop(); return self.opaque_site(Span::new(bs, be)); }
        let (r, toks, hdu, opq, mut sfns, mut ssites) = {
            let mut sub = Ctx::new(sl(self.src, 0, be - 1), self.hd_lim, self.budget, self.work);
            (sub.pos, sub.line, sub.col, sub.tokens, sub.depth, sub.hd_used, sub.report.pilot) = (bs + 1, self.line, self.col, self.tokens, self.depth, self.hd_used, false);
            (sub.run(None), sub.tokens, sub.hd_used, sub.report.opaque, sub.fns, sub.report.sites)
        };
        (self.tokens, self.hd_used) = (toks, hdu); self.d_pop(); r?; self.report.opaque |= opq; self.report.pilot = false;
        for f in sfns.iter() { self.fns.try_push(*f)?; } sfns.clear();
        while let Some(s) = ssites.pop() { if self.report.sites.len() == SITE_CAP { return Err(Error::Work); } self.report.sites.try_push(s)?; }
        Ok(())
    }
    fn scan_subst(&mut self, close: u8, lim: usize) -> Result<(), Error> {
        self.d_push()?;
        let orig = self.src; self.src = sl(orig, 0, lim);
        let sv = (self.in_cond, self.cond_st, self.cond_un, self.cond_bin, self.cond_grp, self.stmt_cmd, self.after_op, self.in_arr, self.pipe_len, self.pipe_pre, self.expect_redir.take(), self.pending_opaque.take(), self.word_opq);
        let sc = core::mem::replace(&mut self.cmd, Cmd::new(self.budget));
        let sf = core::mem::replace(&mut self.frames, KVec::new_in(self.budget));
        let sh = core::mem::replace(&mut self.hds, KVec::new_in(self.budget));
        (self.in_cond, self.cond_st, self.cond_un, self.cond_bin, self.cond_grp, self.stmt_cmd, self.after_op, self.in_arr, self.pipe_len, self.pipe_pre, self.word_opq) = (false, 0, false, false, 0, false, 0, false, 0, 0, false);
        let res = self.run(Some(close));
        (self.src, self.cmd, self.frames, self.hds) = (orig, sc, sf, sh);
        (self.in_cond, self.cond_st, self.cond_un, self.cond_bin, self.cond_grp, self.stmt_cmd, self.after_op, self.in_arr, self.pipe_len, self.pipe_pre, self.expect_redir, self.pending_opaque, self.word_opq) = sv;
        self.d_pop(); res
    }
    fn scan_arith(&mut self, lim: usize, exp: bool, cfor: bool) -> Result<(), Error> {
        let start = self.pos.saturating_sub(if exp { 3 } else { 2 });
        if exp { self.d_push()?; }
        let (closed, bad_k) = self.scan_arith_inner(lim, 0, cfor)?;
        if exp { self.d_pop(); }
        if !closed { return Err(self.err("Expected `))'")); } if bad_k { self.opaque_site(Span::new(start, self.pos))?; }
        Ok(())
    }
    fn scan_arith_inner(&mut self, lim: usize, close: u8, cfor: bool) -> Result<(bool, bool), Error> {
        let (mut pd, mut closed, mut bad_k, mut semis, mut lnb, mut bend, mut qm, mut ws) = (0u32, false, false, 0u8, 0u8, false, 0u32, false);
        let mut dummy = Fold { len: 0, dyn_: true, pilot: false, opaque: false };
        while self.pos < lim {
            let b = self.peek().unwrap_or(0); self.charge(1)?;
            if is_ws(b) || b == b'\n' { ws = true; self.bump(); continue; }
            if cfor && pd == 0 && semis >= 3 && !(b == b')' && self.peek_at(1) == Some(b')')) { return Err(self.err("syntax error")); }
            let adj_op = ws && (lnb.is_ascii_alphanumeric() || matches!(lnb, b'_' | b')' | b']'));
            match b {
                b'(' => { self.d_push()?; pd += 1; self.bump(); (lnb, bend, ws) = (b'(', false, false); }
                b')' if pd > 0 => { pd -= 1; self.d_pop(); self.bump(); (lnb, bend, ws) = (b')', false, false); }
                b')' if close == 0 && self.peek_at(1) == Some(b')') => { bad_k |= bend || qm > 0; self.bump(); self.bump(); closed = true; break; }
                b']' if close == b']' && pd == 0 => { bad_k |= bend || qm > 0; self.bump(); closed = true; break; }
                b';' if cfor && pd == 0 => { semis = semis.saturating_add(1); self.bump(); (lnb, bend, ws) = (b';', false, false); }
                b';' | b'{' | b'}' => { bad_k = true; self.bump(); (lnb, bend, ws) = (b, false, false); }
                b'?' => { qm += 1; self.bump(); (lnb, bend, ws) = (b'?', true, false); }
                b':' => { if qm == 0 { bad_k = true; } else { qm -= 1; } self.bump(); (lnb, bend, ws) = (b':', true, false); }
                b'[' => {
                    (lnb, bend, ws) = (b']', false, false); self.bump();
                    let (qk, saved) = (matches!(self.peek(), Some(b'"' | b'\'')), self.report.sites.len());
                    if qk {
                        let (mut bd, mut kb) = (1u32, false);
                        while self.pos < lim && bd > 0 { match self.peek().unwrap_or(0) { b'[' => { bd += 1; self.bump(); } b']' => { bd -= 1; self.bump(); } b'$' | b'`' if self.scan_dollar(false, &mut dummy, lim)? => { kb = true; } b'`' | b'$' | b'<' | b'>' => { kb = true; self.bump(); } _ => { self.bump(); } } }
                        if kb { bad_k = true; self.report.sites.truncate(saved); }
                    } else { let (_, bk) = self.scan_arith_inner(lim, b']', false)?; bad_k |= bk; }
                    if self.peek() == Some(b'[') { bad_k = true; }
                }
                b'$' if self.peek_at(1) == Some(b'{') => { bad_k = true; self.scan_dollar(false, &mut dummy, lim)?; (lnb, bend, ws) = (b'a', false, false); }
                b'$' | b'`' if self.scan_dollar(false, &mut dummy, lim)? => { bad_k |= core::mem::take(&mut self.word_opq); (lnb, bend, ws) = (b'a', false, false); }
                b'+' | b'-' if self.peek_at(1) == Some(b) && (lnb.is_ascii_alphanumeric() || matches!(lnb, b'_' | b')' | b']')) => { self.bump(); self.bump(); (lnb, bend, ws) = (b'a', false, false); }
                b'0'..=b'9' if !lnb.is_ascii_alphanumeric() && lnb != b'_' || ws => {
                    if adj_op { bad_k = true; }
                    let ns = self.pos; while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_') { self.bump(); }
                    let lit = sl(self.src, ns, self.pos);
                    if self.peek() == Some(b'[') { bad_k = true; }
                    if self.peek() == Some(b'#') {
                        self.bump(); let ds = self.pos;
                        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'@')) { self.bump(); }
                        let base = crate::util::parse_u64(lit).unwrap_or(0); let digs = sl(self.src, ds, self.pos);
                        if !(2..=64).contains(&base) || digs.is_empty() || digs.iter().any(|&c| { let v = match c { b'0'..=b'9' => (c - b'0') as u64, b'a'..=b'z' => (c - b'a' + 10) as u64, b'A'..=b'Z' => (c - b'A' + 36) as u64, b'@' => 62, b'_' => 63, _ => 99 }; v >= base }) { bad_k = true; }
                    } else if let Some(h) = lit.strip_prefix(b"0x").or_else(|| lit.strip_prefix(b"0X")) {
                        if h.is_empty() || !h.iter().all(u8::is_ascii_hexdigit) { bad_k = true; }
                    } else if lit.starts_with(b"0") && lit.len() > 1 && !lit.iter().all(|&c| matches!(c, b'0'..=b'7')) { bad_k = true; }
                    else if !lit.iter().all(u8::is_ascii_digit) { bad_k = true; }
                    (lnb, bend, ws) = (b'0', false, false);
                }
                _ => { if adj_op && (b.is_ascii_alphabetic() || b == b'_') { bad_k = true; } lnb = b; bend = matches!(b, b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'=' | b'<' | b'>' | b'!' | b'~' | b','); ws = false; self.bump_u(); }
            }
        }
        while pd > 0 { self.d_pop(); pd -= 1; }
        Ok((closed, bad_k))
    }
    fn scan_param(&mut self, dq: bool, st: &mut Fold, lim: usize) -> Result<(), Error> {
        let (start, has_len, has_bang) = (self.pos, self.peek() == Some(b'#'), self.peek() == Some(b'!'));
        let (mut brk_opq, mut bang_arr, mut ne) = (false, false, start);
        if has_len || has_bang { self.bump(); }
        let name_start = self.pos;
        if self.peek().is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | b'%')) { self.word_opq = true; }
        while self.pos < lim {
            let b = self.peek().unwrap_or(0);
            if b == b'}' { self.bump(); ne = self.pos.saturating_sub(1); return self.finish_param(dq, st, start, ne, brk_opq, false); }
            if b == b'[' {
                self.bump(); let (ss, mut bd) = (self.pos, 1u32);
                while self.pos < lim && bd > 0 { match self.peek().unwrap_or(0) { b'[' => { bd += 1; self.bump(); } b']' => { bd -= 1; self.bump(); } _ => self.bump_u() } }
                if has_bang && matches!(sl(self.src, ss, self.pos.saturating_sub(1)), b"@" | b"*") { bang_arr = true; } else { brk_opq = true; }
                continue;
            }
            if matches!(b, b':' | b'-' | b'=' | b'?' | b'+' | b'#' | b'%' | b'/' | b'^' | b',' | b'@' | b'~') {
                if bang_arr { brk_opq = true; }
                if has_len && self.pos > name_start && b == b':' { self.word_opq = true; }
                else if has_len && self.pos > name_start && matches!(b, b'-' | b'=' | b'?' | b'+' | b'/' | b'^' | b',' | b'%' | b'~') { return Err(self.err("bad substitution")); }
                ne = self.pos; break;
            }
            if b == b'!' && self.pos > name_start { return Err(self.err("bad substitution")); }
            self.bump();
        }
        if ne == start { ne = self.pos; }
        let mut d = 1u32;
        if ne > name_start && !has_bang && self.peek() == Some(b'@') && !(self.peek_at(1).is_some_and(|c| matches!(c, b'Q' | b'E' | b'A' | b'a' | b'K' | b'k' | b'U' | b'u' | b'L')) && self.peek_at(2) == Some(b'}')) { self.word_opq = true; }
        while self.pos < lim && d > 0 {
            match self.peek().unwrap_or(0) {
                b'}' => { self.bump(); d -= 1; } b'{' => { d += 1; self.bump(); } b'\\' => { self.bump(); self.bump(); }
                b'\'' => { self.bump(); while self.pos < lim { if self.bump() == Some(b'\'') { break; } } }
                b'"' => { self.bump(); self.scan_dq(st, lim)?; } b'$' | b'`' if self.scan_dollar(dq, st, lim)? => {}
                b'[' => { let te = scan_tok_end(self.src, self.pos, self.pos, lim, 0); if let Some(rel) = find_glob_bracket(sl(self.src, self.pos, te)) { if has_opq(sl(self.src, self.pos, self.pos + rel + 1)) { self.word_opq = true; } } self.bump(); }
                _ => self.bump_u(),
            }
        }
        if d != 0 { return Err(self.err("unexpected EOF while looking for matching `}'")); }
        self.finish_param(dq, st, start, ne, brk_opq, true)
    }
    fn finish_param(&mut self, dq: bool, st: &mut Fold, start: usize, ne: usize, brk: bool, has_op: bool) -> Result<(), Error> {
        let simple = identifier(sl(self.src, start, ne));
        self.charge((ne.saturating_sub(start) as u64).div_ceil(32))?;
        if brk { self.word_opq = true; }
        st.dyn_ = true;
        if !(dq && !has_op && simple) { st.pilot = false; self.report.pilot = false; }
        Ok(())
    }
    fn scan_dq(&mut self, st: &mut Fold, lim: usize) -> Result<(), Error> {
        let mut closed = false;
        while self.pos < lim {
            match self.peek().unwrap_or(0) {
                b'"' => { self.bump(); closed = true; break; }
                b'\\' => { self.bump(); match self.peek() { Some(b'\n') => { self.bump(); } Some(c) if matches!(c, b'$' | b'`' | b'"' | b'\\') => { let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, st, self.src, s, self.pos); } _ => fpush_bytes(&mut self.fbuf, st, b"\\") } self.charge(1)?; }
                b'$' | b'`' if self.scan_dollar(true, st, lim)? => {}
                b'$' if self.peek_at(1).is_some_and(is_var_start) => {
                    self.bump(); let ns = self.pos; if ident_start(self.peek().unwrap_or(0)) { while self.peek().is_some_and(is_idb) { self.bump(); } } else { self.bump(); }
                    let simple = identifier(sl(self.src, ns, self.pos)); self.charge((self.pos.saturating_sub(ns) as u64).div_ceil(32))?; st.dyn_ = true; st.pilot &= simple;
                }
                _ => { let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, st, self.src, s, self.pos); self.charge(1)?; }
            }
        }
        if !closed { return Err(self.err("unexpected EOF while looking for matching `\"'")); } Ok(())
    }
    fn scan_ansic(&mut self, st: &mut Fold, lim: usize) -> Result<(), Error> {
        st.pilot = false; self.report.pilot = false; self.sbuf.clear();
        let (mut run, mut closed, mut end, mut esc) = (AnsiRun::default(), false, self.pos, false);
        while end < lim { let c = *self.src.get(end).unwrap_or(&0); if esc { esc = false; } else if c == b'\\' { esc = true; } else if c == b'\'' { break; } end += 1; }
        while self.pos < end { let used = decode_ansic_step(sl(self.src, self.pos, end.min(self.pos + 6)), &mut run, &mut self.sbuf)?; if used == 0 { break; } for _ in 0..used { self.bump(); } self.charge(1)?; }
        if self.peek() == Some(b'\'') { self.bump(); closed = true; } run.flush(&mut self.sbuf)?;
        if !closed { return Err(self.err("unexpected EOF while looking for matching `''")); }
        if core::str::from_utf8(self.sbuf.as_slice()).is_err() { st.opaque = true; } fpush_bytes(&mut self.fbuf, st, self.sbuf.as_slice()); Ok(())
    }
    fn scan_extglob(&mut self, lim: usize) -> Result<bool, Error> {
        let (mut d, mut dqs, mut bad, mut pi, mut parens) = (0u32, 0u32, false, 0usize, [false; 65]);
        while self.pos < lim {
            let b = self.peek().unwrap_or(0); self.charge(1)?;
            if b == b'"' { self.bump(); if dqs > 0 { self.d_pop(); dqs -= 1; } else { self.d_push()?; dqs += 1; } continue; }
            if is_ext(b) && self.peek_at(1) == Some(b'(') { self.d_push()?; d += 1; if let Some(s) = parens.get_mut(pi) { *s = true; } pi += 1; self.bump(); self.bump(); continue; }
            if b == b'(' { if let Some(s) = parens.get_mut(pi) { *s = false; } pi += 1; self.bump(); continue; }
            if b == b')' && pi > 0 { pi -= 1; if parens.get(pi).copied().unwrap_or(false) { self.d_pop(); d -= 1; } self.bump(); if d == 0 { break; } continue; }
            if matches!(b, b'$' | b'`' | b'<' | b'>') { bad = true; } self.bump_u();
        }
        while dqs > 0 { self.d_pop(); dqs -= 1; }
        let ok = d == 0; while d > 0 { self.d_pop(); d -= 1; }
        if ok && bad { self.word_opq = true; } Ok(ok)
    }
    fn scan_regex(&mut self, lim: usize) -> Result<Span, Error> {
        let (start, mut pd, mut sub_end, mut st) = (self.pos, 0u32, 0usize, Fold { len: 0, dyn_: true, pilot: false, opaque: false });
        while self.pos < lim {
            let Some(b) = self.peek() else { break };
            if pd == 0 && self.pos >= sub_end && (is_ws(b) || b == b'\n' || b == b')' || (b == b']' && self.peek_at(1) == Some(b']')) || matches!((b, self.peek_at(1)), (b'&', Some(b'&')) | (b'|', Some(b'|')))) { break; }
            self.charge(1)?;
            match b {
                b'(' => { pd += 1; self.bump(); } b')' if pd > 0 => { pd -= 1; self.bump(); }
                b'[' if pd == 0 && self.pos >= sub_end => {
                    if identifier(sl(self.src, start, self.pos)) { if let Some(e) = sub_assign_end(self.src, self.pos, lim) { if has_opq(sl(self.src, self.pos, e)) { self.opaque_site(Span::new(start, e))?; } sub_end = e; } }
                    let te = scan_tok_end(self.src, start, self.pos, lim, sub_end);
                    if let Some(rel) = find_glob_bracket(sl(self.src, self.pos, te)) { if has_opq(sl(self.src, self.pos, self.pos + rel + 1)) { self.opaque_site(Span::new(start, te))?; } while self.pos < te.min(self.pos + rel + 1) { self.bump_u(); } } else { self.bump(); }
                }
                b'\'' => { self.bump(); let mut ok = false; while self.pos < lim { if self.bump() == Some(b'\'') { ok = true; break; } } if !ok { return Err(self.err("unexpected EOF")); } }
                b'"' => { self.bump(); self.scan_dq(&mut st, lim)?; } b'\\' => { self.bump(); if self.pos < lim { self.bump_u(); } }
                b'$' | b'`' if self.scan_dollar(false, &mut st, lim)? => {} _ => self.bump_u(),
            }
        }
        if self.pos == start { return Err(self.err("Expected regex pattern after =~")); } Ok(Span::new(start, self.pos))
    }
    fn scan_word(&mut self, lim: usize) -> Result<(Span, Option<KBytes>, bool, bool, bool), Error> {
        let (start, mut quoted, mut arr_d, mut sub_end, mut can_rb) = (self.pos, false, 0u32, 0usize, true);
        let mut st = Fold { len: 0, dyn_: false, pilot: true, opaque: false };
        self.word_opq = false;
        while self.pos < lim {
            let Some(b) = self.peek() else { break };
            if arr_d == 0 && self.pos >= sub_end && is_delim(b) { break; }
            self.charge(1)?;
            if arr_d == 0 && !quoted && self.cmd.has_word && !self.in_cond && b == b'=' && self.peek_at(1) == Some(b'(') && is_assign(sl(self.src, start, self.pos + 1)).is_some() {
                fpush_bytes(&mut self.fbuf, &mut st, b"=("); self.bump(); self.bump(); arr_d = 1; continue;
            }
            if arr_d > 0 && matches!(b, b'(' | b')') {
                if b == b'(' { arr_d += 1; } else { arr_d -= 1; }
                fpush_bytes(&mut self.fbuf, &mut st, &[b]); self.bump(); continue;
            }
            match b {
                b'\'' => { quoted = true; self.bump(); let (s, mut ok) = (self.pos, false); while self.pos < lim { if self.peek() == Some(b'\'') { self.bump(); ok = true; break; } self.bump_u(); if (self.pos - s) % 32 == 0 { self.charge(1)?; } } if !ok { return Err(self.err("unexpected EOF while looking for matching `''")); } fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos - 1); }
                b'"' => { quoted = true; self.bump(); self.scan_dq(&mut st, lim)?; }
                b'\\' => { self.bump(); match self.peek() { Some(b'\n') => { self.bump(); } Some(_) => { quoted = true; let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos); } None => fpush_bytes(&mut self.fbuf, &mut st, b"\\") } }
                b'$' if self.peek_at(1) == Some(b'\'') => { quoted = true; self.bump(); self.bump(); self.scan_ansic(&mut st, lim)?; }
                b'$' if self.peek_at(1) == Some(b'"') => { quoted = true; st.pilot = false; self.report.pilot = false; self.bump(); self.bump(); self.scan_dq(&mut st, lim)?; }
                b'$' | b'`' if self.scan_dollar(false, &mut st, lim)? => {}
                b'$' if self.peek_at(1).is_some_and(is_var_start) => { st.dyn_ = true; st.pilot = false; self.bump(); if ident_start(self.peek().unwrap_or(0)) { while self.peek().is_some_and(is_idb) { self.bump(); } } else { self.bump(); } }
                b'!' if self.pos == start && self.peek_at(1) == Some(b'(') && (!self.in_cond || self.cond_st != 5) => { fpush_bytes(&mut self.fbuf, &mut st, b"!"); self.bump(); break; }
                c if is_ext(c) && self.peek_at(1) == Some(b'(') && (c != b'!' || self.pos > start || (self.in_cond && self.cond_st == 5)) => {
                    let sv = (self.pos, self.line, self.col);
                    if self.scan_extglob(lim)? { st.dyn_ = true; st.pilot = false; }
                    else { (self.pos, self.line, self.col) = sv; let s = self.pos; self.bump(); self.bump(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos); }
                }
                b'=' if !quoted && self.peek_at(1) == Some(b'(') && is_assign(sl(self.src, start, self.pos + 1)).is_some() && (self.expect_redir.is_some() || self.in_cond || self.in_arr || self.frames.last().is_some_and(|f| (f.kind == F_LOOP && f.phase == 2) || f.kind == F_CASE)) => {
                    let mut d = 1u32; let s = self.pos; self.bump(); self.bump();
                    while self.pos < lim && d > 0 { match self.bump() { Some(b'\\') => { self.bump(); } Some(b'(') => d += 1, Some(b')') => d -= 1, _ => {} } }
                    fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos);
                }
                b'{' if is_brace_expand(sl(self.src, self.pos, lim)) => { st.dyn_ = true; st.pilot = false; self.bump(); }
                b'[' if can_rb => {
                    if !quoted && self.pos >= sub_end && identifier(sl(self.src, start, self.pos)) { if let Some(e) = sub_assign_end(self.src, self.pos, lim) { sub_end = e; } }
                    let te = scan_tok_end(self.src, start, self.pos, lim, sub_end);
                    if let Some(rel) = find_glob_bracket(sl(self.src, self.pos, te)) {
                        let gs = sl(self.src, self.pos, self.pos + rel + 1);
                        if !self.expect_redir.is_some_and(|(m, _)| m == 4 || m == 5) && has_opq(gs) { self.word_opq = true; }
                        let (mut q, mut esc) = (0u8, false);
                        for &c in gs { if esc { esc = false; } else if q == b'\'' { if c == b'\'' { q = 0; } } else if c == b'\\' { esc = true; } else if q == b'"' { if c == b'"' { q = 0; } } else if c == b'\'' || c == b'"' { q = c; } }
                        let target = if q != 0 { if !sl(self.src, self.pos + rel + 1, te).contains(&q) { return Err(self.err("unexpected EOF")); } te } else { self.pos + rel + 1 };
                        while self.pos < target { self.bump_u(); }
                        st.dyn_ = true; st.pilot = false;
                    } else { can_rb = false; let s = self.pos; self.bump(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos); }
                }
                b'*' | b'?' => { st.dyn_ = true; st.pilot = false; self.bump(); }
                b'~' if self.pos == start => { st.dyn_ = true; st.pilot = false; self.bump(); }
                _ => { let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos); }
            }
        }
        let span = Span::new(start, self.pos);
        if core::mem::take(&mut self.word_opq) { self.opaque_site(span)?; }
        let (val, pilot, opaque) = self.ffin(st)?;
        Ok((span, val, pilot, opaque, quoted))
    }
    fn mark_if(&mut self) { if let Some(f) = self.frames.last_mut().filter(|f| (f.kind == F_IF && f.phase > 0) || (matches!(f.kind, F_LOOP | F_SEL) && f.phase == 4)) { f.has_name = true; } }
    fn is_arith_dparen(&self, lim: usize) -> bool {
        let (mut i, mut d) = (self.pos + 2, 2u32);
        while i < lim {
            let c = self.src.get(i).copied().unwrap_or(0); i += 1;
            match c { b'\\' => i += 1, q @ (b'\'' | b'"') => i = skip_q(self.src, i, lim, q), b'(' => d += 1, b')' if d == 2 && self.src.get(i) == Some(&b')') => return true, b')' => { d -= 1; if d == 0 { return false; } } c if d == 1 && !is_ws(c) && c != b'\n' => return false, _ => {} }
        }
        false
    }
    fn run_op(&mut self, b: u8, lim: usize) -> Result<bool, Error> {
        if self.expect_redir.is_some() && is_delim(b) && !(matches!(b, b'<' | b'>') && self.peek_at(1) == Some(b'(')) { return Err(self.err("Expected redirection target")); }
        if is_delim(b) && !matches!(b, b'\n' | b';') && self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL) && matches!(f.phase, 1 | 3 | 6)) { return Err(self.err("syntax error near unexpected token")); }
        match b {
            b'\n' => { let end = self.pos; self.bump(); self.flush_cmd()?; if !self.hds.is_empty() { self.heredocs()?; } self.flush_pending_opaque(end)?; self.close_coproc(end)?; if let Some(f) = self.frames.last_mut().filter(|f| matches!(f.kind, F_LOOP | F_SEL) && f.phase == 2) { f.phase = 3; } (self.pipe_len, self.stmt_cmd, self.pipe_pre) = (0, false, 0); Ok(true) }
            b';' => {
                if self.in_cond { self.cond_st = if self.cond_st == 1 || self.cond_st >= 4 { self.cond_un = false; self.cond_bin = false; 3 } else if self.cond_st == 0 { 2 } else { return Err(self.err("syntax error in conditional expression")); }; self.bump(); return Ok(true); }
                let end = self.pos; self.bump(); let dbl = matches!(self.peek(), Some(b';' | b'&'));
                if dbl { self.bump(); if self.peek() == Some(b'&') { self.bump(); } }
                if !dbl && !self.stmt_cmd && self.after_op == 0 && !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir && !self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL) && matches!(f.phase, 1 | 2 | 6)) { return Err(self.err("syntax error near unexpected token `;'")); }
                self.close_coproc(end)?;
                if dbl { if !self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 4) { return Err(self.err("syntax error near unexpected token `;;'")); } self.end_pipe(); self.flush_cmd()?; self.flush_pending_opaque(end)?; if let Some(f) = self.frames.last_mut() { f.phase = 2; } }
                else {
                    self.end_pipe(); self.flush_cmd()?;
                    if !self.hds.is_empty() { let mut i = self.pos; while i < lim && is_ws(self.src.get(i).copied().unwrap_or(0)) { i += 1; } let r = sl(self.src, i, lim); let w = r.get(..r.iter().position(|&c| is_delim(c)).unwrap_or(r.len())).unwrap_or(b""); if !w.is_empty() && !w.starts_with(b"#") && !matches!(w, b"fi" | b"done" | b"esac" | b"}" | b"then" | b"elif" | b"else" | b"do") { return Err(self.err("syntax error near unexpected token")); } }
                    if let Some(f) = self.frames.last_mut().filter(|f| matches!(f.kind, F_LOOP | F_SEL) && matches!(f.phase, 1 | 2)) { f.phase = 3; } self.flush_pending_opaque(end)?;
                }
                (self.pipe_len, self.stmt_cmd, self.pipe_pre) = (0, false, 0); Ok(true)
            }
            b'&' | b'|' => {
                let n = self.peek_at(1);
                if !self.in_cond && b == b'&' && n == Some(b'>') { self.mark_if(); self.bump(); self.bump(); if self.peek() == Some(b'>') { self.bump(); } if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR && f.phase < 2) { f.phase = 2; } let fd = self.redir_fd.take().unwrap_or(1); self.expect_redir = Some((6, fd)); return Ok(true); }
                if self.in_cond && !matches!((b, n), (b'&', Some(b'&')) | (b'|', Some(b'|'))) { self.cond_st = if self.cond_st == 1 || self.cond_st >= 4 { self.cond_un = false; self.cond_bin = false; 3 } else if self.cond_st == 0 { 2 } else { return Err(self.err("syntax error in conditional expression")); }; self.bump(); return Ok(true); }
                if b == b'|' && n != Some(b'|') {
                    if self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 3) { self.bump(); return Ok(true); }
                    if self.pipe_pre != 0 || self.after_op != 0 || (!self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir && !self.stmt_cmd) { return Err(self.err("syntax error near unexpected token `|'")); }
                    self.close_coproc(self.pos)?; self.bump(); if n == Some(b'&') { self.bump(); self.report.pilot = false; }
                    self.flush_cmd()?; self.stmt_cmd = false; self.after_op = 1; self.pipe_pre = 0; self.pipe_len += 1; if self.pipe_len >= 2 { self.report.pilot = false; }
                } else {
                    let is_list = matches!((b, n), (b'&', Some(b'&')) | (b'|', Some(b'|')));
                    let ok_empty = if is_list { self.after_op == 1 } else { self.after_op == 1 || self.after_op == 2 };
                    if !self.in_cond && !ok_empty && !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir && !self.stmt_cmd { return Err(self.err("syntax error near unexpected token")); }
                    let end = self.pos; self.bump(); if is_list { self.bump(); }
                    if self.in_cond { if self.cond_st == 0 || self.cond_un || self.cond_bin { return Err(self.err("expected expression in [[ ]]")); } (self.cond_st, self.cond_un, self.cond_bin) = (0, false, false); return Ok(true); }
                    self.close_coproc(end)?; self.report.pilot = false; self.end_pipe(); self.flush_cmd()?; self.after_op = if is_list { 2 } else { 3 }; self.stmt_cmd = false; self.pipe_len = 0; self.pipe_pre = 0;
                }
                Ok(true)
            }
            b'(' if self.in_cond && self.cond_st == 6 => { self.scan_regex(lim)?; self.cond_bin = false; self.cond_st = 3; Ok(true) }
            b'(' if !self.in_cond => {
                let copr_bare = !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir
                    && self.frames.last().is_some_and(|f| f.kind == F_COPR && f.phase == 0 && !f.has_name);
                if !copr_bare && self.peek_at(1) == Some(b'(') && !self.in_arr && (self.frames.last().is_some_and(|f| f.kind == F_LOOP && f.phase == 0) || self.is_arith_dparen(lim)) {
                    let cfor = self.frames.last().is_some_and(|f| f.kind == F_LOOP && f.phase == 0);
                    if self.cmd.has_word && self.cmd.argc == 0 && self.cmd.name.as_deref() == Some(b"time") { self.flush_cmd()?; } else if !cfor && (self.cmd.has_word || self.cmd.has_assign || self.cmd.has_redir) { return Err(self.err("syntax error near unexpected token `(('")); }
                    self.mark_if(); self.bump(); self.bump(); self.report.pilot = false; self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 0; self.scan_arith(lim, false, cfor)?;
                    if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase != 1) { self.frames.pop(); self.d_pop(); }
                    if let Some(f) = self.frames.last_mut() { if f.kind == F_COPR { f.phase = 2; } if cfor { f.phase = 6; } } return Ok(true);
                }
                if self.in_arr { self.bump(); return Ok(true); }
                if self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 2) { self.bump(); if let Some(f) = self.frames.last_mut() { f.phase = 3; } return Ok(true); }
                if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase == 0) { if self.peek_at(1) == Some(b')') { self.bump(); self.bump(); if self.frames.last().is_some_and(|f| f.has_name) { self.frames.pop(); self.d_pop(); } return Ok(true); } return Err(self.err("syntax error near unexpected token `('")); }
                if self.cmd.has_word || self.cmd.has_assign || self.cmd.has_redir { return Err(self.err("syntax error near unexpected token `('")); }
                let s = self.pos; self.mark_if(); self.bump(); self.report.pilot = false; self.stmt_cmd = false; self.after_op = 0; self.pipe_pre = 0; self.d_push()?;
                if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR && f.phase < 2) { f.phase = 1; } self.frames.try_push(Frame { kind: F_SUB, start: s, phase: 0, has_name: false })?; Ok(true)
            }
            b')' if !self.in_cond => {
                if self.in_arr { self.bump(); self.in_arr = false; return Ok(true); }
                if self.frames.last().is_some_and(|f| f.kind == F_CASE && matches!(f.phase, 2 | 3)) { self.bump(); if let Some(f) = self.frames.last_mut() { f.phase = 4; } return Ok(true); }
                self.end_pipe(); self.flush_cmd()?; self.flush_pending_opaque(self.pos)?; self.close_coproc(self.pos)?;
                if self.frames.last().is_some_and(|f| f.kind == F_SUB) { self.frames.pop(); self.d_pop(); self.bump(); self.stmt_cmd = true; if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase != 1) { self.frames.pop(); self.d_pop(); } if let Some(pf) = self.frames.last_mut().filter(|f| f.kind == F_COPR) { pf.phase = 2; } return Ok(true); }
                if self.frames.is_empty() { let s = self.pos; self.bump(); self.stmt_cmd = false; self.opaque_site(Span::new(s, self.pos))?; return Ok(true); }
                Err(self.err("syntax error near unexpected token `)'"))
            }
            b'(' if self.in_cond && self.cond_st == 0 => { self.d_push()?; self.cond_grp += 1; self.bump(); Ok(true) }
            b'(' if self.in_cond && self.cond_st == 1 => { self.cond_un = false; self.cond_st = 3; self.bump(); Ok(true) }
            b')' if self.in_cond && self.cond_grp > 0 && self.cond_st != 0 && !self.cond_un && !self.cond_bin => { self.cond_grp -= 1; self.cond_st = 3; self.d_pop(); self.bump(); Ok(true) }
            b'<' | b'>' if self.in_cond && self.cond_st == 0 => { self.cond_st = 2; self.bump(); Ok(true) }
            b'<' | b'>' if self.in_cond && self.cond_st == 1 => {
                let mut i = self.pos + 1; while i < lim && is_ws(self.src.get(i).copied().unwrap_or(0)) { i += 1; }
                let (c, c2) = (self.src.get(i).copied(), self.src.get(i + 1).copied());
                if i >= lim || matches!(c, Some(b'\n' | b')')) || matches!((c, c2), (Some(b']'), Some(b']')) | (Some(b'&'), Some(b'&')) | (Some(b'|'), Some(b'|'))) { return Err(self.err("syntax error in conditional expression")); }
                self.cond_un = false; self.cond_bin = true; self.cond_st = 4; self.bump(); Ok(true)
            }
            b'<' | b'>' if self.in_cond && (self.cond_st == 2 || self.cond_st >= 4) => { if self.cond_st == 2 { self.cond_bin = true; self.cond_st = 4; } else { self.cond_bin = false; self.cond_st = 3; } self.bump(); Ok(true) }
            b'(' | b')' | b'<' | b'>' if self.in_cond => Err(self.err("syntax error in conditional expression")),
            b'<' | b'>' if !self.in_cond => {
                if self.frames.last().is_some_and(|f| (f.kind == F_LOOP && f.phase == 2) || (f.kind == F_CASE && matches!(f.phase, 0 | 1))) { return Err(self.err("syntax error near unexpected token")); }
                self.mark_if();
                if self.peek_at(1) == Some(b'(') {
                    if let Some((m, _)) = self.expect_redir.take() {
                        self.cmd.has_redir = true; self.cmd.redirs += 1; self.cmd.redir_ok = false; self.report.pilot = false; let (s, mut d) = (self.pos, 1u32); self.bump(); self.bump();
                        if m == 4 || m == 5 { while self.pos < lim && d > 0 { match self.bump() { Some(b'(') => d += 1, Some(b')') => d -= 1, _ => {} } } self.hds.try_push(Hd { delim: crate::util::bytes_in(sl(self.src, s, self.pos), self.budget)?, strip: m == 5, quoted: false })?; } else { self.scan_subst(b')', lim)?; }
                    } else {
                        if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR && f.phase < 2) { f.phase = 2; } self.report.pilot = false; self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 0;
                        let s = self.pos; let adj = s > 0 && !is_ws(self.src.get(s - 1).copied().unwrap_or(b' ')); self.bump(); self.bump(); self.scan_subst(b')', lim)?;
                        if !self.cmd.has_word { self.cmd.has_word = true; self.cmd.span = Span::new(s, self.pos); self.cmd.dyn_ = true; self.cmd.indet = true; self.cmd.pilot = false; }
                        else if adj && self.cmd.argc == 0 { self.cmd.name = None; self.cmd.dyn_ = true; self.cmd.indet = true; self.cmd.pilot = false; }
                        else if adj && self.cmd.argc > 0 { if let Some(last) = self.cmd.args.last_mut() { *last = None; } self.cmd.dyn_ = true; self.cmd.pilot = false; }
                        else { self.cmd.argc += 1; if self.cmd.argc >= ANALYSIS_ARGV { return Err(Error::Work); } self.cmd.dyn_ = true; self.cmd.pilot = false; self.cmd.args.try_push(None)?; }
                    }
                    return Ok(true);
                }
                if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR && f.phase < 2) { f.phase = 2; }
                let mode = match (b, self.peek_at(1), self.peek_at(2)) {
                    (b'<', Some(b'<'), Some(b'<')) => { self.bump(); self.bump(); self.bump(); 3 } (b'<', Some(b'<'), Some(b'-')) => { self.bump(); self.bump(); self.bump(); 5 }
                    (b'<', Some(b'<'), _) => { self.bump(); self.bump(); 4 } (b'>', Some(b'>'), _) => { self.bump(); self.bump(); 1 }
                    (b'>', Some(b'|' | b'&'), _) | (b'<', Some(b'&' | b'>'), _) => { self.bump(); self.bump(); 6 }
                    (b'>', _, _) => { self.bump(); 0 } _ => { self.bump(); 2 }
                };
                let fd = self.redir_fd.take().unwrap_or(if mode <= 1 { 1 } else { 0 });
                self.expect_redir = Some((mode, fd)); Ok(true)
            }
            _ => Ok(false),
        }
    }
    fn run_word(&mut self, lim: usize) -> Result<(), Error> {
        if self.in_cond && self.cond_st == 6 { self.scan_regex(lim)?; self.cond_bin = false; self.cond_st = 3; return Ok(()); }
        if self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL) && f.phase == 0) {
            let (ws, mut pd) = (self.pos, 0u32);
            while self.pos < lim {
                let b = self.peek().unwrap_or(0);
                if b == b'(' && (pd > 0 || (self.pos > ws && self.src.get(self.pos - 1) == Some(&b'$'))) { pd += 1; }
                else if b == b')' && pd > 0 { pd -= 1; }
                else if pd == 0 && is_delim(b) { break; }
                self.bump_u();
            }
            let raw = sl(self.src, ws, self.pos);
            let next_ws = self.peek().is_none_or(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n'));
            if matches!(raw, b"if" | b"then" | b"elif" | b"else" | b"fi" | b"while" | b"until" | b"for" | b"case" | b"esac" | b"}" | b"!" | b"function" | b"time") || (raw == b"{" && next_ws) || is_assign(raw).is_some() { return Err(self.err("syntax error near unexpected token")); }
            if let Some(f) = self.frames.last_mut() { f.phase = 1; }
            return Ok(());
        }
        let (span, val, pilot, opaque, quoted) = self.scan_word(lim)?;
        let (ws, we) = (span.start as usize, span.end as usize);
        if let Some((mode, fd)) = self.expect_redir.take() {
            self.cmd.has_redir = true; self.cmd.redirs += 1;
            if mode == 4 || mode == 5 { self.hds.try_push(Hd { delim: val.unwrap_or_else(|| KBytes::new_in(self.budget)), strip: mode == 5, quoted })?; self.cmd.redir_ok = false; }
            else { self.report.opaque |= opaque; let sh = match val.as_deref() { Some(p) => self.shallow(p)?, None => false }; self.cmd.redir_ok &= mode == 0 && fd == 1 && !self.redir_fd_var && pilot && sh; self.redir_fd_var = false; }
            if let Some(sp) = self.pending_opaque.as_mut() { sp.end = span.end; } return Ok(());
        }
        if self.in_arr { return Ok(()); }
        if !quoted && !self.in_cond && (matches!(self.peek(), Some(b'<' | b'>')) || (self.peek() == Some(b'&') && self.peek_at(1) == Some(b'>'))) {
            let raw = sl(self.src, ws, we);
            if self.peek_at(1) != Some(b'(') && !raw.is_empty() && raw.iter().all(u8::is_ascii_digit) { self.redir_fd = Some(match crate::util::parse_u64(raw) { Some(v) if v < u32::MAX as u64 => v as u32, _ => u32::MAX }); return Ok(()); }
            if raw.strip_prefix(b"{").and_then(|s| s.strip_suffix(b"}")).is_some_and(identifier) { self.redir_fd_var = true; return Ok(()); }
        }
        let (src, raw_s, simple_pre, mut coproc_s) = (self.src, sl(self.src, ws, we), self.cmd.has_assign || self.cmd.has_redir, 0u8);
        let raw = match (&val, quoted) { (Some(v), false) if raw_s.contains(&b'\\') => v.as_slice(), _ => raw_s };
        if self.pipe_pre == 2 && !quoted && raw == b"-p" { self.pipe_pre = 3; return Ok(()); }
        let next_ws = self.peek().is_none_or(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n'));
        if let Some(f) = self.frames.last_mut() {
            if f.kind == F_FUNC && f.phase == 0 && !f.has_name { if !quoted && (raw == b"{" || (!raw.is_empty() && raw.iter().all(u8::is_ascii_digit))) { return Err(self.err("Expected function name")); } self.fns.try_push(span)?; f.has_name = true; return Ok(()); }
            if f.kind == F_FUNC && matches!(f.phase, 0 | 2) && !quoted && raw == b"{" { f.phase = 1; self.stmt_cmd = false; return Ok(()); }
            if f.kind == F_FUNC && f.phase == 0 && !quoted && is_compound_kw(raw) { f.phase = 2; }
            if matches!(f.kind, F_LOOP | F_SEL) && matches!(f.phase, 1 | 3 | 6) {
                if quoted { return Err(self.err("syntax error near unexpected token")); }
                match raw { b"in" if f.phase == 1 => { f.phase = 2; return Ok(()); } b"do" => { f.phase = 4; f.has_name = false; self.stmt_cmd = false; self.pipe_pre = 0; return Ok(()); } b"{" if f.phase == 6 => { f.phase = 7; self.stmt_cmd = false; self.pipe_pre = 0; return Ok(()); } _ => return Err(self.err("syntax error near unexpected token")) }
            }
            if matches!(f.kind, F_LOOP | F_SEL) && f.phase == 0 { if !quoted && (matches!(raw, b"if" | b"then" | b"elif" | b"else" | b"fi" | b"while" | b"until" | b"for" | b"case" | b"esac" | b"}" | b"!" | b"function" | b"time") || (raw == b"{" && next_ws) || is_assign(raw).is_some()) { return Err(self.err("syntax error near unexpected token")); } f.phase = 1; return Ok(()); }
            if matches!(f.kind, F_LOOP | F_SEL) && f.phase == 2 { return Ok(()); }
            if f.kind == F_COPR && f.phase == 0 && !simple_pre {
                coproc_s = if f.has_name { 2 } else { 1 };
                if !quoted && matches!(raw, b"!" | b"}") { return Err(self.err("syntax error near unexpected token")); }
                if !quoted && raw == b"coproc" { f.phase = 2; }
                else if !quoted && !is_compound_kw(raw) && !matches!(raw, b"time" | b"]]") && !f.has_name && is_assign(raw).is_none() {
                    let rest = sl(src, self.pos, lim); let nxt = rest.iter().position(|&c| !is_ws(c)).map(|i| { let r = rest.get(i..).unwrap_or(b""); (r.get(..r.iter().position(|&c| is_delim(c)).unwrap_or(r.len())).unwrap_or(b""), r.first().copied()) });
                    if nxt.is_some_and(|(w, c)| is_compound_kw(w) || c == Some(b'(')) { f.has_name = true; return Ok(()); } f.phase = 2;
                } else if quoted || !is_compound_kw(raw) || (raw == b"[[" && !f.has_name) { f.phase = 2; }
            }
            if f.kind == F_CASE && f.phase == 0 { f.phase = 1; return Ok(()); }
            if f.kind == F_CASE && f.phase == 1 { if !quoted && raw == b"in" { f.phase = 2; return Ok(()); } return Err(self.err("syntax error near unexpected token")); }
            if f.kind == F_CASE && f.phase == 2 && !(raw == b"esac" && !quoted) { f.phase = 3; return Ok(()); }
            if f.kind == F_CASE && f.phase == 3 { return Ok(()); }
        }
        if !self.cmd.has_word && !quoted {
            match raw {
                b"[[" if !simple_pre && coproc_s != 1 && self.pipe_pre != 4 => { self.mark_if(); self.in_cond = true; self.cond_st = 0; self.cond_un = false; self.cond_bin = false; self.cond_grp = 0; self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 0; self.report.pilot = false; if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR) { f.phase = 2; } return Ok(()); }
                b"]]" if self.in_cond => { if self.cond_grp != 0 || self.cond_st == 0 || self.cond_un || self.cond_bin { return Err(self.err("expected expression in [[ ]]")); } self.in_cond = false; if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase != 1) { self.frames.pop(); self.d_pop(); } return Ok(()); }
                b"!" if (!self.in_cond || self.cond_st == 0) && coproc_s == 0 => { if !self.in_cond { self.mark_if(); self.flush_cmd()?; if simple_pre { self.close_coproc(ws)?; } self.stmt_cmd = true; self.pipe_pre = 1; } self.report.pilot = false; self.after_op = 0; return Ok(()); }
                b"time" if self.pipe_pre == 0 && !simple_pre && coproc_s == 0 => { self.mark_if(); self.report.pilot = false; self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 2; return Ok(()); }
                b"{" => { self.mark_if(); if simple_pre { self.flush_cmd()?; self.close_coproc(ws)?; } self.report.pilot = false; self.stmt_cmd = false; self.after_op = 0; self.pipe_pre = 0; self.d_push()?; self.frames.try_push(Frame { kind: F_GRP, start: ws, phase: 0, has_name: false })?; return Ok(()); }
                b"}" if self.frames.last().is_some_and(|f| matches!(f.kind, F_GRP | F_FUNC) || (f.kind == F_LOOP && f.phase == 7) || (f.kind == F_COPR && f.phase == 2)) => { self.end_pipe(); self.flush_cmd()?; self.flush_pending_opaque(ws)?; self.close_coproc(ws)?; if self.frames.is_empty() { self.opaque_site(span)?; return Ok(()); } if !self.frames.last().is_some_and(|f| matches!(f.kind, F_GRP | F_FUNC) || (f.kind == F_LOOP && f.phase == 7)) { return Err(self.err("syntax error near unexpected token `}'")); } self.frames.pop(); self.d_pop(); self.stmt_cmd = true; if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR) { f.phase = 2; } return Ok(()); }
                b"function" => { self.mark_if(); if simple_pre { self.flush_cmd()?; self.close_coproc(ws)?; } self.report.pilot = false; self.after_op = 0; self.pipe_pre = 0; self.d_push()?; self.frames.try_push(Frame { kind: F_FUNC, start: ws, phase: 0, has_name: false })?; return Ok(()); }
                k @ (b"if" | b"while" | b"until" | b"for" | b"case") => { self.mark_if(); if simple_pre { self.flush_cmd()?; self.close_coproc(ws)?; } self.report.pilot = false; self.stmt_cmd = false; self.after_op = 0; self.pipe_pre = 0; self.d_push()?; let (kind, phase) = match k { b"if" => (F_IF, 0), b"for" => (F_LOOP, 0), b"case" => (F_CASE, 0), _ => (F_LOOP, 5) }; self.frames.try_push(Frame { kind, start: ws, phase, has_name: false })?; return Ok(()); }
                k @ (b"select" | b"coproc") if !simple_pre => { self.mark_if(); self.report.pilot = false; self.stmt_cmd = false; self.after_op = 0; self.pipe_pre = 0; self.d_push()?; self.frames.try_push(Frame { kind: if k == b"select" { F_SEL } else { F_COPR }, start: ws, phase: 0, has_name: false })?; return Ok(()); }
                k @ (b"then" | b"elif" | b"else") => { self.end_pipe(); self.flush_cmd()?; self.flush_pending_opaque(ws)?; self.close_coproc(ws)?; let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_IF) else { return Err(self.err("syntax error near unexpected token")) }; if (k == b"then" && f.phase != 0) || (k != b"then" && (f.phase != 1 || !f.has_name)) { return Err(self.err("syntax error near unexpected token")); } f.phase = if k == b"then" { 1 } else if k == b"elif" { 0 } else { 2 }; f.has_name = false; self.stmt_cmd = false; self.pipe_pre = 0; return Ok(()); }
                b"do" if { self.close_coproc(ws)?; self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL) && f.phase == 5) } => { self.end_pipe(); self.flush_cmd()?; if let Some(f) = self.frames.last_mut() { f.phase = 4; f.has_name = false; } self.stmt_cmd = false; self.pipe_pre = 0; return Ok(()); }
                b"do" => return Err(self.err("syntax error near unexpected token `do'")),
                k @ (b"fi" | b"done" | b"esac") => { self.end_pipe(); self.flush_cmd()?; self.flush_pending_opaque(ws)?; self.close_coproc(ws)?; let Some(f) = self.frames.pop() else { return Err(self.err("syntax error near unexpected token")) }; if (k == b"fi" && (f.kind != F_IF || f.phase == 0 || !f.has_name)) || (k == b"done" && (!matches!(f.kind, F_LOOP | F_SEL) || f.phase != 4 || !f.has_name)) || (k == b"esac" && (f.kind != F_CASE || f.phase < 2)) { return Err(self.err("syntax error near unexpected token")); } self.stmt_cmd = true; self.d_pop(); if f.kind == F_SEL { self.pending_opaque = Some(Span::new(f.start, we)); } if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase != 1) { self.frames.pop(); self.d_pop(); } if let Some(pf) = self.frames.last_mut().filter(|f| f.kind == F_COPR) { pf.phase = 2; } return Ok(()); }
                b"}" if { self.close_coproc(ws)?; self.frames.is_empty() } => { self.pipe_pre = 4; self.opaque_site(span)?; return Ok(()); }
                b"}" => return Err(self.err("syntax error near unexpected token `}'")),
                _ => {}
            }
        }
        if self.in_cond {
            let (is_re, is_pat) = (!quoted && raw == b"=~", !quoted && matches!(raw, b"==" | b"=" | b"!="));
            let is_bin = is_re || is_pat || (!quoted && matches!(raw, b"<" | b">" | b"-eq" | b"-ne" | b"-lt" | b"-le" | b"-gt" | b"-ge" | b"-ef" | b"-nt" | b"-ot"));
            let rhs = if is_re { 6 } else if is_pat { 5 } else { 4 };
            match (self.cond_st, is_bin) { (0, _) => { self.cond_un = !quoted && is_cond_un(raw); self.cond_st = if self.cond_un { 1 } else { 2 }; } (1, true) => { self.cond_un = false; self.cond_bin = true; self.cond_st = rhs; } (1, false) => { self.cond_un = false; self.cond_st = 3; } (2, true) => { self.cond_bin = true; self.cond_st = rhs; } (4..=255, _) => { self.cond_bin = false; self.cond_st = 3; } _ => return Err(self.err("syntax error in conditional expression")) }
            return Ok(());
        }
        self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 0; self.mark_if();
        if !self.cmd.has_word {
            if let Some(arr) = is_assign(raw) {
                if !raw.ends_with(b"=") && self.peek() == Some(b'(') { return Err(self.err("syntax error near unexpected token `('")); }
                if arr { self.opaque_site(span)?; }
                if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR && f.phase < 2) { f.phase = 2; }
                self.cmd.has_assign = true; if self.peek() == Some(b'(') { self.in_arr = true; } return Ok(());
            }
            if !quoted && self.peek() == Some(b'(') && self.peek_at(1) == Some(b')') {
                if self.cmd.has_assign || self.cmd.has_redir || raw.is_empty() || raw.contains(&b'=') || raw.iter().all(u8::is_ascii_digit) { return Err(self.err("syntax error near unexpected token `('")); }
                self.fns.try_push(span)?; self.report.pilot = false; self.bump(); self.bump(); self.d_push()?;
                self.frames.try_push(Frame { kind: F_FUNC, start: ws, phase: 2, has_name: true })?; return Ok(());
            }
            self.cmd.has_word = true; self.cmd.span = span; self.cmd.indet = val.is_none();
            self.cmd.dyn_ = val.is_none() && !opaque; self.cmd.name = val; self.cmd.pilot = pilot; self.cmd.opaque = opaque;
        } else {
            self.cmd.argc += 1; if self.cmd.argc >= ANALYSIS_ARGV { return Err(Error::Work); }
            self.cmd.opaque |= opaque; self.cmd.pilot &= pilot && (val.is_some() || self.cmd.allow_sc); self.cmd.dyn_ |= val.is_none() && !opaque; self.cmd.indet |= opaque;
            if self.cmd.argc == 1 { self.cmd.allow_sc = self.cmd.name.as_deref() == Some(b"printf") && val.is_some(); } self.cmd.args.try_push(val)?;
        }
        Ok(())
    }
    fn run(&mut self, close: Option<u8>) -> Result<(), Error> {
        let lim = self.src.len();
        while self.pos < lim {
            self.skip_ws()?;
            if self.pos >= lim { break; }
            let Some(b) = self.peek() else { break };
            if close == Some(b) && !self.in_cond && self.frames.is_empty() && !self.in_arr {
                self.end_pipe(); self.flush_cmd()?; self.flush_pending_opaque(self.pos)?; self.bump(); return Ok(());
            }
            self.tick()?;
            if !self.run_op(b, lim)? { self.run_word(lim)?; }
        }
        self.end_pipe(); self.flush_cmd()?;
        if !self.hds.is_empty() { self.heredocs()?; }
        self.flush_pending_opaque(self.pos)?; self.close_coproc(self.pos)?;
        if close.is_some() || !self.frames.is_empty() || self.expect_redir.is_some() || self.in_cond || self.in_arr { return Err(self.err("unexpected EOF")); }
        Ok(())
    }
    fn finish(&mut self) -> Result<(), Error> {
        for site in self.report.sites.iter_mut() {
            (self.work)(1).map_err(|()| Error::Work)?;
            let Some(name) = site.name.as_deref() else { continue };
            (self.work)((name.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
            let mut hidden = !is_closed(name);
            for &fs in self.fns.iter() { if hidden { break; } let cand = sl(self.src, fs.start as usize, fs.end as usize); (self.work)(1 + if name.len() == cand.len() { name.len() as u64 / 32 } else { 0 }).map_err(|()| Error::Work)?; hidden = cand == name; }
            site.indeterminate |= hidden; self.report.opaque |= hidden;
        }
        self.report.pilot &= !self.report.opaque;
        for mut i in 1..self.report.sites.len() { while i > 0 { self.charge(1)?; if self.report.sites[i - 1].span.start <= self.report.sites[i].span.start { break; } self.report.sites.swap(i - 1, i); i -= 1; } }
        Ok(())
    }
    fn new(src: &'a [u8], hd_lim: u64, budget: &'a Budget, work: &'w mut dyn FnMut(u64) -> Result<(), ()>) -> Self {
        Self { src, pos: 0, line: 1, col: 1, tokens: 0, depth: 0, hd_lim, hd_used: 0, budget, work,
            report: Report { pilot: true, opaque: false, sites: KVec::new_in(budget) }, fns: KVec::new_in(budget), hds: KVec::new_in(budget), frames: KVec::new_in(budget),
            in_cond: false, cond_st: 0, cond_un: false, cond_bin: false, cond_grp: 0, stmt_cmd: false, after_op: 0, pipe_len: 0, pipe_pre: 0,
            expect_redir: None, redir_fd: None, redir_fd_var: false, cmd: Cmd::new(budget), fbuf: [0; FIELD_CAP], sbuf: KBytes::new_in(budget), in_arr: false, pending_opaque: None, word_opq: false }
    }
}

pub(in super::super) fn analyze(
    source: &[u8], heredoc_limit: u64, budget: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<Report, Error> {
    if source.len() > SOURCE_CAP { return Err(Error::Work); }
    let mut c = Ctx::new(source, heredoc_limit, budget, work);
    c.run(None)?; c.finish()?; Ok(c.report)
}

#[cfg(test)]
mod tests {
    use super::super::super::{sites::Report, syntax::Error};
    use crate::mem::{Budget, LimitId};

    #[test]
    fn bc2_sites_pilot_and_b1_b2_shapes() -> Result<(), &'static str> {
        let budget = Budget::root(LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
        for (src, pilot) in [ ("printf x > '../scratch//a/../note'", true), ("printf x > /scratch/dir/file", false), ("printf x > /scratch-sibling/dir/file", true), ("printf x > 'source note'", true), ("printf x 2> /scratch/a", false), ("printf x >> /scratch/a", false), ("printf x > /scratch/a > /scratch/b", false), ("printf x > \"$target\"", false), ("printf '%s' \"$VAR\"", true), ("printf '%s' \"${VAR}\"", true), ("printf \"$FMT\" value", false), ("! ! pwd", false), ("printf $\"x\"", false), ("printf '%s' $HOME", false), ("printf '%s' $1", false), ("printf '%s' $@", false), ("printf '%s' $*", false), ("printf %s $HOME", false), ("printf '%s' \"$1\"", false), ("printf '%s' \"$@\"", false), ("printf '%s' \"$*\"", false), ("printf '%s' *.rs", false), ("printf '%s' ?", false), ("printf '%s' [a-z]", false), ("printf '%s' ~", false), ("printf '%s' ~/x", false), ("printf '%s' a{b,c}", false), ("printf '%s' {1..3}", false), ("printf '%s' @(a)", false), ("printf '%s' +(a)", false), ("printf '%s' *(a)", false), ("printf '%s' ?(a)", false), ("pwd |", false), ("pwd |&", false), ("pwd | ; ls", false), ("echo hi 1> /scratch/a", true), ("echo hi 4294967295> /scratch/a", false), ("echo hi 4294967297> /scratch/a", false), ("echo hi 18446744073709551616> /scratch/a", false), ("echo {x} y > /scratch/a", true), ("echo a!(b)", false), ("[[ a == !(b) ]]", false), ("[[ a =~ !(b) ]]", false), ("[[ !(a) ]]", false), ("[[ -n == b ]]", false), ("[[ a < b ]]", false), ("[[ ( a ) ]]", false), ("[[ \"!\" == ! ]]", false), ("pwd |\ncat", true), ("pwd |\n", false), ("if true; then pwd |; fi", false), ("if true; then if true; then pwd; fi; fi", false), ("if true; then { pwd; }; fi", false), ("if true; then ( pwd ); fi", false), ("if true; then > /scratch/a; fi", false), ("time -p; echo a", false), ("((echo a) && (echo b))", false), ("pwd &> /scratch/a", false), ("for ((i=0;i<2;i++)) { }", false), ("for ((i=0;i<2;i++)) { pwd; }", false) ] {
            if Report::analyze(src.as_bytes(), 1 << 20, &budget, &mut |_| Ok(())).map_err(|_| src)?.pilot != pilot { return Err(src); }
        }
        for bad in [
            "| pwd", "|", "| ", "|& pwd", "pwd | | cat", "( | pwd )", "if true; then | pwd; fi", "&& pwd", "|| pwd", "& pwd",
            "echo !(a)", "echo !(a|b)", "ls !(*.rs)", "echo !(a)b", "printf '%s' !(a)", "echo ! (a)", "echo (a)", "[[ $a $b ]]", "[[ a b ]]",
            "if true; then ); fi", "{ ); }", "pwd > > x", "pwd 1> > /scratch/a", "echo > > x", "cat < < x", "echo 1> || pwd", "echo 1> ; pwd",
            "[[ ( a ) == b ]]", "[[ ( a )", "[[ > x", "[[ ; cat ]]", "! | pwd", "time | pwd", "time -p | pwd",
            "while echo a; echo b; done", "while echo a; do done", "until echo a; do done", "for x in a b; echo $x; done", "for x in a b; do done",
            "for x in a b do pwd; done", "for ((i=0; i<2; i++; i++)); do echo $i; done", "select x in a b; echo $x; done", "select x in a b; do done",
            "for x=1; do pwd; done", "for fi; do pwd; done", "[[ a < !(a) ]]", "[[ a -eq !(a) ]]", "[[ -n !(a) ]]", "[[ !(a) == a ]]",
        ] { if Report::analyze(bad.as_bytes(), 1 << 20, &budget, &mut |_| Ok(())).is_ok() { return Err(bad); } }
        for opq in ["echo )", "echo x )", ")", "(echo x))", "!(a)", "! (a)"] { let r = Report::analyze(opq.as_bytes(), 1 << 20, &budget, &mut |_| Ok(())).map_err(|_| opq)?; if !r.opaque || r.pilot { return Err(opq); } }
        let (sub, ari) = (|d: usize| ["(".repeat(d), "pwd".into(), ")".repeat(d)].concat(), |d: usize| ["echo $(( ".into(), "(".repeat(d), "1".into(), ")".repeat(d), " ))".into()].concat());
        if Report::analyze(sub(66).as_bytes(), 1 << 20, &budget, &mut |_| Ok(())).is_err() || Report::analyze(ari(63).as_bytes(), 1 << 20, &budget, &mut |_| Ok(())).is_err() { return Err("depth_ok"); }
        if !matches!(Report::analyze(sub(67).as_bytes(), 1 << 20, &budget, &mut |_| Ok(())), Err(Error::Work)) || !matches!(Report::analyze(ari(64).as_bytes(), 1 << 20, &budget, &mut |_| Ok(())), Err(Error::Work)) { return Err("depth_lim"); }
        for (src, exp_opq) in [("A=1 time pwd", true), ("TIMEFORMAT=x time pwd", true), ("A=1 [[ a == a ]]", true), ("A=1 coproc pwd", true), ("coproc time pwd", true), ("coproc [[ a == a ]]", true), ("pwd || ; pwd", false), ("for {; do pwd; done", false), ("[[ a =~ ^(x|y)+$ ]]", false), ("cat <<EOF\n$(echo s)\nb\\\nc\nEOF", true)] {
            if Report::analyze(src.as_bytes(), 1 << 20, &budget, &mut |_| Ok(())).map_err(|_| src)?.opaque != exp_opq { return Err(src); }
        }
        Ok(())
    }
}
