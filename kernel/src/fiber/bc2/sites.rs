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
    pilot: bool, dyn_: bool, opaque: bool, args: KVec<Option<KBytes>>, argc: usize, redirs: usize, redir_ok: bool,
}
impl Cmd {
    fn new(b: &Budget) -> Self {
        Self { has_word: false, has_assign: false, has_redir: false, span: Span::new(0, 0),
            name: None, pilot: true, dyn_: false, opaque: false, args: KVec::new_in(b),
            argc: 0, redirs: 0, redir_ok: true }
    }
}
struct Ctx<'a, 'w> {
    src: &'a [u8], pos: usize, line: u32, col: u32, tokens: usize, depth: u32,
    hd_lim: u64, hd_used: u64, budget: &'a Budget, work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
    report: Report, fns: KVec<Span>, hds: KVec<Hd>, frames: KVec<Frame>,
    in_cond: bool, cond_st: u8, cond_un: bool, cond_bin: bool, stmt_cmd: bool, pipe_len: usize, time_p: bool,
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
    fn flush_cmd(&mut self) -> Result<(), Error> {
        if !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir { return Ok(()); }
        let c = core::mem::replace(&mut self.cmd, Cmd::new(self.budget));
        if c.has_assign { self.report.pilot = false; }
        if c.has_redir { self.report.pilot &= c.redirs == 1 && c.redir_ok && !c.has_assign; }
        if !c.has_word { self.report.pilot = false; return Ok(()); }
        if self.report.sites.len() == SITE_CAP || c.argc >= ANALYSIS_ARGV { return Err(Error::Work); }
        let indet = c.name.is_none();
        self.report.opaque |= c.opaque; self.report.pilot &= c.pilot && !indet;
        let mut site = Site { span: c.span, dynamic: (indet && !c.opaque) || c.dyn_, indeterminate: indet, name: c.name, args: c.args };
        if site.name.is_some() {
            let mut allow_sc = false;
            for (i, a) in site.args.iter().enumerate() {
                if a.is_none() { site.dynamic = true; if !allow_sc { self.report.pilot = false; } }
                if i == 0 { allow_sc = site.name.as_deref() == Some(b"printf") && a.is_some(); }
            }
        }
        Ok(self.report.sites.try_push(site)?)
    }
    fn close_coproc(&mut self, end: usize) -> Result<(), Error> {
        if let Some(f) = self.frames.last().filter(|f| f.kind == F_COPR && f.phase == 2) {
            let start = f.start; self.frames.pop(); self.d_pop(); self.opaque_site(Span::new(start, end))?;
        }
        Ok(())
    }
}
