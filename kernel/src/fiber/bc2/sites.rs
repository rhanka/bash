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
    in_cond: bool, cond_st: u8, cond_un: bool, cond_bin: bool, cond_grp: u32, stmt_cmd: bool, after_pipe: bool, pipe_len: usize, time_p: bool,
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
fn sl(src: &[u8], s: usize, e: usize) -> &[u8] { src.get(s..e.min(src.len())).unwrap_or(b"") }
fn fpush_bytes(fbuf: &mut [u8], st: &mut Fold, b: &[u8]) { if let Some(slot) = fbuf.get_mut(st.len..st.len + b.len()) { slot.copy_from_slice(b); } st.len += b.len(); }
fn fpush_src(fbuf: &mut [u8], st: &mut Fold, src: &[u8], s: usize, e: usize) { fpush_bytes(fbuf, st, sl(src, s, e)); }
fn is_brace_expand(s: &[u8]) -> bool {
    let (inner, mut d, mut comma, mut dots) = (s.strip_prefix(b"{").unwrap_or(b""), 1u32, false, false);
    for (i, &c) in inner.iter().enumerate() {
        if is_delim(c) { return false; }
        match c { b'{' => d += 1, b'}' => { d -= 1; if d == 0 { return comma || dots; } } b',' if d == 1 => comma = true, b'.' if d == 1 && inner.get(i + 1) == Some(&b'.') => dots = true, _ => {} }
    }
    false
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
        loop {
            match self.peek() {
                Some(b) if is_ws(b) => { self.bump(); run += 1; if run % SCAN_STEP as u64 == 0 { self.charge(1)?; } }
                Some(b'\\') if self.peek_at(1) == Some(b'\n') => { self.bump(); self.bump(); self.charge(1)?; }
                Some(b'#') => { while self.peek().is_some_and(|c| c != b'\n') { self.bump(); run += 1; if run % 32 == 0 { self.charge(1)?; } } break; }
                _ => break,
            }
        }
        if run > 0 { self.charge(run.div_ceil(32))?; }
        Ok(())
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
        if self.after_pipe && !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir { self.report.pilot = false; }
        self.after_pipe = false;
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
        Ok(self.report.sites.try_push(Site { span: c.span, dynamic: c.dyn_, indeterminate: c.indet, name: c.name, args: c.args })?)
    }
    fn close_coproc(&mut self, end: usize) -> Result<(), Error> {
        if let Some(f) = self.frames.last().filter(|f| f.kind == F_COPR && f.phase == 2) {
            let start = f.start; self.frames.pop(); self.d_pop(); self.opaque_site(Span::new(start, end))?;
        }
        Ok(())
    }
    fn heredocs(&mut self) -> Result<(), Error> {
        let hds = core::mem::replace(&mut self.hds, KVec::new_in(self.budget));
        for hd in hds.iter() {
            while self.pos < self.src.len() {
                let ls = self.pos;
                while let Some(b) = self.peek() { self.bump(); if b == b'\n' { break; } }
                let raw_len = self.pos - ls;
                let is_end = {
                    let l = sl(self.src, ls, self.pos);
                    let l = l.strip_suffix(b"\n").unwrap_or(l);
                    let l = if hd.strip { let s = l.iter().position(|&b| b != b'\t').unwrap_or(l.len()); l.get(s..).unwrap_or(b"") } else { l };
                    l == hd.delim.as_slice()
                };
                self.charge(1 + (raw_len as u64).div_ceil(32))?;
                if is_end { break; }
                self.hd_used = self.hd_used.saturating_add(raw_len as u64);
                if self.hd_used > self.hd_lim { return Err(Error::Work); }
                if !hd.quoted {
                    let sv = (self.pos, self.line, self.col); self.pos = ls;
                    let end = ls + raw_len;
                    while self.pos < end {
                        match self.peek() {
                            Some(b'\\') => { self.bump(); if self.pos < end { self.bump(); } self.charge(1)?; }
                            Some(b'$') | Some(b'`') if !self.scan_dollar(true, &mut Fold { len: 0, dyn_: true, pilot: false, opaque: false }, end)? => { self.bump(); }
                            Some(b'$') | Some(b'`') => {}
                            _ => { self.bump(); }
                        }
                    }
                    (self.pos, self.line, self.col) = sv;
                }
            }
        }
        Ok(())
    }
    // Handles `$(`, `$((`, `${`, `` ` ``; returns false when the byte is not a compound expansion.
    fn scan_dollar(&mut self, dq: bool, st: &mut Fold, lim: usize) -> Result<bool, Error> {
        match (self.peek(), self.peek_at(1), self.peek_at(2)) {
            (Some(b'$'), Some(b'('), Some(b'(')) => { st.dyn_ = true; st.pilot = false; self.report.pilot = false; self.bump(); self.bump(); self.bump(); self.scan_arith(lim, true)?; Ok(true) }
            (Some(b'$'), Some(b'('), _) => { st.dyn_ = true; st.pilot = false; self.report.pilot = false; self.bump(); self.bump(); self.scan_subst(b')', lim)?; Ok(true) }
            (Some(b'$'), Some(b'{'), _) => { self.bump(); self.bump(); if dq { self.scan_param(true, st, lim)?; } else { st.dyn_ = true; st.pilot = false; let mut p = *st; self.scan_param(false, &mut p, lim)?; st.opaque |= p.opaque; } Ok(true) }
            (Some(b'`'), _, _) => { st.dyn_ = true; st.pilot = false; self.report.pilot = false; let bs = self.pos; self.bump(); self.scan_bt(bs, lim)?; Ok(true) }
            _ => Ok(false),
        }
    }
    fn scan_bt(&mut self, bs: usize, lim: usize) -> Result<(), Error> {
        self.d_push()?;
        let (mut esc, mut closed) = (false, false);
        while self.pos < lim {
            let b = self.bump().unwrap_or(0); self.charge(1)?;
            if b == b'\\' { esc = true; if self.pos < lim { self.bump(); } continue; }
            if b == b'`' { closed = true; break; }
        }
        if !closed { self.d_pop(); return Err(self.err("unexpected EOF while looking for matching ``'")); }
        let be = self.pos;
        if esc { self.d_pop(); return self.opaque_site(Span::new(bs, be)); }
        let (r, toks, hdu, opq, mut sfns, mut ssites) = {
            let mut sub = Ctx {
                src: sl(self.src, 0, be - 1), pos: bs + 1, line: self.line, col: self.col,
                tokens: self.tokens, depth: self.depth, hd_lim: self.hd_lim, hd_used: self.hd_used,
                budget: self.budget, work: self.work,
                report: Report { pilot: false, opaque: false, sites: KVec::new_in(self.budget) },
                fns: KVec::new_in(self.budget), hds: KVec::new_in(self.budget), frames: KVec::new_in(self.budget),
                in_cond: false, cond_st: 0, cond_un: false, cond_bin: false, cond_grp: 0, stmt_cmd: false, after_pipe: false, pipe_len: 0, time_p: false,
                expect_redir: None, redir_fd: None, redir_fd_var: false, cmd: Cmd::new(self.budget),
                fbuf: [0; FIELD_CAP], sbuf: KBytes::new_in(self.budget), in_arr: false, pending_opaque: None, word_opq: false,
            };
            let r = sub.run(None);
            (r, sub.tokens, sub.hd_used, sub.report.opaque, sub.fns, sub.report.sites)
        };
        (self.tokens, self.hd_used) = (toks, hdu); self.d_pop(); r?;
        self.report.opaque |= opq; self.report.pilot = false;
        for f in sfns.iter() { self.fns.try_push(*f)?; }
        sfns.clear();
        while let Some(s) = ssites.pop() {
            if self.report.sites.len() == SITE_CAP { return Err(Error::Work); }
            self.report.sites.try_push(s)?;
        }
        Ok(())
    }
    fn scan_subst(&mut self, close: u8, lim: usize) -> Result<(), Error> {
        self.d_push()?;
        let orig = self.src; self.src = sl(orig, 0, lim);
        let sv = (self.in_cond, self.cond_st, self.cond_un, self.cond_bin, self.cond_grp, self.stmt_cmd, self.after_pipe, self.in_arr, self.pipe_len, self.time_p, self.expect_redir.take(), self.pending_opaque.take(), self.word_opq);
        let sc = core::mem::replace(&mut self.cmd, Cmd::new(self.budget));
        let sf = core::mem::replace(&mut self.frames, KVec::new_in(self.budget));
        let sh = core::mem::replace(&mut self.hds, KVec::new_in(self.budget));
        (self.in_cond, self.cond_st, self.cond_un, self.cond_bin, self.cond_grp, self.stmt_cmd, self.after_pipe, self.in_arr, self.pipe_len, self.time_p, self.word_opq) = (false, 0, false, false, 0, false, false, false, 0, false, false);
        let res = self.run(Some(close));
        (self.src, self.cmd, self.frames, self.hds) = (orig, sc, sf, sh);
        (self.in_cond, self.cond_st, self.cond_un, self.cond_bin, self.cond_grp, self.stmt_cmd, self.after_pipe, self.in_arr, self.pipe_len, self.time_p, self.expect_redir, self.pending_opaque, self.word_opq) = sv;
        self.d_pop(); res
    }
    fn scan_arith(&mut self, lim: usize, exp: bool) -> Result<(), Error> {
        let start = self.pos.saturating_sub(if exp { 3 } else { 2 });
        self.d_push()?;
        let (mut pd, mut closed, mut bad_k) = (0u32, false, false);
        let mut dummy = Fold { len: 0, dyn_: true, pilot: false, opaque: false };
        while self.pos < lim {
            let b = self.peek().unwrap_or(0); self.charge(1)?;
            match b {
                b'(' => { pd += 1; self.bump(); }
                b')' if pd > 0 => { pd -= 1; self.bump(); }
                b')' if self.peek_at(1) == Some(b')') => { self.bump(); self.bump(); closed = true; break; }
                b'[' => {
                    self.bump();
                    let (mut bd, mut key_bad, saved) = (1u32, false, self.report.sites.len());
                    while self.pos < lim && bd > 0 {
                        match self.peek().unwrap_or(0) {
                            b'[' => { bd += 1; self.bump(); } b']' => { bd -= 1; self.bump(); }
                            b'$' | b'`' if self.scan_dollar(false, &mut dummy, lim)? => { key_bad = true; }
                            b'$' | b'<' | b'>' => { key_bad = true; self.bump(); }
                            _ => { self.bump(); }
                        }
                    }
                    if key_bad { bad_k = true; self.report.sites.truncate(saved); }
                }
                b'$' | b'`' if self.scan_dollar(false, &mut dummy, lim)? => {}
                _ => self.bump_u(),
            }
        }
        self.d_pop();
        if !closed { return Err(self.err("Expected `))'")); }
        if bad_k { self.opaque_site(Span::new(start, self.pos))?; }
        Ok(())
    }
    fn scan_param(&mut self, dq: bool, st: &mut Fold, lim: usize) -> Result<(), Error> {
        let start = self.pos;
        let has_len = self.peek() == Some(b'#');
        let (mut brk, mut ne) = (false, start);
        if matches!(self.peek(), Some(b'#' | b'!')) { self.bump(); }
        let name_start = self.pos;
        while self.pos < lim {
            let b = self.peek().unwrap_or(0);
            if b == b'}' { self.bump(); ne = self.pos.saturating_sub(1); return self.finish_param(dq, st, start, ne, brk, false); }
            if b == b'[' {
                brk = true; self.bump(); let mut bd = 1u32;
                while self.pos < lim && bd > 0 { match self.peek().unwrap_or(0) { b'[' => { bd += 1; self.bump(); } b']' => { bd -= 1; self.bump(); } _ => self.bump_u() } }
                continue;
            }
            if matches!(b, b':' | b'-' | b'=' | b'?' | b'+' | b'#' | b'%' | b'/' | b'^' | b',' | b'@' | b'~') {
                if has_len && self.pos > name_start && b == b':' {
                    self.word_opq = true;
                } else if has_len && self.pos > name_start && matches!(b, b'-' | b'=' | b'?' | b'+' | b'/' | b'^' | b',' | b'%' | b'~') {
                    return Err(self.err("bad substitution"));
                }
                ne = self.pos; break;
            }
            if b == b'!' && self.pos > name_start { return Err(self.err("bad substitution")); }
            self.bump();
        }
        if ne == start { ne = self.pos; }
        let mut d = 1u32;
        while self.pos < lim && d > 0 {
            match self.peek().unwrap_or(0) {
                b'}' => { self.bump(); d -= 1; } b'{' => { d += 1; self.bump(); }
                b'\\' => { self.bump(); self.bump(); }
                b'\'' => { self.bump(); while self.pos < lim { if self.bump() == Some(b'\'') { break; } } }
                b'"' => { self.bump(); self.scan_dq(st, lim)?; }
                b'$' | b'`' if self.scan_dollar(dq, st, lim)? => {}
                b'@' if self.peek_at(1) == Some(b'P') => { self.word_opq = true; self.bump(); self.bump(); }
                _ => self.bump_u(),
            }
        }
        if d != 0 { return Err(self.err("unexpected EOF while looking for matching `}'")); }
        self.finish_param(dq, st, start, ne, brk, true)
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
                b'\\' => {
                    self.bump();
                    match self.peek() {
                        Some(b'\n') => { self.bump(); }
                        Some(c) if matches!(c, b'$' | b'`' | b'"' | b'\\') => { let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, st, self.src, s, self.pos); }
                        _ => fpush_bytes(&mut self.fbuf, st, b"\\"),
                    }
                    self.charge(1)?;
                }
                b'$' | b'`' if self.scan_dollar(true, st, lim)? => {}
                b'$' if self.peek_at(1).is_some_and(is_var_start) => {
                    self.bump(); let ns = self.pos;
                    if ident_start(self.peek().unwrap_or(0)) { while self.peek().is_some_and(is_idb) { self.bump(); } } else { self.bump(); }
                    let simple = identifier(sl(self.src, ns, self.pos));
                    self.charge((self.pos.saturating_sub(ns) as u64).div_ceil(32))?;
                    st.dyn_ = true; st.pilot &= simple;
                }
                _ => { let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, st, self.src, s, self.pos); self.charge(1)?; }
            }
        }
        if !closed { return Err(self.err("unexpected EOF while looking for matching `\"'")); }
        Ok(())
    }
    fn scan_ansic(&mut self, st: &mut Fold, lim: usize) -> Result<(), Error> {
        st.pilot = false; self.report.pilot = false;
        let (mut run, mut closed) = (AnsiRun::default(), false);
        self.sbuf.clear();
        let mut end = self.pos;
        let mut esc = false;
        while end < lim {
            let c = *self.src.get(end).unwrap_or(&0);
            if esc { esc = false; end += 1; continue; }
            if c == b'\\' { esc = true; end += 1; continue; }
            if c == b'\'' { break; }
            end += 1;
        }
        let body_end = end;
        while self.pos < body_end {
            let used = decode_ansic_step(sl(self.src, self.pos, body_end.min(self.pos + 6)), &mut run, &mut self.sbuf)?;
            if used == 0 { break; }
            for _ in 0..used { self.bump(); }
            self.charge(1)?;
        }
        if self.peek() == Some(b'\'') { self.bump(); closed = true; }
        run.flush(&mut self.sbuf)?;
        if !closed { return Err(self.err("unexpected EOF while looking for matching `''")); }
        if core::str::from_utf8(self.sbuf.as_slice()).is_err() { st.opaque = true; }
        fpush_bytes(&mut self.fbuf, st, self.sbuf.as_slice());
        Ok(())
    }
    fn scan_extglob(&mut self, lim: usize) -> Result<(), Error> {
        let (mut d, mut dqs, mut bad, mut pi, mut parens) = (0u32, 0u32, false, 0usize, [false; 65]);
        while self.pos < lim {
            let b = self.peek().unwrap_or(0); self.charge(1)?;
            if b == b'"' { self.bump(); if dqs > 0 { self.d_pop(); dqs -= 1; } else { self.d_push()?; dqs += 1; } continue; }
            if is_ext(b) && self.peek_at(1) == Some(b'(') {
                self.d_push()?; d += 1; if let Some(s) = parens.get_mut(pi) { *s = true; } pi += 1;
                self.bump(); self.bump(); continue;
            }
            if b == b'(' { if let Some(s) = parens.get_mut(pi) { *s = false; } pi += 1; self.bump(); continue; }
            if b == b')' && pi > 0 {
                pi -= 1; if parens.get(pi).copied().unwrap_or(false) { self.d_pop(); d -= 1; }
                self.bump(); if d == 0 { break; } continue;
            }
            if matches!(b, b'$' | b'`' | b'<' | b'>') { bad = true; }
            self.bump_u();
        }
        while dqs > 0 { self.d_pop(); dqs -= 1; }
        if bad { self.word_opq = true; }
        Ok(())
    }
    fn scan_word(&mut self, lim: usize) -> Result<(Span, Option<KBytes>, bool, bool, bool), Error> {
        let (start, mut quoted) = (self.pos, false);
        let mut st = Fold { len: 0, dyn_: false, pilot: true, opaque: false };
        self.word_opq = false;
        while self.pos < lim {
            let Some(b) = self.peek() else { break };
            if is_delim(b) { break; }
            self.charge(1)?;
            match b {
                b'\'' => {
                    quoted = true; self.bump(); let (s, mut ok) = (self.pos, false);
                    while self.pos < lim { if self.peek() == Some(b'\'') { self.bump(); ok = true; break; } self.bump_u(); if (self.pos - s) % 32 == 0 { self.charge(1)?; } }
                    if !ok { return Err(self.err("unexpected EOF while looking for matching `''")); }
                    fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos - 1);
                }
                b'"' => { quoted = true; self.bump(); self.scan_dq(&mut st, lim)?; }
                b'\\' => {
                    self.bump();
                    match self.peek() {
                        Some(b'\n') => { self.bump(); }
                        Some(_) => { quoted = true; let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos); }
                        None => fpush_bytes(&mut self.fbuf, &mut st, b"\\"),
                    }
                }
                b'$' if self.peek_at(1) == Some(b'\'') => { quoted = true; self.bump(); self.bump(); self.scan_ansic(&mut st, lim)?; }
                b'$' if self.peek_at(1) == Some(b'"') => { quoted = true; st.pilot = false; self.report.pilot = false; self.bump(); self.bump(); self.scan_dq(&mut st, lim)?; }
                b'$' | b'`' if self.scan_dollar(false, &mut st, lim)? => {}
                b'$' if self.peek_at(1).is_some_and(is_var_start) => {
                    st.dyn_ = true; st.pilot = false; self.bump();
                    if ident_start(self.peek().unwrap_or(0)) { while self.peek().is_some_and(is_idb) { self.bump(); } } else { self.bump(); }
                }
                b'!' if self.pos == start && self.peek_at(1) == Some(b'(') && !self.in_cond => { self.bump(); break; }
                c if is_ext(c) && self.peek_at(1) == Some(b'(') && (c != b'!' || self.pos > start || self.in_cond) => { st.dyn_ = true; st.pilot = false; self.scan_extglob(lim)?; }
                b'{' if is_brace_expand(sl(self.src, self.pos, lim)) => { st.dyn_ = true; st.pilot = false; self.bump(); }
                b'*' | b'?' | b'[' | b'~' => { st.dyn_ = true; st.pilot = false; self.bump(); }
                _ => { let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos); }
            }
        }
        let span = Span::new(start, self.pos);
        if core::mem::take(&mut self.word_opq) { self.opaque_site(span)?; }
        let (val, pilot, opaque) = self.ffin(st)?;
        Ok((span, val, pilot, opaque, quoted))
    }
    fn run_op(&mut self, b: u8, lim: usize) -> Result<bool, Error> {
        match b {
            b'\n' => {
                if self.expect_redir.is_some() { return Err(self.err("Expected redirection target")); }
                let end = self.pos; self.bump(); self.flush_cmd()?;
                if !self.hds.is_empty() { self.heredocs()?; }
                self.flush_pending_opaque(end)?; self.close_coproc(end)?;
                if let Some(f) = self.frames.last_mut().filter(|f| matches!(f.kind, F_LOOP | F_SEL) && f.phase == 2) { f.phase = 3; }
                (self.pipe_len, self.stmt_cmd, self.time_p) = (0, false, false); Ok(true)
            }
            b';' => {
                let end = self.pos; self.bump();
                let dbl = matches!(self.peek(), Some(b';' | b'&'));
                if dbl { self.bump(); if self.peek() == Some(b'&') { self.bump(); } }
                if !dbl && !self.stmt_cmd && !self.after_pipe && !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir
                    && !self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL) && matches!(f.phase, 1 | 2))
                { return Err(self.err("syntax error near unexpected token `;'")); }
                if dbl {
                    if !self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 4) { return Err(self.err("syntax error near unexpected token `;;'")); }
                    self.end_pipe(); self.flush_cmd()?; if let Some(f) = self.frames.last_mut() { f.phase = 2; }
                } else {
                    self.end_pipe(); self.flush_cmd()?;
                    if let Some(f) = self.frames.last_mut().filter(|f| matches!(f.kind, F_LOOP | F_SEL) && f.phase == 2) { f.phase = 3; }
                    self.flush_pending_opaque(end)?; self.close_coproc(end)?;
                }
                (self.pipe_len, self.stmt_cmd, self.time_p) = (0, false, false); Ok(true)
            }
            b'&' | b'|' => {
                let n = self.peek_at(1);
                if b == b'|' && n != Some(b'|') {
                    if self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 3) { self.bump(); return Ok(true); }
                    if !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir && !self.stmt_cmd { return Err(self.err("syntax error near unexpected token `|'")); }
                    self.bump(); if n == Some(b'&') { self.bump(); self.report.pilot = false; }
                    self.flush_cmd()?; self.stmt_cmd = false; self.after_pipe = true; self.pipe_len += 1; if self.pipe_len >= 2 { self.report.pilot = false; }
                } else {
                    self.bump(); if matches!((b, n), (b'&', Some(b'&')) | (b'|', Some(b'|'))) { self.bump(); }
                    if self.in_cond {
                        if self.cond_st == 0 || self.cond_un || self.cond_bin { return Err(self.err("expected expression in [[ ]]")); }
                        (self.cond_st, self.cond_un, self.cond_bin) = (0, false, false); return Ok(true);
                    }
                    if !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir && !self.stmt_cmd { return Err(self.err("syntax error near unexpected token")); }
                    self.report.pilot = false; self.end_pipe(); self.flush_cmd()?; self.stmt_cmd = false; self.pipe_len = 0;
                }
                Ok(true)
            }
            b'(' if !self.in_cond => {
                if self.peek_at(1) == Some(b'(') && !self.in_arr {
                    if self.cmd.has_word || self.cmd.has_assign || self.cmd.has_redir { return Err(self.err("syntax error near unexpected token `(('")); }
                    self.bump(); self.bump(); self.report.pilot = false; self.stmt_cmd = true; self.after_pipe = false;
                    self.scan_arith(lim, false)?;
                    if let Some(f) = self.frames.last_mut() { if f.kind == F_COPR { f.phase = 2; } if f.kind == F_LOOP && f.phase == 0 { f.phase = 3; } }
                    return Ok(true);
                }
                if self.in_arr { self.bump(); return Ok(true); }
                if self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 2) { self.bump(); if let Some(f) = self.frames.last_mut() { f.phase = 3; } return Ok(true); }
                if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase == 0) {
                    if self.peek_at(1) == Some(b')') { self.bump(); self.bump(); return Ok(true); }
                    if let Some(f) = self.frames.last_mut() { f.phase = 2; }
                }
                if self.cmd.has_word || self.cmd.has_assign || self.cmd.has_redir { return Err(self.err("syntax error near unexpected token `('")); }
                let s = self.pos; self.bump(); self.report.pilot = false; self.stmt_cmd = false; self.after_pipe = false; self.d_push()?;
                if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR && f.phase < 2) { f.phase = 1; }
                self.frames.try_push(Frame { kind: F_SUB, start: s, phase: 0, has_name: false })?; Ok(true)
            }
            b')' if !self.in_cond => {
                if self.in_arr { self.bump(); self.in_arr = false; return Ok(true); }
                if self.frames.last().is_some_and(|f| f.kind == F_CASE && matches!(f.phase, 2 | 3)) { self.bump(); if let Some(f) = self.frames.last_mut() { f.phase = 4; } return Ok(true); }
                self.end_pipe(); self.flush_cmd()?;
                if self.frames.last().is_some_and(|f| f.kind == F_SUB) {
                    self.frames.pop(); self.d_pop(); self.bump(); self.stmt_cmd = true;
                    if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase == 2) { self.frames.pop(); self.d_pop(); }
                    if let Some(pf) = self.frames.last_mut().filter(|f| f.kind == F_COPR) { pf.phase = 2; }
                    return Ok(true);
                }
                if self.frames.is_empty() {
                    let s = self.pos; self.bump();
                    self.opaque_site(Span::new(s, self.pos))?;
                    return Ok(true);
                }
                Err(self.err("syntax error near unexpected token `)'"))
            }
            b'(' if self.in_cond && self.cond_st == 0 => { self.d_push()?; self.cond_grp += 1; self.bump(); Ok(true) }
            b')' if self.in_cond && self.cond_grp > 0 && self.cond_st != 0 && !self.cond_un && !self.cond_bin => { self.cond_grp -= 1; self.d_pop(); self.bump(); Ok(true) }
            b'<' | b'>' if self.in_cond && self.cond_st == 2 => { self.cond_bin = true; self.cond_st = 4; self.bump(); Ok(true) }
            b'<' | b'>' if !self.in_cond => {
                if self.peek_at(1) == Some(b'(') {
                    self.expect_redir = None; self.cmd.has_redir = true; self.cmd.redirs += 1; self.cmd.redir_ok = false;
                    self.report.pilot = false; self.bump(); self.bump(); self.scan_subst(b')', lim)?; return Ok(true);
                }
                let mode = match (b, self.peek_at(1), self.peek_at(2)) {
                    (b'<', Some(b'<'), Some(b'<')) => { self.bump(); self.bump(); self.bump(); 3 }
                    (b'<', Some(b'<'), Some(b'-')) => { self.bump(); self.bump(); self.bump(); 5 }
                    (b'<', Some(b'<'), _) => { self.bump(); self.bump(); 4 }
                    (b'>', Some(b'>'), _) => { self.bump(); self.bump(); 1 }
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
        let (span, val, pilot, opaque, quoted) = self.scan_word(lim)?;
        let (ws, we) = (span.start as usize, span.end as usize);
        if let Some((mode, fd)) = self.expect_redir.take() {
            self.cmd.has_redir = true; self.cmd.redirs += 1;
            if mode == 4 || mode == 5 {
                self.hds.try_push(Hd { delim: val.unwrap_or_else(|| KBytes::new_in(self.budget)), strip: mode == 5, quoted })?;
                self.cmd.redir_ok = false;
            } else {
                self.report.opaque |= opaque;
                let sh = match val.as_deref() { Some(p) => self.shallow(p)?, None => false };
                self.cmd.redir_ok &= mode == 0 && fd == 1 && !self.redir_fd_var && pilot && sh;
                self.redir_fd_var = false;
            }
            if let Some(sp) = self.pending_opaque.as_mut() { sp.end = span.end; }
            return Ok(());
        }
        if self.in_arr { return Ok(()); }
        if !quoted && !self.in_cond && matches!(self.peek(), Some(b'<' | b'>')) {
            let raw = sl(self.src, ws, we);
            if !raw.is_empty() && raw.iter().all(u8::is_ascii_digit) {
                self.redir_fd = Some(match crate::util::parse_u64(raw) { Some(v) if v < u32::MAX as u64 => v as u32, _ => u32::MAX });
                return Ok(());
            }
            if raw.strip_prefix(b"{").and_then(|s| s.strip_suffix(b"}")).is_some_and(identifier) { self.redir_fd_var = true; return Ok(()); }
        }
        let (src, raw) = (self.src, sl(self.src, ws, we));
        if self.time_p && !quoted && raw == b"-p" { self.time_p = false; return Ok(()); }
        self.time_p = false;
        if let Some(f) = self.frames.last_mut() {
            if f.kind == F_FUNC && f.phase == 0 && !f.has_name {
                if !quoted && (raw == b"{" || (!raw.is_empty() && raw.iter().all(u8::is_ascii_digit))) { return Err(self.err("Expected function name")); }
                self.fns.try_push(span)?; f.has_name = true; return Ok(());
            }
            if f.kind == F_FUNC && f.phase == 0 && !quoted && raw == b"{" { f.phase = 1; self.stmt_cmd = false; return Ok(()); }
            if f.kind == F_FUNC && f.phase == 0 && !quoted && is_compound_kw(raw) { f.phase = 2; }
            if matches!(f.kind, F_LOOP | F_SEL) && !quoted {
                if f.phase == 0 { f.phase = 1; return Ok(()); }
                if f.phase == 1 && raw == b"in" { f.phase = 2; return Ok(()); }
                if f.phase == 2 && raw != b"do" { return Ok(()); }
                if matches!(f.phase, 1 | 2 | 3) && raw == b"do" { f.phase = 4; self.stmt_cmd = false; return Ok(()); }
            }
            if matches!(f.kind, F_LOOP | F_SEL) && f.phase == 2 { return Ok(()); }
            if f.kind == F_COPR && f.phase == 0 && !quoted && !is_compound_kw(raw) && !f.has_name {
                let rest = sl(src, self.pos, lim);
                let nxt = rest.iter().position(|&c| !is_ws(c)).map(|i| { let r = rest.get(i..).unwrap_or(b""); (r.get(..r.iter().position(|&c| is_delim(c)).unwrap_or(r.len())).unwrap_or(b""), r.first().copied()) });
                if nxt.is_some_and(|(w, c)| is_compound_kw(w) || c == Some(b'(')) { f.has_name = true; return Ok(()); }
                f.phase = 2;
            }
            if f.kind == F_CASE && f.phase == 0 { f.phase = 1; return Ok(()); }
            if f.kind == F_CASE && f.phase == 1 && !quoted && raw == b"in" { f.phase = 2; return Ok(()); }
            if f.kind == F_CASE && f.phase == 2 && !(raw == b"esac" && !quoted) { f.phase = 3; return Ok(()); }
            if f.kind == F_CASE && f.phase == 3 { return Ok(()); }
        }
        if !self.cmd.has_word && !quoted {
            match sl(src, ws, we) {
                b"[[" => { self.in_cond = true; self.cond_st = 0; self.cond_un = false; self.cond_bin = false; self.cond_grp = 0; self.stmt_cmd = true; self.after_pipe = false; self.report.pilot = false; self.d_push()?; if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR) { f.phase = 2; } return Ok(()); }
                b"]]" if self.in_cond => { if self.cond_grp != 0 || self.cond_st == 0 || self.cond_un || self.cond_bin { return Err(self.err("expected expression in [[ ]]")); } self.in_cond = false; self.d_pop(); return Ok(()); }
                b"!" if !self.in_cond || self.cond_st == 0 => { self.report.pilot = false; self.after_pipe = false; return Ok(()); }
                b"time" => { self.report.pilot = false; self.after_pipe = false; self.time_p = true; return Ok(()); }
                b"{" => { self.report.pilot = false; self.stmt_cmd = false; self.after_pipe = false; self.d_push()?; self.frames.try_push(Frame { kind: F_GRP, start: ws, phase: 0, has_name: false })?; return Ok(()); }
                b"}" if self.frames.last().is_some_and(|f| matches!(f.kind, F_GRP | F_FUNC)) => { self.end_pipe(); self.flush_cmd()?; self.frames.pop(); self.d_pop(); self.stmt_cmd = true; if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR) { f.phase = 2; } return Ok(()); }
                b"function" => { self.report.pilot = false; self.after_pipe = false; self.d_push()?; self.frames.try_push(Frame { kind: F_FUNC, start: ws, phase: 0, has_name: false })?; return Ok(()); }
                k @ (b"if" | b"while" | b"until" | b"for" | b"select" | b"case" | b"coproc") => {
                    self.report.pilot = false; self.stmt_cmd = false; self.after_pipe = false; self.d_push()?;
                    let (kind, phase) = match k { b"if" => (F_IF, 0), b"for" => (F_LOOP, 0), b"select" => (F_SEL, 0), b"case" => (F_CASE, 0), b"coproc" => (F_COPR, 0), _ => (F_LOOP, 4) };
                    self.frames.try_push(Frame { kind, start: ws, phase, has_name: false })?; return Ok(());
                }
                k @ (b"then" | b"elif" | b"else") => {
                    let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_IF) else { return Err(self.err("syntax error near unexpected token")) };
                    if k == b"then" { f.phase = 1; f.has_name = false; } else if k == b"elif" { f.phase = 0; } else { f.phase = 2; f.has_name = false; }
                    self.end_pipe(); self.flush_cmd()?; self.stmt_cmd = false; return Ok(());
                }
                b"do" if self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL)) => { self.end_pipe(); self.flush_cmd()?; self.stmt_cmd = false; return Ok(()); }
                b"do" => return Err(self.err("syntax error near unexpected token `do'")),
                k @ (b"fi" | b"done" | b"esac") => {
                    self.end_pipe(); self.flush_cmd()?;
                    let Some(f) = self.frames.pop() else { return Err(self.err("syntax error near unexpected token")) };
                    if k == b"fi" && (f.kind != F_IF || f.phase == 0 || !f.has_name) { return Err(self.err("syntax error near unexpected token `fi'")); }
                    self.stmt_cmd = true; self.d_pop();
                    if f.kind == F_SEL { self.pending_opaque = Some(Span::new(f.start, we)); }
                    if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase == 2) { self.frames.pop(); self.d_pop(); }
                    if let Some(pf) = self.frames.last_mut().filter(|f| f.kind == F_COPR) { pf.phase = 2; }
                    return Ok(());
                }
                b"}" | b"]]" | b"in" => { self.opaque_site(span)?; return Ok(()); }
                _ => {}
            }
        }
        if self.in_cond {
            let is_bin = !quoted && matches!(raw, b"==" | b"=" | b"!=" | b"=~" | b"<" | b">" | b"-eq" | b"-ne" | b"-lt" | b"-le" | b"-gt" | b"-ge" | b"-ef" | b"-nt" | b"-ot");
            if self.cond_st == 0 { self.cond_un = !quoted && is_cond_un(raw); self.cond_st = if self.cond_un { 1 } else { 2 }; }
            else if self.cond_st == 1 && is_bin { self.cond_un = false; self.cond_bin = true; self.cond_st = 4; }
            else if self.cond_st == 1 { self.cond_un = false; self.cond_st = 3; }
            else if self.cond_st == 2 && is_bin { self.cond_bin = true; self.cond_st = 4; }
            else if self.cond_st == 4 { self.cond_bin = false; self.cond_st = 3; }
            else { return Err(self.err("syntax error in conditional expression")); }
            return Ok(());
        }
        self.stmt_cmd = true; self.after_pipe = false;
        if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_IF && f.phase > 0) { f.has_name = true; }
        if !self.cmd.has_word {
            let raw = sl(src, ws, we);
            if let Some(eq) = raw.iter().position(|&c| c == b'=') {
                let lhs = raw.get(..eq).unwrap_or(b"");
                if !lhs.iter().any(|&c| matches!(c, b'\'' | b'"' | b'\\' | b'$' | b'`')) {
                    let base = lhs.strip_suffix(b"+").unwrap_or(lhs);
                    if identifier(base) || (base.contains(&b'[') && base.ends_with(b"]") && base.split(|&c| c == b'[').next().is_some_and(identifier)) {
                        if base.contains(&b'[') { self.opaque_site(span)?; }
                        self.cmd.has_assign = true; if self.peek() == Some(b'(') { self.in_arr = true; } return Ok(());
                    }
                }
            }
            if !quoted && self.peek() == Some(b'(') && self.peek_at(1) == Some(b')') {
                if !raw.is_empty() && raw.iter().all(u8::is_ascii_digit) { return Err(self.err("syntax error near unexpected token `('")); }
                self.fns.try_push(span)?; self.report.pilot = false; self.bump(); self.bump(); self.d_push()?;
                self.frames.try_push(Frame { kind: F_FUNC, start: ws, phase: 0, has_name: true })?; return Ok(());
            }
            self.cmd.has_word = true; self.cmd.span = span; self.cmd.indet = val.is_none();
            self.cmd.dyn_ = val.is_none() && !opaque; self.cmd.name = val; self.cmd.pilot = pilot; self.cmd.opaque = opaque;
        } else {
            let val = if sl(src, ws, we).ends_with(b"=") && self.peek() == Some(b'(') { self.in_arr = true; None } else { val };
            self.cmd.argc += 1; if self.cmd.argc >= ANALYSIS_ARGV { return Err(Error::Work); }
            self.cmd.opaque |= opaque; self.cmd.pilot &= pilot && (val.is_some() || self.cmd.allow_sc);
            self.cmd.dyn_ |= val.is_none() && !opaque; self.cmd.indet |= opaque;
            if self.cmd.argc == 1 { self.cmd.allow_sc = self.cmd.name.as_deref() == Some(b"printf") && val.is_some(); }
            self.cmd.args.try_push(val)?;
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
        if close.is_some() || !self.frames.is_empty() || self.expect_redir.is_some() { return Err(self.err("unexpected EOF")); }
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
}

pub(in super::super) fn analyze(
    source: &[u8], heredoc_limit: u64, budget: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<Report, Error> {
    if source.len() > SOURCE_CAP { return Err(Error::Work); }
    let mut c = Ctx {
        src: source, pos: 0, line: 1, col: 1, tokens: 0, depth: 0,
        hd_lim: heredoc_limit, hd_used: 0, budget, work,
        report: Report { pilot: true, opaque: false, sites: KVec::new_in(budget) },
        fns: KVec::new_in(budget), hds: KVec::new_in(budget), frames: KVec::new_in(budget),
        in_cond: false, cond_st: 0, cond_un: false, cond_bin: false, cond_grp: 0, stmt_cmd: false, after_pipe: false, pipe_len: 0, time_p: false,
        expect_redir: None, redir_fd: None, redir_fd_var: false, cmd: Cmd::new(budget),
        fbuf: [0; FIELD_CAP], sbuf: KBytes::new_in(budget), in_arr: false, pending_opaque: None, word_opq: false,
    };
    c.run(None)?;
    c.finish()?;
    Ok(c.report)
}

#[cfg(test)]
mod tests {
    use super::super::super::sites::Report;
    use crate::mem::{Budget, LimitId};

    #[test]
    fn bc2_sites_pilot_and_b1_b2_shapes() -> Result<(), &'static str> {
        let budget = Budget::root(LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
        for (src, pilot) in [
            ("printf x > '../scratch//a/../note'", true), ("printf x > /scratch/dir/file", false),
            ("printf x > /scratch-sibling/dir/file", true), ("printf x > 'source note'", true),
            ("printf x 2> /scratch/a", false), ("printf x >> /scratch/a", false),
            ("printf x > /scratch/a > /scratch/b", false), ("printf x > \"$target\"", false),
            ("printf '%s' \"$VAR\"", true), ("printf '%s' \"${VAR}\"", true),
            ("printf \"$FMT\" value", false), ("! ! pwd", false), ("printf $\"x\"", false),
            ("printf '%s' $HOME", false), ("printf '%s' $1", false), ("printf '%s' $@", false),
            ("printf '%s' $*", false), ("printf %s $HOME", false), ("printf '%s' \"$1\"", false),
            ("printf '%s' \"$@\"", false), ("printf '%s' \"$*\"", false), ("printf '%s' *.rs", false),
            ("printf '%s' ?", false), ("printf '%s' [a-z]", false), ("printf '%s' ~", false),
            ("printf '%s' ~/x", false), ("printf '%s' a{b,c}", false), ("printf '%s' {1..3}", false),
            ("printf '%s' @(a)", false), ("printf '%s' +(a)", false), ("printf '%s' *(a)", false),
            ("printf '%s' ?(a)", false), ("pwd |", false), ("pwd |&", false), ("pwd | ; ls", false),
            ("echo hi 1> /scratch/a", true), ("echo hi 4294967295> /scratch/a", false),
            ("echo hi 4294967297> /scratch/a", false), ("echo hi 18446744073709551616> /scratch/a", false),
            ("echo {x} y > /scratch/a", true), ("echo a!(b)", false), ("[[ a == !(b) ]]", false),
            ("[[ !(a) ]]", false), ("[[ -n == b ]]", false), ("[[ a < b ]]", false),
            ("[[ ( a ) ]]", false), ("[[ \"!\" == ! ]]", false), ("pwd |\ncat", true),
            ("pwd |\n", false), ("if true; then pwd |; fi", false),
        ] {
            let r = Report::analyze(src.as_bytes(), 1 << 20, &budget, &mut |_| Ok(())).map_err(|_| src)?;
            if r.pilot != pilot { return Err(src); }
        }
        for bad in [
            "| pwd", "|", "| ", "|& pwd", "pwd | | cat", "( | pwd )", "if true; then | pwd; fi",
            "&& pwd", "|| pwd", "& pwd", "echo !(a)", "echo !(a|b)", "ls !(*.rs)", "echo !(a)b",
            "printf '%s' !(a)", "echo ! (a)", "echo (a)", "[[ $a $b ]]", "[[ a b ]]",
            "if true; then ); fi", "{ ); }",
        ] {
            if Report::analyze(bad.as_bytes(), 1 << 20, &budget, &mut |_| Ok(())).is_ok() { return Err(bad); }
        }
        for opq in ["echo )", "echo x )", ")", "(echo x))", "!(a)", "! (a)"] {
            let r = Report::analyze(opq.as_bytes(), 1 << 20, &budget, &mut |_| Ok(())).map_err(|_| opq)?;
            if !r.opaque || r.pilot { return Err(opq); }
        }
        Ok(())
    }
}
