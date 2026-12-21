//! Command-site analysis reusing bc2's lexer/quote helpers without `Ast::parse_analysis`.
use super::super::sites::{Report, Site, SOURCE_CAP};
use super::super::syntax::{ident_start, identifier, ANALYSIS_ARGV, ANALYSIS_DEPTH, Error, Span, TOKEN_CAP};
use super::lex::is_var_start;
use super::quote::{decode_ansic_step, utf8_len, AnsiRun};
use crate::mem::{Budget, KBytes, KVec, MemError};

#[derive(Clone, Copy)]
struct Se(u8);
const E_SYN: Se = Se(1);
const E_WORK: Se = Se(2);
const E_LEX: Se = Se(3);
type R<T> = Result<T, Se>;
impl From<MemError> for Se { fn from(_: MemError) -> Self { E_WORK } }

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
    src: &'a [u8], pos: usize, next_cp: usize, tokens: usize, depth: u32,
    hd_lim: u64, hd_used: u64, budget: &'a Budget, work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
    report: Report, fns: KVec<Span>, hds: KVec<Hd>, frames: KVec<Frame>,
    in_cond: bool, cond_st: u8, cond_un: bool, cond_bin: bool, cond_grp: u32, stmt_cmd: bool, after_op: u8, pipe_len: usize, pipe_pre: u8,
    expect_redir: Option<(u8, u32)>, redir_fd: Option<u32>, redir_fd_var: bool, cmd: Cmd,
    fbuf: [u8; FIELD_CAP], sbuf: KBytes, arr_d: u32, arr_opq: Option<usize>, no_kw: bool, pending_opaque: Option<Span>, word_opq: bool, argv_hit: bool,
}
fn in_tab(t: &[u8], w: &[u8]) -> bool { tab_pos(t, w).is_some() }
fn tab_pos(t: &[u8], w: &[u8]) -> Option<u8> {
    let (mut i, mut s, mut idx) = (0, 0, 0u8);
    while i <= t.len() {
        if t.get(i).is_none_or(|&b| b == 0) {
            if t.get(s..i) == Some(w) { return Some(idx); }
            s = i + 1; idx = idx.wrapping_add(1);
        }
        i += 1;
    }
    None
}
const KW_COMP: &[u8] = b"if\0while\0until\0for\0select\0case\0{\0[[";
const KW_CLOSED: &[u8] = b":\0true\0false\0[\0test\0echo\0pwd\0ls\0cat\0grep\0printf\0mcp_read";
const KW_COND_UN: &[u8] = b"-a\0-b\0-c\0-d\0-e\0-f\0-g\0-h\0-k\0-n\0-o\0-p\0-r\0-s\0-t\0-u\0-v\0-w\0-x\0-z\0-G\0-L\0-N\0-O\0-R\0-S";
const KW_COND_BIN: &[u8] = b"<\0>\0-eq\0-ne\0-lt\0-le\0-gt\0-ge\0-ef\0-nt\0-ot";
const KW_LOOP_BAD: &[u8] = b"if\0then\0elif\0else\0fi\0while\0until\0for\0case\0esac\0}\0!\0function\0time";
const KW_SEMI_OK: &[u8] = b"fi\0done\0esac\0}\0then\0elif\0else\0do";
const KW_ALL: &[u8] = b"[[\0]]\0!\0time\0{\0}\0function\0if\0while\0until\0for\0case\0select\0coproc\0then\0elif\0else\0do\0fi\0done\0esac";
fn is_ws(b: u8) -> bool { matches!(b, b' ' | b'\t' | b'\r') }
fn is_delim(b: u8) -> bool { b" \t\r\n;&|()<>".contains(&b) }
fn is_idb(b: u8) -> bool { b.is_ascii_alphanumeric() || b == b'_' }
fn is_ext(b: u8) -> bool { b"@+*?!".contains(&b) }
fn is_compound_kw(w: &[u8]) -> bool { in_tab(KW_COMP, w) }
fn is_closed(n: &[u8]) -> bool { in_tab(KW_CLOSED, n) }
fn is_cond_un(w: &[u8]) -> bool { in_tab(KW_COND_UN, w) }
fn is_assign(raw: &[u8]) -> Option<bool> {
    let lhs = raw.get(..raw.iter().position(|&c| c == b'=')?)?;
    let base = lhs.strip_suffix(b"+").unwrap_or(lhs);
    if identifier(base) { return Some(false); }
    let lb = base.iter().position(|&c| c == b'[')?;
    if !base.ends_with(b"]") || !identifier(base.get(..lb)?) { return None; }
    let (mut i, mut d, mut esc) = (lb, 0u32, false);
    while let Some(&c) = base.get(i) {
        i += 1;
        if esc { esc = false; }
        else if c == b'\\' { esc = true; }
        else if c == b'[' { d += 1; }
        else if c == b']' { d -= 1; if d == 0 { return (i == base.len()).then_some(true); } }
    }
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
fn scan_brace_bits(src: &[u8], start: usize, lim: usize, ext: bool, b: &Budget) -> R<(usize, KVec<u8>)> {
    let mut dlim = start;
    let (mut has_rb, mut has_sep, mut prev_dot) = (false, false, false);
    while dlim < lim {
        let c = src.get(dlim).copied().unwrap_or(0);
        if !ext && is_delim(c) { break; }
        if c == b'}' { has_rb = true; }
        else if c == b',' { has_sep = true; }
        else if c == b'.' && prev_dot { has_sep = true; }
        prev_dot = c == b'.';
        dlim += 1;
    }
    let len = dlim - start;
    if !has_rb || !has_sep { return Ok((dlim, KVec::new_in(b))); }
    let mut bits = KVec::new_in(b);
    bits.try_reserve(len.div_ceil(8))?;
    for _ in 0..len.div_ceil(8) { bits.try_push(0)?; }
    let mut stk = KVec::<(usize, u8)>::new_in(b);
    for rel in 0..len {
        match src.get(start + rel).copied().unwrap_or(0) {
            b'{' => stk.try_push((rel, 0))?,
            b'}' => if let Some((op, fl)) = stk.pop() {
                let ok = (fl & 1) != 0 || ((fl & 2) != 0 && is_brace_range(sl(src, start + op + 1, start + rel)));
                if ok { if let Some(slot) = bits.get_mut(op / 8) { *slot |= 1 << (op & 7); } }
            },
            b',' => if let Some(top) = stk.last_mut() { top.1 |= 1; },
            b'.' if rel + 1 < len && src.get(start + rel + 1) == Some(&b'.') => if let Some(top) = stk.last_mut() { top.1 |= 2; },
            _ => {}
        }
    }
    Ok((dlim, bits))
}
fn has_opq(b: &[u8]) -> bool { b.iter().any(|c| b"$`<>".contains(c)) }
fn skip_q(src: &[u8], mut i: usize, lim: usize, q: u8) -> usize {
    while i < lim { match src.get(i) { Some(b'\\') if q == b'"' => i = (i + 2).min(lim), Some(&c) if c == q => return i + 1, _ => i += 1 } }
    i.min(lim)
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
fn last_unesc_rb(src: &[u8], start: usize, end: usize) -> usize {
    let mut i = end;
    while i > start {
        i -= 1;
        if src.get(i) == Some(&b']') {
            let (mut bs, mut k) = (0usize, i);
            while k > start && src.get(k - 1) == Some(&b'\\') { bs += 1; k -= 1; }
            if bs % 2 == 0 { return i + 1; }
            i = k;
        }
    }
    0
}
fn build_glob_closes(src: &[u8], base: usize, te: usize, b: &Budget) -> R<KVec<u32>> {
    let len = te.saturating_sub(base);
    let mut out = KVec::<u32>::new_in(b);
    out.try_reserve(len + 1)?;
    for _ in 0..=len { out.try_push(u32::MAX)?; }
    let (mut nc, mut nd, mut ne, mut i) = (len, len, len, len);
    while i > 0 {
        i -= 1;
        let k = i + 2;
        if k + 1 < len && src.get(base + k + 1) == Some(&b']') {
            match src.get(base + k).copied().unwrap_or(0) { b':' => nc = k + 2, b'.' => nd = k + 2, b'=' => ne = k + 2, _ => {} }
        }
        let val = match src.get(base + i).copied().unwrap_or(0) {
            b']' => i as u32,
            b'\\' if i + 1 < len => out.get(i + 2).copied().unwrap_or(u32::MAX),
            b'[' if i + 1 < len && matches!(src.get(base + i + 1), Some(b':' | b'.' | b'=')) => {
                let nxt = match src.get(base + i + 1).copied().unwrap_or(0) { b':' => nc, b'.' => nd, _ => ne };
                out.get(nxt).copied().unwrap_or(u32::MAX)
            }
            _ => out.get(i + 1).copied().unwrap_or(u32::MAX),
        };
        if let Some(slot) = out.get_mut(i) { *slot = val; }
    }
    Ok(out)
}
struct BrkCache { base: usize, te: usize, last: usize, hits: u8, closes: KVec<u32> }
impl BrkCache {
    fn new(b: &Budget) -> Self { Self { base: 0, te: 0, last: 0, hits: 0, closes: KVec::new_in(b) } }
    fn reset(&mut self, src: &[u8], tok: usize, pos: usize, lim: usize, sub_end: usize) {
        self.base = pos; self.te = scan_tok_end(src, tok, pos, lim, sub_end, false);
        self.last = last_unesc_rb(src, pos, self.te); self.hits = 0; self.closes.clear();
    }
    fn close(&mut self, ctx: &mut Ctx<'_, '_>) -> R<Option<usize>> {
        if ctx.pos >= self.last { return Ok(None); }
        if self.hits == 0 {
            self.hits = 1;
            return Ok(find_glob_bracket(sl(ctx.src, ctx.pos, self.te)).map(|r| ctx.pos + r));
        }
        if self.hits == 1 {
            self.hits = 2;
            ctx.charge((self.te.saturating_sub(self.base) as u64).div_ceil(32))?;
            self.closes = build_glob_closes(ctx.src, self.base, self.te, ctx.budget)?;
        }
        let mut i = ctx.pos + 1 + usize::from(matches!(ctx.src.get(ctx.pos + 1), Some(b'!' | b'^')));
        if i < self.te && ctx.src.get(i) == Some(&b']') { i += 1; }
        let v = self.closes.get(i.saturating_sub(self.base)).copied().unwrap_or(u32::MAX);
        Ok((v != u32::MAX).then_some(self.base + v as usize))
    }
}
fn sub_assign_end(src: &[u8], start: usize, lim: usize) -> Option<usize> {
    let (mut i, mut d) = (start + 1, 1u32);
    while i < lim && d > 0 { match src.get(i).copied()? { b'\\' => i += 2, q @ (b'\'' | b'"') => i = skip_q(src, i + 1, lim, q), b'[' => { d += 1; i += 1; } b']' => { d -= 1; i += 1; } b'\n' => return None, _ => i += 1 } }
    (d == 0 && matches!(src.get(i..), Some([b'=', ..]) | Some([b'+', b'=', ..]))).then_some(i)
}
fn skip_bal(src: &[u8], mut i: usize, lim: usize, o: u8, cl: u8, esc: bool) -> usize {
    let mut d = 1u32;
    while i < lim && d > 0 {
        match src.get(i) {
            Some(b'\\') if esc => i += 2,
            Some(&x) if x == o => { d += 1; i += 1; }
            Some(&x) if x == cl => { d -= 1; i += 1; }
            _ => i += 1,
        }
    }
    i.min(lim)
}
fn scan_tok_end(src: &[u8], start: usize, mut i: usize, lim: usize, mut sub_end: usize, ext: bool) -> usize {
    let mut qd = false;
    while i < lim {
        let c = src.get(i).copied().unwrap_or(0); if !ext && i >= sub_end && is_delim(c) { break; }
        match c {
            b'\\' => i = (i + 2).min(lim),
            q @ (b'\'' | b'"') => { qd = true; i = skip_q(src, i + 1, lim, q); }
            b'$' if matches!(src.get(i + 1), Some(b'(' | b'{')) => { let (o, cl) = if src.get(i + 1) == Some(&b'(') { (b'(', b')') } else { (b'{', b'}') }; i = skip_bal(src, i + 2, lim, o, cl, true); }
            b'`' => { i += 1; while i < lim { match src.get(i) { Some(b'\\') => i += 2, Some(b'`') => { i += 1; break; } _ => i += 1 } } }
            b'[' if !qd && i >= sub_end && identifier(sl(src, start, i)) => { if let Some(e) = sub_assign_end(src, i, lim) { sub_end = e; i = e; } else { i += 1; } }
            b'=' if !qd && i >= sub_end && src.get(i + 1) == Some(&b'(') && is_assign(sl(src, start, i + 1)).is_some() => i = skip_bal(src, i + 2, lim, b'(', b')', true),
            _ => i += 1,
        }
    }
    i.min(lim)
}

impl<'a, 'w> Ctx<'a, 'w> {
    fn charge(&mut self, n: u64) -> R<()> { (self.work)(n).map_err(|()| E_WORK) }
    #[inline(always)] fn cp(&mut self, at: usize) -> R<()> { if at >= self.next_cp { self.charge(1)?; self.next_cp = at + 32; } Ok(()) }
    #[inline(always)] fn d_push(&mut self) -> R<()> { self.depth = self.depth.checked_add(1).ok_or(E_WORK)?; if self.depth > ANALYSIS_DEPTH { Err(E_WORK) } else { Ok(()) } }
    #[inline(always)] fn d_pop(&mut self) { self.depth = self.depth.saturating_sub(1); }
    #[inline(always)] fn peek(&self) -> Option<u8> { self.src.get(self.pos).copied() }
    #[inline(always)] fn peek_at(&self, k: usize) -> Option<u8> { self.src.get(self.pos + k).copied() }
    #[inline(always)] fn bump(&mut self) -> Option<u8> { let b = *self.src.get(self.pos)?; self.pos += 1; Some(b) }
    fn bump_u(&mut self) { if self.pos < self.src.len() { self.pos += utf8_len(sl(self.src, self.pos, self.pos + 4)); } }
    fn tick(&mut self) -> R<()> { self.tokens += 1; if self.tokens > TOKEN_CAP { Err(E_WORK) } else { self.charge(1) } }
    fn skip_ws(&mut self) -> R<()> {
        loop {
            self.cp(self.pos)?;
            match self.peek() {
                Some(b) if is_ws(b) => { self.bump(); }
                Some(b'\\') if self.peek_at(1) == Some(b'\n') => { self.bump(); self.bump(); }
                Some(b'#') => { while self.peek().is_some_and(|c| c != b'\n') { self.cp(self.pos)?; self.bump(); } break; }
                _ => break,
            }
        }
        Ok(())
    }
    fn opaque_site(&mut self, span: Span) -> R<()> {
        self.report.opaque = true; self.report.pilot = false;
        if span.is_empty() { return Ok(()); }
        for i in 0..self.report.sites.len() { self.charge(1)?; if let Some(s) = self.report.sites.get(i) { if s.span == span && s.name.is_none() && s.args.is_empty() { return Ok(()); } } }
        if self.report.sites.len() == SITE_CAP { return Err(E_WORK); }
        Ok(self.report.sites.try_push(Site { span, name: None, args: KVec::new_in(self.budget), dynamic: true, indeterminate: true })?)
    }
    fn flush_pending_opaque(&mut self, end: usize) -> R<()> {
        if let Some(sp) = self.pending_opaque.take() { let mut e = end; while e > sp.start as usize && is_ws(self.src.get(e - 1).copied().unwrap_or(0)) { e -= 1; } self.opaque_site(Span::new(sp.start as usize, e))?; } Ok(())
    }
    fn shallow(&mut self, path: &[u8]) -> R<bool> {
        self.charge((path.len() as u64).div_ceil(32))?; if path.contains(&0) { return Ok(false); }
        let (mut d, mut scr) = (usize::from(!path.starts_with(b"/")), false);
        for c in path.split(|&b| b == b'/') { self.charge(1)?; match c { b"" | b"." => {} b".." => d = d.saturating_sub(1), _ => { if d == 0 { scr = c == b"scratch"; } d += 1; } } }
        Ok(!scr || d <= 2)
    }
    fn ffin(&mut self, st: Fold) -> R<(Option<KBytes>, bool, bool)> {
        if st.dyn_ { return Ok((None, st.pilot, st.opaque)); } if st.len > FIELD_CAP { return Err(E_WORK); }
        self.charge((st.len as u64).div_ceil(32))?;
        if self.fbuf.get(..st.len).is_some_and(|b| core::str::from_utf8(b).is_ok()) { Ok((Some(crate::util::bytes_in(self.fbuf.get(..st.len).ok_or(E_WORK)?, self.budget)?), st.pilot, st.opaque)) } else { Ok((None, st.pilot, true)) }
    }
    fn end_pipe(&mut self) {
        if self.after_op == 1 && !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir { self.report.pilot = false; }
        self.after_op = 0;
    }
    fn flush_cmd(&mut self) -> R<()> {
        self.redir_fd = None; self.redir_fd_var = false;
        if !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir { return Ok(()); }
        let c = core::mem::replace(&mut self.cmd, Cmd::new(self.budget));
        if c.has_assign { self.report.pilot = false; }
        if c.has_redir { self.report.pilot &= c.redirs == 1 && c.redir_ok && !c.has_assign; }
        if !c.has_word { self.report.pilot = false; return Ok(()); }
        if self.report.sites.len() == SITE_CAP { return Err(E_WORK); }
        if c.argc >= ANALYSIS_ARGV { self.argv_hit = true; return Ok(()); }
        self.report.opaque |= c.opaque; self.report.pilot &= c.pilot && !c.indet;
        if c.name.is_none() && c.args.is_empty() && c.dyn_ && c.indet
            && self.report.sites.iter().any(|s| s.span == c.span && s.name.is_none() && s.args.is_empty())
        {
            return Ok(());
        }
        Ok(self.report.sites.try_push(Site { span: c.span, dynamic: c.dyn_, indeterminate: c.indet, name: c.name, args: c.args })?)
    }
    fn close_coproc(&mut self, end: usize) -> R<()> {
        let mut e = end; while e > 0 && is_ws(self.src.get(e - 1).copied().unwrap_or(0)) { e -= 1; }
        while let Some(f) = self.frames.last().filter(|f| f.kind == F_COPR && f.phase == 2) { let start = f.start; self.frames.pop(); self.d_pop(); self.opaque_site(Span::new(start, e.max(start)))?; }
        Ok(())
    }
    fn heredocs(&mut self) -> R<()> {
        let hds = core::mem::replace(&mut self.hds, KVec::new_in(self.budget));
        for hd in hds.iter() {
            let (bs, mut be, mut joined, mut found, mut lines) = (self.pos, self.pos, false, false, KVec::<(usize, usize)>::new_in(self.budget));
            while self.pos < self.src.len() {
                let ls = self.pos; while let Some(b) = self.peek() { self.bump(); if b == b'\n' { break; } }
                let (le, nl) = (self.pos, self.pos > ls && self.src.get(self.pos - 1) == Some(&b'\n'));
                let l0 = sl(self.src, ls, le);
                let mut l = l0.strip_suffix(b"\n").unwrap_or(l0);
                if hd.strip { while let Some(r) = l.strip_prefix(b"\t") { l = r; } }
                self.charge(1 + ((le - ls) as u64).div_ceil(32))?; be = le;
                if l == hd.delim.as_slice() { found = true; break; }
                self.hd_used = self.hd_used.saturating_add((le - ls) as u64);
                if self.hd_used > self.hd_lim { return Err(E_WORK); }
                if !hd.quoted {
                    if nl { let (mut n, mut k) = (0usize, l.len()); while k > 0 && l.get(k - 1) == Some(&b'\\') { n += 1; k -= 1; } if n % 2 == 1 { joined = true; } }
                    lines.try_push((ls, le))?;
                }
            }
            if hd.quoted || lines.is_empty() { continue; }
            let sv = self.pos;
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
                let ocp = self.next_cp;
                for &(ls, le) in lines.iter() {
                    self.pos = ls; self.next_cp = ls;
                    while self.pos < le { match self.peek() { Some(b'\\') => { self.bump(); if self.pos < le { self.bump(); } self.cp(self.pos)?; } Some(b'$') | Some(b'`') if !self.scan_dollar(true, &mut Fold { len: 0, dyn_: true, pilot: false, opaque: false }, le)? => { self.bump(); } Some(b'$') | Some(b'`') => {} _ => { self.bump(); } } }
                }
                self.next_cp = ocp.max(sv);
                if core::mem::take(&mut self.word_opq) { self.opaque_site(Span::new(bs, be))?; }
            }
            self.pos = sv;
        }
        Ok(())
    }
    // Handles `$(`, `$((`, `${`, `` ` ``; returns false when the byte is not a compound expansion.
    fn scan_dollar(&mut self, dq: bool, st: &mut Fold, lim: usize) -> R<bool> {
        match (self.peek(), self.peek_at(1), self.peek_at(2)) {
            (Some(b'$'), Some(b'('), Some(b'(')) => { st.dyn_ = true; st.pilot = false; self.report.pilot = false; self.bump(); self.bump(); self.bump(); self.scan_arith(lim, true, false)?; Ok(true) }
            (Some(b'$'), Some(b'('), _) => { st.dyn_ = true; st.pilot = false; self.report.pilot = false; self.bump(); self.bump(); self.scan_subst(b')', lim)?; Ok(true) }
            (Some(b'$'), Some(b'{'), _) => { self.bump(); self.bump(); if dq { self.scan_param(true, st, lim)?; } else { st.dyn_ = true; st.pilot = false; let mut p = *st; self.scan_param(false, &mut p, lim)?; st.opaque |= p.opaque; } Ok(true) }
            (Some(b'`'), _, _) => { st.dyn_ = true; st.pilot = false; self.report.pilot = false; let bs = self.pos; self.bump(); self.scan_bt(bs, dq, lim)?; Ok(true) }
            _ => Ok(false),
        }
    }
    fn pop_fn(&mut self) { if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase != 1) { self.frames.pop(); self.d_pop(); } }
    fn copr_body(&mut self) { if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR && f.phase < 2) { f.phase = 2; } }
    fn close_f(&mut self, ws: usize) -> R<()> {
        self.end_pipe(); self.flush_cmd()?; self.flush_pending_opaque(ws)?; self.close_coproc(ws)
    }
    fn open_f(&mut self, kind: u8, start: usize, phase: u8, pre: bool) -> R<()> {
        self.mark_if();
        if pre { self.flush_cmd()?; self.close_coproc(start)?; }
        self.report.pilot = false; (self.stmt_cmd, self.after_op, self.pipe_pre) = (false, 0, 0);
        self.d_push()?;
        Ok(self.frames.try_push(Frame { kind, start, phase, has_name: false })?)
    }
    fn run_sub(&mut self, start: usize, end: usize, close: Option<u8>, lim: usize) -> R<()> {
        let (orig, op, ocp) = (self.src, self.pos, self.next_cp);
        self.src = sl(orig, 0, end.min(lim));
        (self.pos, self.next_cp) = (start, start);
        let sv = (self.in_cond, self.cond_st, self.cond_un, self.cond_bin, self.cond_grp, self.stmt_cmd, self.after_op, self.arr_d, self.arr_opq.take(), self.no_kw, self.pipe_len, self.pipe_pre, self.expect_redir.take(), self.pending_opaque.take(), self.word_opq);
        let sc = core::mem::replace(&mut self.cmd, Cmd::new(self.budget));
        let sf = core::mem::replace(&mut self.frames, KVec::new_in(self.budget));
        let sh = core::mem::replace(&mut self.hds, KVec::new_in(self.budget));
        (self.in_cond, self.cond_st, self.cond_un, self.cond_bin, self.cond_grp, self.stmt_cmd, self.after_op, self.arr_d, self.no_kw, self.pipe_len, self.pipe_pre, self.word_opq) = (false, 0, false, false, 0, false, 0, 0, false, 0, 0, false);
        let res = self.run(close);
        let np = self.pos;
        (self.src, self.pos, self.next_cp, self.cmd, self.frames, self.hds) = (orig, if close.is_some() { np } else { op }, ocp.max(if close.is_some() { np } else { op }), sc, sf, sh);
        (self.in_cond, self.cond_st, self.cond_un, self.cond_bin, self.cond_grp, self.stmt_cmd, self.after_op, self.arr_d, self.arr_opq, self.no_kw, self.pipe_len, self.pipe_pre, self.expect_redir, self.pending_opaque, self.word_opq) = sv;
        res
    }
    fn scan_bt(&mut self, bs: usize, dq: bool, lim: usize) -> R<()> {
        self.d_push()?;
        let (mut esc, mut closed) = (false, false);
        while self.pos < lim {
            let b = self.bump().unwrap_or(0); self.cp(self.pos)?;
            if b == b'\\' {
                if let Some(nx) = self.peek() {
                    if matches!(nx, b'$' | b'`' | b'\\') || (dq && nx == b'"') { esc = true; }
                    if self.pos < lim { self.bump(); }
                }
                continue;
            }
            if b == b'`' { closed = true; break; }
        }
        if !closed { self.d_pop(); return Err(E_LEX); }
        let be = self.pos;
        if esc { self.d_pop(); return self.opaque_site(Span::new(bs, be)); }
        let res = self.run_sub(bs + 1, be - 1, None, lim);
        self.d_pop(); res?; self.report.pilot = false;
        Ok(())
    }
    fn scan_subst(&mut self, close: u8, lim: usize) -> R<()> {
        self.d_push()?;
        let res = self.run_sub(self.pos, lim, Some(close), lim);
        self.d_pop(); res
    }
    fn scan_arith(&mut self, lim: usize, exp: bool, cfor: bool) -> R<()> {
        let start = self.pos.saturating_sub(if exp { 3 } else { 2 });
        if exp { self.d_push()?; }
        let (closed, bad_k) = self.scan_arith_inner(lim, 0, cfor)?;
        if exp { self.d_pop(); }
        if !closed { return Err(E_LEX); } if bad_k { self.opaque_site(Span::new(start, self.pos))?; }
        Ok(())
    }
    fn scan_arith_inner(&mut self, lim: usize, close: u8, cfor: bool) -> R<(bool, bool)> {
        let (mut pd, mut closed, mut bad_k, mut semis, mut lnb, mut bend, mut qm, mut ws) = (0u32, false, false, 0u8, 0u8, false, 0u32, false);
        let mut dummy = Fold { len: 0, dyn_: true, pilot: false, opaque: false };
        while self.pos < lim {
            let b = self.peek().unwrap_or(0); self.cp(self.pos)?;
            if is_ws(b) || b == b'\n' { ws = true; self.bump(); continue; }
            if cfor && pd == 0 && semis >= 3 && !(b == b')' && self.peek_at(1) == Some(b')')) { return Err(E_SYN); }
            let adj_op = ws && (lnb.is_ascii_alphanumeric() || matches!(lnb, b'_' | b')' | b']'));
            match b {
                b'(' => { self.d_push()?; pd += 1; self.bump(); (lnb, bend, ws) = (b'(', false, false); }
                b')' if pd > 0 => { pd -= 1; self.d_pop(); self.bump(); (lnb, bend, ws) = (b')', false, false); }
                b')' if close == 0 && self.pos + 1 < lim && self.peek_at(1) == Some(b')') => { bad_k |= bend || qm > 0; self.bump(); self.bump(); closed = true; break; }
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
                        while self.pos < lim && bd > 0 { self.cp(self.pos)?; match self.peek().unwrap_or(0) { b'[' => { bd += 1; self.bump(); } b']' => { bd -= 1; self.bump(); } b'$' | b'`' if self.scan_dollar(false, &mut dummy, lim)? => { kb = true; } b'`' | b'$' | b'<' | b'>' => { kb = true; self.bump(); } _ => { self.bump(); } } }
                        if kb { bad_k = true; self.report.sites.truncate(saved); }
                    } else { let (_, bk) = self.scan_arith_inner(lim, b']', false)?; bad_k |= bk; }
                    if self.peek() == Some(b'[') { bad_k = true; }
                }
                b'$' if self.peek_at(1) == Some(b'{') => { bad_k = true; self.scan_dollar(false, &mut dummy, lim)?; (lnb, bend, ws) = (b'a', false, false); }
                b'$' | b'`' if self.scan_dollar(false, &mut dummy, lim)? => { bad_k |= core::mem::take(&mut self.word_opq); (lnb, bend, ws) = (b'a', false, false); }
                b'+' | b'-' if self.peek_at(1) == Some(b) && (lnb.is_ascii_alphanumeric() || matches!(lnb, b'_' | b')' | b']')) => { self.bump(); self.bump(); (lnb, bend, ws) = (b'a', false, false); }
                b'0'..=b'9' if !lnb.is_ascii_alphanumeric() && lnb != b'_' || ws => {
                    if adj_op { bad_k = true; }
                    let ns = self.pos; while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_') { self.cp(self.pos)?; self.bump(); }
                    let lit = sl(self.src, ns, self.pos);
                    if self.peek() == Some(b'[') { bad_k = true; }
                    if self.peek() == Some(b'#') {
                        self.bump(); let ds = self.pos;
                        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'@')) { self.cp(self.pos)?; self.bump(); }
                        let base = crate::util::parse_u64(lit).unwrap_or(0); let digs = sl(self.src, ds, self.pos);
                        if !(2..=64).contains(&base) || digs.is_empty() || digs.iter().any(|&c| { let v = match c { b'0'..=b'9' => (c - b'0') as u64, b'a'..=b'z' => (c - b'a' + 10) as u64, b'A'..=b'Z' => (c - b'A' + 36) as u64, b'@' => 62, b'_' => 63, _ => 99 }; v >= base }) { bad_k = true; }
                    } else if let Some(h) = lit.strip_prefix(b"0x").or_else(|| lit.strip_prefix(b"0X")) {
                        if h.is_empty() || !h.iter().all(u8::is_ascii_hexdigit) { bad_k = true; }
                    } else if lit.starts_with(b"0") && lit.len() > 1 && !lit.iter().all(|&c| matches!(c, b'0'..=b'7')) { bad_k = true; }
                    else if !lit.iter().all(u8::is_ascii_digit) { bad_k = true; }
                    (lnb, bend, ws) = (b'0', false, false);
                }
                _ => { if adj_op && (b.is_ascii_alphabetic() || b == b'_') { bad_k = true; } lnb = b; bend = b"+-*/%&|^=<>!~,".contains(&b); ws = false; self.bump_u(); }
            }
        }
        while pd > 0 { self.d_pop(); pd -= 1; }
        Ok((closed, bad_k))
    }
    fn scan_param_name_at(&mut self, lim: usize) -> R<(usize, bool)> {
        let start = self.pos;
        let Some(first) = self.peek() else { return Ok((start, false)); };
        if ident_start(first) {
            self.bump();
            while self.peek().is_some_and(is_idb) { self.cp(self.pos)?; self.bump(); }
            if self.peek() == Some(b'[') {
                let (sv, mut d) = (self.pos, 1u32);
                self.bump();
                while self.pos < lim && d > 0 {
                    self.cp(self.pos)?;
                    match self.peek().unwrap_or(0) {
                        b'\\' if self.pos + 1 < lim => { self.bump(); self.bump(); }
                        b'[' => { d += 1; self.bump(); }
                        b']' => { d -= 1; self.bump(); }
                        _ => self.bump_u(),
                    }
                }
                if d == 0 {
                    if self.peek() == Some(b'[') { return Ok((self.pos, true)); }
                } else { self.pos = sv; }
            }
            return Ok((self.pos, false));
        }
        if first.is_ascii_digit() {
            self.bump();
            while self.peek().is_some_and(|b| b.is_ascii_digit()) { self.cp(self.pos)?; self.bump(); }
            return Ok((self.pos, false));
        }
        if b"?$!#@*-".contains(&first) { self.bump(); return Ok((self.pos, false)); }
        Ok((start, false))
    }
    fn skip_param_bad(&mut self, lim: usize) -> R<()> {
        let (mut d, mut bd) = (1u32, 0u32);
        while self.pos < lim && d > 0 {
            self.cp(self.pos)?;
            match self.peek().unwrap_or(0) {
                b'}' => { self.bump(); d -= 1; if bd > 0 { self.d_pop(); bd -= 1; } }
                b'{' => { self.d_push()?; bd += 1; d += 1; self.bump(); }
                b'\\' => { self.bump(); if self.pos < lim { self.bump(); } }
                b'\'' => { self.bump(); while self.pos < lim { self.cp(self.pos)?; if self.bump() == Some(b'\'') { break; } } }
                b'"' => { let q0 = self.pos; self.pos = skip_q(self.src, q0 + 1, lim, b'"'); self.charge((self.pos.saturating_sub(q0) as u64).div_ceil(32))?; self.next_cp = self.next_cp.max(self.pos); }
                _ => self.bump_u(),
            }
        }
        while bd > 0 { self.d_pop(); bd -= 1; }
        if d != 0 { return Err(E_LEX); }
        Ok(())
    }
    fn scan_param(&mut self, dq: bool, st: &mut Fold, lim: usize) -> R<()> {
        self.d_push()?;
        let mut bang_d = 0u32;
        let r = self.scan_param_inner(dq, st, lim, &mut bang_d);
        while bang_d > 0 { self.d_pop(); bang_d -= 1; }
        self.d_pop();
        r
    }
    fn scan_param_inner(&mut self, dq: bool, st: &mut Fold, lim: usize, bang_d: &mut u32) -> R<()> {
        let (mut has_len, mut has_bang) = (false, false);
        loop {
            let start = self.pos;
            if self.peek() == Some(b'}') { self.bump(); return self.finish_param(dq, st, start, start, false, has_bang); }
            if self.peek() == Some(b'#') {
                self.bump();
                if self.peek() == Some(b'}') { self.bump(); return self.finish_param(dq, st, start, start + 1, false, has_bang); }
                has_len = true; break;
            }
            if self.peek() == Some(b'!') {
                self.bump();
                if self.peek() == Some(b'}') { self.bump(); return self.finish_param(dq, st, start, start + 1, false, has_bang); }
                let rstart = self.pos;
                if self.peek().is_some_and(ident_start) {
                    let mut i = rstart + 1;
                    while i < lim && self.src.get(i).is_some_and(|&b| is_idb(b)) { i += 1; }
                    let tail = sl(self.src, i, lim);
                    let is_keys = matches!(tail, [b'[', b'@' | b'*', b']', b'}', ..]);
                    let is_pfx = matches!(tail, [b'@' | b'*', b'}', ..]);
                    if is_keys || is_pfx {
                        let end = i + if is_keys { 3 } else { 1 };
                        self.charge((end.saturating_sub(rstart) as u64).div_ceil(32))?;
                        self.pos = end + 1; self.next_cp = self.next_cp.max(self.pos);
                        return self.finish_param(dq, st, rstart, end, false, true);
                    }
                }
                self.cp(self.pos)?; self.d_push()?; *bang_d += 1; has_bang = true; continue;
            }
            break;
        }
        let start = self.pos;
        let (ne, multi) = self.scan_param_name_at(lim)?;
        let brk_opq = sl(self.src, start, ne).contains(&b'[');
        if ne == start || multi { self.skip_param_bad(lim)?; return self.finish_param(dq, st, start, ne, true, true); }
        let b = self.peek().unwrap_or(0);
        if b == b'}' { self.bump(); return self.finish_param(dq, st, start, ne, brk_opq, has_len || has_bang); }
        if has_len {
            if b == b':' { self.skip_param_bad(lim)?; return self.finish_param(dq, st, start, ne, true, true); }
            return Err(E_SYN);
        }
        if b == b'!' { return Err(E_SYN); }
        let (mut is_word_op, mut is_repl) = (false, false);
        match b {
            b':' if self.peek_at(1).is_some_and(|c| b"-=+?".contains(&c)) => { self.bump(); self.bump(); is_word_op = true; }
            b'-' | b'=' | b'+' | b'?' => { self.bump(); is_word_op = true; }
            b'#' | b'%' | b'^' | b',' | b'~' => { self.bump(); if self.peek() == Some(b) { self.bump(); } is_word_op = true; }
            b':' => { self.bump(); }
            b'/' => { self.bump(); if self.peek().is_some_and(|c| b"/#%".contains(&c)) { self.bump(); } is_word_op = true; is_repl = true; }
            b'@' if self.peek_at(1).is_some_and(|c| b"QEAaKkUuLP".contains(&c)) && self.peek_at(2) == Some(b'}') => {
                let op = self.peek_at(1).unwrap_or(0);
                self.bump(); self.bump(); self.bump();
                return self.finish_param(dq, st, start, ne, brk_opq || op == b'P', true);
            }
            _ => { self.skip_param_bad(lim)?; return self.finish_param(dq, st, start, ne, true, true); }
        }
        let saved_opq = core::mem::take(&mut self.word_opq);
        let (mut word_s, mut brk_d, mut d, mut opq_p, mut can_rb) = (self.pos, 0u32, 1u32, 0usize, true);
        let mut brk = BrkCache::new(self.budget);
        while self.pos < lim && d > 0 {
            self.cp(self.pos)?;
            match self.peek().unwrap_or(0) {
                b'}' => { self.bump(); d -= 1; if d > 0 { self.d_pop(); } } b'{' => { self.d_push()?; d += 1; self.bump(); } b'\\' => { self.bump(); if self.pos < lim { self.bump(); } }
                b'/' if d == 1 && is_repl && brk_d == 0 => {
                    if core::mem::take(&mut self.word_opq) { self.opaque_site(Span::new(word_s, self.pos))?; }
                    self.bump(); word_s = self.pos; is_repl = false;
                }
                b']' => { brk_d = brk_d.saturating_sub(1); self.bump(); }
                b'\'' => { self.bump(); while self.pos < lim { self.cp(self.pos)?; if self.bump() == Some(b'\'') { break; } } }
                b'"' => { self.bump(); self.scan_dq(st, lim, true)?; } b'$' | b'`' if self.scan_dollar(dq, st, lim)? => {}
                b'[' => {
                    brk_d += 1;
                    if !self.word_opq && can_rb {
                        if self.pos >= brk.te { brk.reset(self.src, self.pos, self.pos, lim, 0); }
                        if let Some(end) = brk.close(self)? {
                            if opq_p < self.pos { opq_p = self.pos; }
                            while opq_p <= end && !b"$`<>".contains(&self.src.get(opq_p).copied().unwrap_or(0)) { opq_p += 1; }
                            if opq_p <= end { self.word_opq = true; }
                        } else { can_rb = false; }
                    }
                    self.bump();
                }
                _ => self.bump_u(),
            }
        }
        while d > 1 { self.d_pop(); d -= 1; }
        if d != 0 { return Err(E_LEX); }
        let we = self.pos.saturating_sub(1);
        if is_word_op {
            if core::mem::take(&mut self.word_opq) { self.opaque_site(Span::new(word_s, we))?; }
            self.word_opq = saved_opq;
        } else {
            self.word_opq |= saved_opq;
        }
        self.finish_param(dq, st, start, ne, brk_opq, true)
    }
    fn finish_param(&mut self, dq: bool, st: &mut Fold, start: usize, ne: usize, brk: bool, has_op: bool) -> R<()> {
        let simple = identifier(sl(self.src, start, ne));
        self.charge((ne.saturating_sub(start) as u64).div_ceil(32))?;
        if brk { self.word_opq = true; }
        st.dyn_ = true;
        if !(dq && !has_op && simple) { st.pilot = false; self.report.pilot = false; }
        Ok(())
    }
    fn scan_var(&mut self) -> R<(usize, usize)> {
        self.bump();
        let ns = self.pos;
        if ident_start(self.peek().unwrap_or(0)) { while self.peek().is_some_and(is_idb) { self.cp(self.pos)?; self.bump(); } } else { self.bump(); }
        Ok((ns, self.pos))
    }
    fn scan_dq(&mut self, st: &mut Fold, lim: usize, strict: bool) -> R<()> {
        self.d_push()?; let r = self.scan_dq_inner(st, lim, strict); self.d_pop(); r
    }
    fn scan_dq_inner(&mut self, st: &mut Fold, lim: usize, strict: bool) -> R<()> {
        let mut closed = false;
        while self.pos < lim {
            match self.peek().unwrap_or(0) {
                b'"' => { self.bump(); closed = true; break; }
                b'\\' => { self.bump(); match self.peek() { Some(b'\n') => { self.bump(); } Some(c) if matches!(c, b'$' | b'`' | b'"' | b'\\') => { let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, st, self.src, s, self.pos); } _ => fpush_bytes(&mut self.fbuf, st, b"\\") } self.cp(self.pos)?; }
                b'$' | b'`' if self.scan_dollar(true, st, lim)? => {}
                b'$' if self.peek_at(1).is_some_and(is_var_start) => {
                    let (ns, ne) = self.scan_var()?;
                    let simple = identifier(sl(self.src, ns, ne)); self.charge((ne.saturating_sub(ns) as u64).div_ceil(32))?; st.dyn_ = true; st.pilot &= simple;
                }
                _ => { let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, st, self.src, s, self.pos); self.cp(self.pos)?; }
            }
        }
        if strict && !closed { return Err(E_LEX); } Ok(())
    }
    fn scan_ansic(&mut self, st: &mut Fold, lim: usize) -> R<()> {
        st.pilot = false; self.report.pilot = false; self.sbuf.clear();
        let (mut run, mut closed, mut end, mut esc) = (AnsiRun::default(), false, self.pos, false);
        while end < lim { let c = *self.src.get(end).unwrap_or(&0); if esc { esc = false; } else if c == b'\\' { esc = true; } else if c == b'\'' { break; } end += 1; }
        while self.pos < end { let used = decode_ansic_step(sl(self.src, self.pos, end.min(self.pos + 6)), &mut run, &mut self.sbuf)?; if used == 0 { break; } for _ in 0..used { self.bump(); } self.cp(self.pos)?; }
        if self.peek() == Some(b'\'') { self.bump(); closed = true; } run.flush(&mut self.sbuf)?;
        if !closed { return Err(E_LEX); }
        if core::str::from_utf8(self.sbuf.as_slice()).is_err() { st.opaque = true; } fpush_bytes(&mut self.fbuf, st, self.sbuf.as_slice()); Ok(())
    }
    fn scan_extglob(&mut self, lim: usize, unm: &mut KVec<u32>, esc: bool) -> R<(usize, Option<usize>)> {
        let (sv, mut d, mut err) = (self.pos, 1u32, None);
        self.d_push()?; if !esc { self.bump(); } self.bump();
        while self.pos < lim && d > 0 {
            if let Err(e) = self.cp(self.pos) { err = Some(e); break; }
            match self.peek().unwrap_or(0) {
                b'\\' => { self.bump(); if self.pos < lim { self.bump(); } }
                b'\'' => { self.bump(); let mut ok = false; while self.pos < lim { if let Err(e) = self.cp(self.pos) { err = Some(e); break; } if self.bump() == Some(b'\'') { ok = true; break; } } if err.is_none() && !ok { err = Some(E_LEX); } if err.is_some() { break; } }
                b'"' => {
                    self.bump();
                    let sv_r = (self.report.opaque, self.report.pilot, self.word_opq, self.report.sites.len(), self.fns.len(), self.argv_hit);
                    let r = self.scan_dq(&mut Fold { len: 0, dyn_: true, pilot: false, opaque: false }, lim, true);
                    (self.report.opaque, self.report.pilot, self.word_opq, self.argv_hit) = (sv_r.0, sv_r.1, sv_r.2, sv_r.5);
                    self.report.sites.truncate(sv_r.3); self.fns.truncate(sv_r.4);
                    if let Err(e) = r { err = Some(e); break; }
                }
                b'(' => { if let Err(e) = self.d_push() { err = Some(e); break; } d += 1; self.bump(); }
                b')' => { self.bump(); d -= 1; self.d_pop(); }
                _ => self.bump_u(),
            }
        }
        while d > 0 { self.d_pop(); d -= 1; }
        if let Some(e) = err { return Err(e); }
        let lex_end = self.pos;
        if esc { return Ok((lex_end, None)); }
        let (me, bad) = self.match_ext_paren(sv + 1, lex_end, unm)?;
        if me.is_some() && bad { self.word_opq = true; }
        Ok((lex_end, me))
    }
    fn match_ext_paren(&mut self, open: usize, end: usize, unm: &mut KVec<u32>) -> R<(Option<usize>, bool)> {
        let (mut i, mut bad, base) = (open + 1, false, unm.len());
        unm.try_push(open as u32)?;
        while i < end {
            let b = self.src.get(i).copied().unwrap_or(0);
            match b {
                b'\\' => i += if i + 1 < end { 2 } else { 1 },
                b'(' => { unm.try_push(i as u32)?; i += 1; }
                b')' => { unm.pop(); if unm.len() == base { return Ok((Some(i), bad)); } i += 1; }
                _ => { bad |= matches!(b, b'$' | b'`' | b'<' | b'>'); i += 1; }
            }
        }
        Ok((None, bad))
    }
    fn scan_regex(&mut self, lim: usize) -> R<Span> {
        let (start, mut pd, mut sub_end, mut can_rb, mut st) = (self.pos, 0u32, 0usize, true, Fold { len: 0, dyn_: true, pilot: false, opaque: false });
        let mut brk = BrkCache::new(self.budget);
        while self.pos < lim {
            let Some(b) = self.peek() else { break };
            if pd == 0 && self.pos >= sub_end && (is_ws(b) || b == b'\n' || b == b')' || (b == b']' && self.peek_at(1) == Some(b']')) || matches!((b, self.peek_at(1)), (b'&', Some(b'&')) | (b'|', Some(b'|')))) { break; }
            self.cp(self.pos)?;
            match b {
                b'(' => { pd += 1; self.bump(); } b')' if pd > 0 => { pd -= 1; self.bump(); }
                b'[' if pd == 0 && self.pos >= sub_end => {
                    if identifier(sl(self.src, start, self.pos)) { if let Some(e) = sub_assign_end(self.src, self.pos, lim) { if has_opq(sl(self.src, self.pos, e)) { self.opaque_site(Span::new(start, e))?; } sub_end = e; } }
                    if !can_rb { self.bump(); continue; }
                    if self.pos >= brk.te || sub_end > brk.te { brk.reset(self.src, start, self.pos, lim, sub_end); }
                    if let Some(end) = brk.close(self)? {
                        if has_opq(sl(self.src, self.pos, end + 1)) { self.opaque_site(Span::new(start, brk.te))?; }
                        let target = brk.te.min(end + 1);
                        while self.pos < target { self.cp(self.pos)?; self.bump_u(); }
                    } else { can_rb = false; self.bump(); }
                }
                b'\'' => { self.bump(); let mut ok = false; while self.pos < lim { self.cp(self.pos)?; if self.bump() == Some(b'\'') { ok = true; break; } } if !ok { return Err(E_LEX); } }
                b'"' => { self.bump(); self.scan_dq(&mut st, lim, true)?; } b'\\' => { self.bump(); if self.pos < lim { self.bump_u(); } }
                b'$' | b'`' if self.scan_dollar(false, &mut st, lim)? => {} _ => self.bump_u(),
            }
        }
        if self.pos == start { return Err(E_SYN); } Ok(Span::new(start, self.pos))
    }
    fn scan_arr_adj(&mut self, lim: usize) -> R<Option<usize>> {
        let (sv_pos, sv_depth, mut stk, mut tail) = (self.pos, self.depth, KVec::<u8>::new_in(self.budget), false);
        let r = (|| -> R<Option<usize>> {
            self.d_push()?; stk.try_push(b')')?; self.bump();
            while self.pos < lim {
                let b = self.peek().unwrap_or(0); self.cp(self.pos)?;
                let top = stk.last().copied().unwrap_or(0);
                if top == b'"' {
                    match b {
                        b'"' => { self.bump(); stk.pop(); self.d_pop(); }
                        b'\\' => { self.bump(); if self.pos < lim { self.bump(); } }
                        b'`' => { self.bump(); while self.pos < lim { self.cp(self.pos)?; match self.bump() { Some(b'\\') if self.pos < lim => { self.bump(); } Some(b'`') => break, _ => {} } } }
                        b'$' if self.peek_at(1) == Some(b'(') && self.peek_at(2) == Some(b'(') => { self.d_push()?; stk.try_push(b'A')?; self.bump(); self.bump(); self.bump(); }
                        b'$' if matches!(self.peek_at(1), Some(b'(' | b'{')) => { self.d_push()?; stk.try_push(if self.peek_at(1) == Some(b'(') { b')' } else { b'}' })?; self.bump(); self.bump(); }
                        _ => { self.bump(); }
                    }
                    continue;
                }
                if top == 0 && is_delim(b) {
                    if b == b'(' && self.pos > 0 && self.src.get(self.pos - 1).is_some_and(|&c| is_ext(c)) { self.d_push()?; stk.try_push(b'e')?; self.bump(); continue; }
                    break;
                }
                match b {
                    b'\\' => { self.bump(); if self.pos < lim { self.bump(); } }
                    b'\'' => { self.bump(); let mut ok = false; while self.pos < lim { self.cp(self.pos)?; if self.bump() == Some(b'\'') { ok = true; break; } } if !ok { return Err(E_LEX); } }
                    b'"' => { self.d_push()?; stk.try_push(b'"')?; self.bump(); }
                    b'`' => { self.bump(); let mut ok = false; while self.pos < lim { self.cp(self.pos)?; match self.bump() { Some(b'\\') if self.pos < lim => { self.bump(); } Some(b'`') => { ok = true; break; } _ => {} } } if !ok { return Err(E_LEX); } }
                    b'$' if self.peek_at(1) == Some(b'(') && self.peek_at(2) == Some(b'(') => { self.d_push()?; stk.try_push(b'A')?; self.bump(); self.bump(); self.bump(); }
                    b'$' if self.peek_at(1) == Some(b'{') && self.peek_at(2) == Some(b'{') => { self.d_push()?; stk.try_push(b'}')?; self.bump(); self.bump(); }
                    b'$' if matches!(self.peek_at(1), Some(b'(' | b'{')) => { self.d_push()?; stk.try_push(if self.peek_at(1) == Some(b'(') { b')' } else { b'}' })?; self.bump(); self.bump(); }
                    b'(' if matches!(top, b'A' | b'a') => { self.d_push()?; stk.try_push(b'a')?; self.bump(); }
                    b')' if matches!(top, b'a' | b'e') => { self.bump(); stk.pop(); self.d_pop(); }
                    b')' if top == b'A' && self.pos + 1 < lim && self.peek_at(1) == Some(b')') => { self.bump(); self.bump(); stk.pop(); self.d_pop(); }
                    b'{' if top == b'}' => { self.d_push()?; stk.try_push(b'}')?; self.bump(); }
                    b'}' if top == b'}' => { self.bump(); stk.pop(); self.d_pop(); }
                    b'(' if top == b')' => { self.d_push()?; stk.try_push(b')')?; self.bump(); }
                    b')' if top == b')' => {
                        self.bump(); stk.pop(); self.d_pop();
                        if stk.is_empty() && !tail { if self.peek().is_none_or(is_delim) { return Ok(None); } tail = true; }
                    }
                    _ => { self.bump(); }
                }
            }
            if !tail { return Ok(None); }
            if stk.iter().any(|&c| c != b'e') { return Err(E_LEX); }
            Ok(Some(self.pos))
        })();
        self.pos = sv_pos; self.depth = sv_depth;
        r
    }
    fn scan_arr_elems(&mut self, end: usize) -> R<()> {
        while self.pos < end {
            while self.pos < end && self.peek().is_some_and(|c| is_ws(c) || c == b'\n') { self.cp(self.pos)?; self.bump(); }
            if self.pos >= end { break; }
            if self.peek() == Some(b'#') { while self.pos < end && self.peek() != Some(b'\n') { self.cp(self.pos)?; self.bump(); } continue; }
            self.scan_word_from(end, 0, true)?;
        }
        Ok(())
    }
    fn scan_word(&mut self, lim: usize) -> R<(Span, Option<KBytes>, bool, bool, bool)> { self.scan_word_from(lim, 0, false) }
    fn scan_word_from(&mut self, lim: usize, mut arr_d: u32, arr_elem: bool) -> R<(Span, Option<KBytes>, bool, bool, bool)> {
        let (start, mut quoted, mut sub_end, mut can_rb, mut ext_end) = (self.pos, false, 0usize, true, 0usize);
        let (mut brace_s, mut brace_e, mut brace_bits, mut ext_unm) = (0usize, 0usize, KVec::<u8>::new_in(self.budget), KVec::<u32>::new_in(self.budget));
        let mut st = Fold { len: 0, dyn_: arr_d > 0, pilot: arr_d == 0, opaque: false };
        self.word_opq = false;
        while self.pos < lim {
            let Some(b) = self.peek() else { break };
            if self.pos >= ext_end && arr_d == 0 && self.pos >= sub_end && (if arr_elem { is_ws(b) || b == b'\n' } else { is_delim(b) }) { break; }
            self.cp(self.pos)?;
            if self.pos >= ext_end && arr_d == 0 && !quoted && self.cmd.has_word && !self.in_cond && b == b'=' && self.peek_at(1) == Some(b'(') && !sl(self.src, start, self.pos).contains(&b'=') && is_assign(sl(self.src, start, self.pos + 1)).is_some() {
                fpush_bytes(&mut self.fbuf, &mut st, b"=("); self.bump(); self.bump(); arr_d = 1; continue;
            }
            let in_ext = self.pos < ext_end;
            match b {
                b'\'' => { quoted = true; self.bump(); let (s, mut ok) = (self.pos, false); while self.pos < lim { if self.peek() == Some(b'\'') { self.bump(); ok = true; break; } self.bump_u(); self.cp(self.pos)?; } if !ok && !in_ext { return Err(E_LEX); } fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos - usize::from(ok)); }
                b'"' => { quoted = true; self.bump(); self.scan_dq(&mut st, lim, !in_ext)?; }
                b'\\' => { self.bump(); match self.peek() { Some(b'\n') => { self.bump(); } Some(c) => { quoted = true; let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos); if !in_ext && is_ext(c) && self.peek() == Some(b'(') { let sv = self.pos; let (le, _) = self.scan_extglob(lim, &mut ext_unm, true)?; ext_end = le; self.pos = sv; } } None => fpush_bytes(&mut self.fbuf, &mut st, b"\\") } }
                b'$' if self.peek_at(1) == Some(b'\'') => { quoted = true; self.bump(); self.bump(); self.scan_ansic(&mut st, lim)?; }
                b'$' if self.peek_at(1) == Some(b'"') => { quoted = true; st.pilot = false; self.report.pilot = false; self.bump(); self.bump(); self.scan_dq(&mut st, lim, !in_ext)?; }
                b'$' | b'`' if self.scan_dollar(false, &mut st, lim)? => {}
                b'$' if self.peek_at(1).is_some_and(is_var_start) => { st.dyn_ = true; st.pilot = false; self.scan_var()?; }
                b'(' if arr_d > 0 => { arr_d += 1; fpush_bytes(&mut self.fbuf, &mut st, b"("); self.bump(); }
                b')' if arr_d > 0 => { arr_d -= 1; fpush_bytes(&mut self.fbuf, &mut st, b")"); self.bump(); }
                b'!' if self.pos == start && self.peek_at(1) == Some(b'(') && (!self.in_cond || self.cond_st != 5) => { fpush_bytes(&mut self.fbuf, &mut st, b"!"); self.bump(); break; }
                c if is_ext(c) && self.peek_at(1) == Some(b'(') && (c != b'!' || self.pos > start || (self.in_cond && self.cond_st == 5)) => {
                    let (sv, me) = (self.pos, if !in_ext {
                        let (le, m) = self.scan_extglob(lim, &mut ext_unm, false)?;
                        if m.is_none_or(|e| e + 1 < le) { ext_end = le; } m
                    } else if ext_unm.binary_search(&((self.pos + 1) as u32)).is_ok() { None }
                    else { let (m, bad) = self.match_ext_paren(self.pos + 1, ext_end, &mut KVec::new_in(self.budget))?; if m.is_some() && bad { self.word_opq = true; } m });
                    if let Some(end) = me { st.dyn_ = true; st.pilot = false; self.pos = end + 1; }
                    else { self.pos = sv + 1; if matches!(c, b'*' | b'?') { st.dyn_ = true; st.pilot = false; } else { fpush_bytes(&mut self.fbuf, &mut st, &[c]); } }
                }
                b'=' if !in_ext && !quoted && self.peek_at(1) == Some(b'(') && is_assign(sl(self.src, start, self.pos + 1)).is_some() && (self.expect_redir.is_some() || self.in_cond || self.arr_d > 0 || self.frames.last().is_some_and(|f| (f.kind == F_LOOP && f.phase == 2) || f.kind == F_CASE)) => {
                    let s = self.pos; self.pos = skip_bal(self.src, s + 2, lim, b'(', b')', true);
                    self.charge((self.pos.saturating_sub(s) as u64).div_ceil(32))?; self.next_cp = self.next_cp.max(self.pos);
                    fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos);
                }
                b'{' if !st.dyn_ || st.pilot => {
                    if self.pos >= brace_e {
                        brace_s = self.pos;
                        let (e, bits) = scan_brace_bits(self.src, self.pos, if in_ext { ext_end } else { lim }, in_ext, self.budget)?;
                        brace_e = e; brace_bits = bits;
                    }
                    let rel = self.pos - brace_s;
                    if brace_bits.get(rel / 8).is_some_and(|&m| m & (1 << (rel & 7)) != 0) {
                        st.dyn_ = true; st.pilot = false; self.bump();
                    } else {
                        let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos);
                    }
                }
                b'[' if can_rb => {
                    if !quoted && self.pos >= sub_end && identifier(sl(self.src, start, self.pos)) { if let Some(e) = sub_assign_end(self.src, self.pos, lim) { sub_end = e; } }
                    let te = scan_tok_end(self.src, start, self.pos, if in_ext { ext_end } else { lim }, sub_end, in_ext);
                    if let Some(rel) = find_glob_bracket(sl(self.src, self.pos, te)) {
                        let gs = sl(self.src, self.pos, self.pos + rel + 1);
                        if !self.expect_redir.is_some_and(|(m, _)| m == 4 || m == 5) && has_opq(gs) { self.word_opq = true; }
                        let (mut q, mut esc) = (0u8, false);
                        for &c in gs { if esc { esc = false; } else if q == b'\'' { if c == b'\'' { q = 0; } } else if c == b'\\' { esc = true; } else if q == b'"' { if c == b'"' { q = 0; } } else if c == b'\'' || c == b'"' { q = c; } }
                        let target = if q != 0 { if !sl(self.src, self.pos + rel + 1, te).contains(&q) { return Err(E_LEX); } te } else { self.pos + rel + 1 };
                        while self.pos < target { self.cp(self.pos)?; self.bump_u(); }
                        st.dyn_ = true; st.pilot = false;
                    } else { can_rb = false; let s = self.pos; self.bump(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos); }
                }
                b'*' | b'?' => { st.dyn_ = true; st.pilot = false; self.bump(); }
                b'~' if self.pos == start => { st.dyn_ = true; st.pilot = false; self.bump(); }
                _ => { let s = self.pos; self.bump_u(); fpush_src(&mut self.fbuf, &mut st, self.src, s, self.pos); }
            }
        }
        if arr_d > 0 { return Err(E_LEX); }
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
    fn run_op(&mut self, b: u8, lim: usize) -> R<bool> {
        if self.expect_redir.is_some() && is_delim(b) && !(matches!(b, b'<' | b'>') && self.peek_at(1) == Some(b'(')) { return Err(E_SYN); }
        if is_delim(b) && !matches!(b, b'\n' | b';') && self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL) && matches!(f.phase, 1 | 3 | 6)) { return Err(E_SYN); }
        match b {
            b'\n' => { let end = self.pos; self.bump(); self.flush_cmd()?; let had_hd = !self.hds.is_empty(); if had_hd { self.heredocs()?; } self.flush_pending_opaque(end)?; self.close_coproc(end)?; if let Some(f) = self.frames.last_mut().filter(|f| matches!(f.kind, F_LOOP | F_SEL) && f.phase == 2) { f.phase = 3; } (self.pipe_len, self.stmt_cmd, self.pipe_pre, self.no_kw) = (0, false, 0, had_hd); Ok(true) }
            b';' => {
                if self.in_cond { self.cond_st = if self.cond_st == 1 || self.cond_st >= 4 { self.cond_un = false; self.cond_bin = false; 3 } else if self.cond_st == 0 { 2 } else { return Err(E_SYN); }; self.bump(); return Ok(true); }
                let end = self.pos; self.bump(); let dbl = matches!(self.peek(), Some(b';' | b'&'));
                if dbl { self.bump(); if self.peek() == Some(b'&') { self.bump(); } }
                if !dbl && !self.stmt_cmd && self.after_op == 0 && !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir && !self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL) && matches!(f.phase, 1 | 2 | 6)) { return Err(E_SYN); }
                self.close_coproc(end)?;
                if dbl { if !self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 4) { return Err(E_SYN); } self.end_pipe(); self.flush_cmd()?; self.flush_pending_opaque(end)?; if let Some(f) = self.frames.last_mut() { f.phase = 2; } }
                else {
                    self.end_pipe(); self.flush_cmd()?;
                    if !self.hds.is_empty() { let mut i = self.pos; while i < lim && is_ws(self.src.get(i).copied().unwrap_or(0)) { i += 1; } let r = sl(self.src, i, lim); let w = r.get(..r.iter().position(|&c| is_delim(c)).unwrap_or(r.len())).unwrap_or(b""); if !w.is_empty() && !w.starts_with(b"#") && !in_tab(KW_SEMI_OK, w) { return Err(E_SYN); } }
                    if let Some(f) = self.frames.last_mut().filter(|f| matches!(f.kind, F_LOOP | F_SEL) && matches!(f.phase, 1 | 2)) { f.phase = 3; } self.flush_pending_opaque(end)?;
                }
                (self.pipe_len, self.stmt_cmd, self.pipe_pre, self.no_kw) = (0, false, 0, false); Ok(true)
            }
            b'&' | b'|' => {
                let n = self.peek_at(1);
                if !self.in_cond && b == b'&' && n == Some(b'>') { self.mark_if(); self.bump(); self.bump(); if self.peek() == Some(b'>') { self.bump(); } self.copr_body(); let fd = self.redir_fd.take().unwrap_or(1); self.expect_redir = Some((6, fd)); return Ok(true); }
                if self.in_cond && !matches!((b, n), (b'&', Some(b'&')) | (b'|', Some(b'|'))) { self.cond_st = if self.cond_st == 1 || self.cond_st >= 4 { self.cond_un = false; self.cond_bin = false; 3 } else if self.cond_st == 0 { 2 } else { return Err(E_SYN); }; self.bump(); return Ok(true); }
                if b == b'|' && n != Some(b'|') {
                    if self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 3) { self.bump(); return Ok(true); }
                    if self.pipe_pre != 0 || self.after_op != 0 || (!self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir && !self.stmt_cmd) { return Err(E_SYN); }
                    self.close_coproc(self.pos)?; self.bump(); if n == Some(b'&') { self.bump(); self.report.pilot = false; }
                    self.flush_cmd()?; self.stmt_cmd = false; self.after_op = 1; self.pipe_pre = 0; self.no_kw = false; self.pipe_len += 1; if self.pipe_len >= 2 { self.report.pilot = false; }
                } else {
                    let is_list = matches!((b, n), (b'&', Some(b'&')) | (b'|', Some(b'|')));
                    let ok_empty = if is_list { self.after_op == 1 } else { self.after_op == 1 || self.after_op == 2 };
                    if !self.in_cond && !ok_empty && !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir && !self.stmt_cmd { return Err(E_SYN); }
                    let end = self.pos; self.bump(); if is_list { self.bump(); }
                    if self.in_cond { if self.cond_st == 0 || self.cond_un || self.cond_bin { return Err(E_SYN); } (self.cond_st, self.cond_un, self.cond_bin) = (0, false, false); return Ok(true); }
                    self.close_coproc(end)?; self.report.pilot = false; self.end_pipe(); self.flush_cmd()?; self.after_op = if is_list { 2 } else { 3 }; self.stmt_cmd = false; self.pipe_len = 0; self.pipe_pre = 0; self.no_kw = false;
                }
                Ok(true)
            }
            b'(' if self.in_cond && self.cond_st == 6 => { self.scan_regex(lim)?; self.cond_bin = false; self.cond_st = 3; Ok(true) }
            b'(' if !self.in_cond => {
                let copr_bare = !self.cmd.has_word && !self.cmd.has_assign && !self.cmd.has_redir
                    && self.frames.last().is_some_and(|f| f.kind == F_COPR && f.phase == 0 && !f.has_name);
                let in_case_pat = self.frames.last().is_some_and(|f| f.kind == F_CASE && matches!(f.phase, 2 | 3));
                let cfor = self.frames.last().is_some_and(|f| f.kind == F_LOOP && f.phase == 0);
                if !copr_bare && !in_case_pat && self.peek_at(1) == Some(b'(') && self.arr_d == 0 && (cfor || (!self.no_kw && self.is_arith_dparen(lim))) {
                    if self.cmd.has_word && self.cmd.argc == 0 && self.cmd.name.as_deref() == Some(b"time") { self.flush_cmd()?; } else if !cfor && (self.cmd.has_word || self.cmd.has_assign || self.cmd.has_redir) { return Err(E_SYN); }
                    self.mark_if(); self.bump(); self.bump(); self.report.pilot = false; self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 0; self.no_kw = true; self.scan_arith(lim, false, cfor)?;
                    self.pop_fn();
                    if let Some(f) = self.frames.last_mut() { if f.kind == F_COPR { f.phase = 2; } if cfor { f.phase = 6; } } return Ok(true);
                }
                if self.arr_d > 0 { self.d_push()?; self.arr_d += 1; self.bump(); return Ok(true); }
                if self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 2) { self.bump(); if let Some(f) = self.frames.last_mut() { f.phase = 3; } return Ok(true); }
                if self.frames.last().is_some_and(|f| f.kind == F_CASE && f.phase == 3) { return Err(E_SYN); }
                if self.frames.last().is_some_and(|f| f.kind == F_FUNC && f.phase == 0) { if self.peek_at(1) == Some(b')') { self.bump(); self.bump(); if self.frames.last().is_some_and(|f| f.has_name) { self.frames.pop(); self.d_pop(); } self.no_kw = false; return Ok(true); } return Err(E_SYN); }
                if self.cmd.has_word || self.cmd.has_assign || self.cmd.has_redir { return Err(E_SYN); }
                let s = self.pos; self.mark_if(); self.bump(); self.report.pilot = false; self.stmt_cmd = false; self.after_op = 0; self.pipe_pre = 0; self.no_kw = false; self.d_push()?;
                if let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_COPR && f.phase < 2) { f.phase = 1; } self.frames.try_push(Frame { kind: F_SUB, start: s, phase: 0, has_name: false })?; Ok(true)
            }
            b')' if !self.in_cond => {
                if self.arr_d > 0 { self.arr_d -= 1; self.d_pop(); self.bump(); if self.arr_d == 0 { if let Some(s) = self.arr_opq.take() { self.opaque_site(Span::new(s, self.pos))?; } } return Ok(true); }
                if self.frames.last().is_some_and(|f| f.kind == F_CASE && matches!(f.phase, 2 | 3)) { self.bump(); if let Some(f) = self.frames.last_mut() { f.phase = 4; } self.no_kw = false; return Ok(true); }
                self.close_f(self.pos)?;
                if self.frames.last().is_some_and(|f| f.kind == F_SUB) { self.frames.pop(); self.d_pop(); self.bump(); self.stmt_cmd = true; self.no_kw = false; self.pop_fn(); self.copr_body(); return Ok(true); }
                if self.frames.is_empty() { let s = self.pos; self.bump(); self.stmt_cmd = false; self.no_kw = false; self.opaque_site(Span::new(s, self.pos))?; return Ok(true); }
                Err(E_SYN)
            }
            b'(' if self.in_cond && self.cond_st == 0 => { self.d_push()?; self.cond_grp += 1; self.bump(); Ok(true) }
            b'(' if self.in_cond && self.cond_st == 1 => { self.cond_un = false; self.cond_st = 3; self.bump(); Ok(true) }
            b')' if self.in_cond && self.cond_grp > 0 && self.cond_st != 0 && !self.cond_un && !self.cond_bin => { self.cond_grp -= 1; self.cond_st = 3; self.d_pop(); self.bump(); Ok(true) }
            b'<' | b'>' if self.in_cond && self.cond_st == 0 => { self.cond_st = 2; self.bump(); Ok(true) }
            b'<' | b'>' if self.in_cond && self.cond_st == 1 => {
                let mut i = self.pos + 1; while i < lim && is_ws(self.src.get(i).copied().unwrap_or(0)) { i += 1; }
                let (c, c2) = (self.src.get(i).copied(), self.src.get(i + 1).copied());
                if i >= lim || matches!(c, Some(b'\n' | b')')) || matches!((c, c2), (Some(b']'), Some(b']')) | (Some(b'&'), Some(b'&')) | (Some(b'|'), Some(b'|'))) { return Err(E_SYN); }
                self.cond_un = false; self.cond_bin = true; self.cond_st = 4; self.bump(); Ok(true)
            }
            b'<' | b'>' if self.in_cond && (self.cond_st == 2 || self.cond_st >= 4) => { if self.cond_st == 2 { self.cond_bin = true; self.cond_st = 4; } else { self.cond_bin = false; self.cond_st = 3; } self.bump(); Ok(true) }
            b'(' | b')' | b'<' | b'>' if self.in_cond => Err(E_SYN),
            b'<' | b'>' if !self.in_cond => {
                if self.frames.last().is_some_and(|f| (f.kind == F_LOOP && f.phase == 2) || (f.kind == F_CASE && matches!(f.phase, 0 | 1))) { return Err(E_SYN); }
                self.mark_if();
                if self.peek_at(1) == Some(b'(') {
                    if let Some((m, _)) = self.expect_redir.take() {
                        self.cmd.has_redir = true; self.cmd.redirs += 1; self.cmd.redir_ok = false; self.after_op = 0; self.pipe_pre = 0; self.report.pilot = false; let s = self.pos; self.bump(); self.bump();
                        if m == 4 || m == 5 { self.pos = skip_bal(self.src, s + 2, lim, b'(', b')', false); self.charge((self.pos.saturating_sub(s) as u64).div_ceil(32))?; self.next_cp = self.next_cp.max(self.pos); self.hds.try_push(Hd { delim: crate::util::bytes_in(sl(self.src, s, self.pos), self.budget)?, strip: m == 5, quoted: false })?; } else { self.scan_subst(b')', lim)?; }
                    } else {
                        self.copr_body(); self.report.pilot = false; self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 0;
                        let s = self.pos; let adj = s > 0 && !is_ws(self.src.get(s - 1).copied().unwrap_or(b' ')); self.bump(); self.bump(); self.scan_subst(b')', lim)?;
                        if !self.cmd.has_word { self.cmd.has_word = true; self.cmd.span = Span::new(s, self.pos); self.cmd.dyn_ = true; self.cmd.indet = true; self.cmd.pilot = false; }
                        else if adj && self.cmd.argc == 0 { self.cmd.name = None; self.cmd.dyn_ = true; self.cmd.indet = true; self.cmd.pilot = false; }
                        else if adj && self.cmd.argc > 0 { if let Some(last) = self.cmd.args.last_mut() { *last = None; } self.cmd.dyn_ = true; self.cmd.pilot = false; }
                        else { self.cmd.argc = self.cmd.argc.saturating_add(1); if self.cmd.argc >= ANALYSIS_ARGV { self.argv_hit = true; } else { self.cmd.dyn_ = true; self.cmd.pilot = false; self.cmd.args.try_push(None)?; } }
                    }
                    return Ok(true);
                }
                self.copr_body();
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
    fn run_word(&mut self, lim: usize) -> R<()> {
        if self.in_cond && self.cond_st == 6 { self.scan_regex(lim)?; self.cond_bin = false; self.cond_st = 3; return Ok(()); }
        if self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL) && f.phase == 0) {
            let (ws, mut pd) = (self.pos, 0u32);
            while self.pos < lim {
                self.cp(self.pos)?;
                let b = self.peek().unwrap_or(0);
                if b == b'(' && (pd > 0 || (self.pos > ws && self.src.get(self.pos - 1) == Some(&b'$'))) { pd += 1; }
                else if b == b')' && pd > 0 { pd -= 1; }
                else if pd == 0 && is_delim(b) { break; }
                self.bump_u();
            }
            let raw = sl(self.src, ws, self.pos);
            let next_ws = self.peek().is_none_or(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n'));
            if in_tab(KW_LOOP_BAD, raw) || (raw == b"{" && next_ws) || is_assign(raw).is_some() { return Err(E_SYN); }
            if let Some(f) = self.frames.last_mut() { f.phase = 1; }
            return Ok(());
        }
        let (span, val, pilot, opaque, quoted) = self.scan_word(lim)?;
        let (ws, we) = (span.start as usize, span.end as usize);
        if let Some((mode, fd)) = self.expect_redir.take() {
            self.cmd.has_redir = true; self.cmd.redirs += 1; self.after_op = 0; self.pipe_pre = 0;
            if mode == 4 || mode == 5 { self.hds.try_push(Hd { delim: val.unwrap_or_else(|| KBytes::new_in(self.budget)), strip: mode == 5, quoted })?; self.cmd.redir_ok = false; }
            else { self.report.opaque |= opaque; let sh = match val.as_deref() { Some(p) => self.shallow(p)?, None => false }; self.cmd.redir_ok &= mode == 0 && fd == 1 && !self.redir_fd_var && pilot && sh; self.redir_fd_var = false; }
            if let Some(sp) = self.pending_opaque.as_mut() { sp.end = span.end; } return Ok(());
        }
        if self.arr_d > 0 { return Ok(()); }
        if !quoted && !self.in_cond && (matches!(self.peek(), Some(b'<' | b'>')) || (self.peek() == Some(b'&') && self.peek_at(1) == Some(b'>'))) {
            let raw = sl(self.src, ws, we);
            if self.peek_at(1) != Some(b'(') && !raw.is_empty() && raw.iter().all(u8::is_ascii_digit) { self.redir_fd = Some(match crate::util::parse_u64(raw) { Some(v) if v < u32::MAX as u64 => v as u32, _ => u32::MAX }); return Ok(()); }
            if raw.strip_prefix(b"{").and_then(|s| s.strip_suffix(b"}")).is_some_and(identifier) { self.redir_fd_var = true; return Ok(()); }
        }
        let (src, raw_s, simple_pre, mut coproc_s) = (self.src, sl(self.src, ws, we), self.cmd.has_assign || self.cmd.has_redir, 0u8);
        let raw = match (&val, quoted) { (Some(v), false) if raw_s.contains(&b'\\') => v.as_slice(), _ => raw_s };
        if self.pipe_pre == 2 && !quoted && raw == b"-p" { self.pipe_pre = 3; self.no_kw = false; return Ok(()); }
        let next_ws = self.peek().is_none_or(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n'));
        if let Some(f) = self.frames.last_mut() {
            if f.kind == F_FUNC && f.phase == 0 && !f.has_name { if !quoted && (raw == b"{" || (!raw.is_empty() && raw.iter().all(u8::is_ascii_digit))) { return Err(E_SYN); } self.fns.try_push(span)?; f.has_name = true; self.no_kw = false; return Ok(()); }
            if f.kind == F_FUNC && matches!(f.phase, 0 | 2) && !quoted && raw == b"{" { f.phase = 1; self.stmt_cmd = false; return Ok(()); }
            if f.kind == F_FUNC && f.phase == 0 && !quoted && is_compound_kw(raw) { f.phase = 2; }
            if matches!(f.kind, F_LOOP | F_SEL) && matches!(f.phase, 1 | 3 | 6) {
                if quoted { return Err(E_SYN); }
                match raw { b"in" if f.phase == 1 => { f.phase = 2; return Ok(()); } b"do" => { f.phase = 4; f.has_name = false; self.stmt_cmd = false; self.pipe_pre = 0; return Ok(()); } b"{" if f.phase == 6 => { f.phase = 7; self.stmt_cmd = false; self.pipe_pre = 0; return Ok(()); } _ => return Err(E_SYN) }
            }
            if matches!(f.kind, F_LOOP | F_SEL) && f.phase == 0 { if !quoted && (in_tab(KW_LOOP_BAD, raw) || (raw == b"{" && next_ws) || is_assign(raw).is_some()) { return Err(E_SYN); } f.phase = 1; return Ok(()); }
            if matches!(f.kind, F_LOOP | F_SEL) && f.phase == 2 { return Ok(()); }
            if f.kind == F_COPR && f.phase == 0 && !simple_pre {
                coproc_s = if f.has_name { 2 } else { 1 };
                if !quoted && matches!(raw, b"!" | b"}") { return Err(E_SYN); }
                if !quoted && raw == b"coproc" { f.phase = 2; }
                else if !quoted && !is_compound_kw(raw) && !matches!(raw, b"time" | b"]]") && !f.has_name && is_assign(raw).is_none() {
                    let rest = sl(src, self.pos, lim); let nxt = rest.iter().position(|&c| !is_ws(c)).map(|i| { let r = rest.get(i..).unwrap_or(b""); (r.get(..r.iter().position(|&c| is_delim(c)).unwrap_or(r.len())).unwrap_or(b""), r.first().copied()) });
                    if nxt.is_some_and(|(w, c)| is_compound_kw(w) || c == Some(b'(')) { f.has_name = true; return Ok(()); } f.phase = 2;
                } else if quoted || !is_compound_kw(raw) || (raw == b"[[" && !f.has_name) { f.phase = 2; }
            }
            if f.kind == F_CASE && f.phase == 0 { f.phase = 1; return Ok(()); }
            if f.kind == F_CASE && f.phase == 1 { if !quoted && raw == b"in" { f.phase = 2; return Ok(()); } return Err(E_SYN); }
            if f.kind == F_CASE && f.phase == 2 && !(raw == b"esac" && !quoted) { f.phase = 3; return Ok(()); }
            if f.kind == F_CASE && f.phase == 3 { return Ok(()); }
        }
        if !self.cmd.has_word && !quoted {
            match tab_pos(KW_ALL, raw) {
                Some(0) if !simple_pre && coproc_s != 1 && self.pipe_pre != 4 && !self.no_kw => { self.mark_if(); self.in_cond = true; self.cond_st = 0; self.cond_un = false; self.cond_bin = false; self.cond_grp = 0; self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 0; self.report.pilot = false; self.copr_body(); return Ok(()); }
                Some(1) if self.in_cond => { if self.cond_grp != 0 || self.cond_st == 0 || self.cond_un || self.cond_bin { return Err(E_SYN); } self.in_cond = false; self.no_kw = true; self.pop_fn(); return Ok(()); }
                Some(2) if self.after_op == 1 && !self.in_cond => return Err(E_SYN),
                Some(2) if (!self.in_cond || self.cond_st == 0) && coproc_s == 0 => { if !self.in_cond { self.mark_if(); self.flush_cmd()?; if simple_pre { self.close_coproc(ws)?; } self.stmt_cmd = true; self.pipe_pre = 1; self.no_kw = false; } self.report.pilot = false; self.after_op = 0; return Ok(()); }
                Some(3) if self.pipe_pre == 0 && !simple_pre && coproc_s == 0 && self.after_op != 1 => { self.mark_if(); self.report.pilot = false; self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 2; self.no_kw = false; return Ok(()); }
                Some(4) => { self.no_kw = false; self.open_f(F_GRP, ws, 0, simple_pre)?; return Ok(()); }
                Some(5) if self.frames.last().is_some_and(|f| matches!(f.kind, F_GRP | F_FUNC) || (f.kind == F_LOOP && f.phase == 7) || (f.kind == F_COPR && f.phase == 2)) => { self.close_f(ws)?; if self.frames.is_empty() { self.opaque_site(span)?; self.no_kw = true; return Ok(()); } if !self.frames.last().is_some_and(|f| matches!(f.kind, F_GRP | F_FUNC) || (f.kind == F_LOOP && f.phase == 7)) { return Err(E_SYN); } self.frames.pop(); self.d_pop(); self.stmt_cmd = true; self.no_kw = true; self.copr_body(); return Ok(()); }
                Some(6) => { self.open_f(F_FUNC, ws, 0, simple_pre)?; return Ok(()); }
                Some(k @ 7..=11) => { let (kind, phase) = match k { 7 => (F_IF, 0), 10 => (F_LOOP, 0), 11 => (F_CASE, 0), _ => (F_LOOP, 5) }; self.no_kw = !matches!(k, 7..=9); self.open_f(kind, ws, phase, simple_pre)?; return Ok(()); }
                Some(k @ 12..=13) if !simple_pre => { self.open_f(if k == 12 { F_SEL } else { F_COPR }, ws, 0, false)?; return Ok(()); }
                Some(k @ 14..=16) => { self.close_f(ws)?; let Some(f) = self.frames.last_mut().filter(|f| f.kind == F_IF) else { return Err(E_SYN) }; if (k == 14 && f.phase != 0) || (k != 14 && (f.phase != 1 || !f.has_name)) { return Err(E_SYN); } f.phase = if k == 14 { 1 } else if k == 15 { 0 } else { 2 }; f.has_name = false; self.stmt_cmd = false; self.pipe_pre = 0; self.no_kw = false; return Ok(()); }
                Some(17) if { self.close_coproc(ws)?; self.frames.last().is_some_and(|f| matches!(f.kind, F_LOOP | F_SEL) && f.phase == 5) } => { self.end_pipe(); self.flush_cmd()?; if let Some(f) = self.frames.last_mut() { f.phase = 4; f.has_name = false; } self.stmt_cmd = false; self.pipe_pre = 0; self.no_kw = false; return Ok(()); }
                Some(17) => return Err(E_SYN),
                Some(k @ 18..=20) => { self.close_f(ws)?; let Some(f) = self.frames.pop() else { return Err(E_SYN) }; if (k == 18 && (f.kind != F_IF || f.phase == 0 || !f.has_name)) || (k == 19 && (!matches!(f.kind, F_LOOP | F_SEL) || f.phase != 4 || !f.has_name)) || (k == 20 && (f.kind != F_CASE || f.phase < 2)) { return Err(E_SYN); } self.stmt_cmd = true; self.no_kw = true; self.d_pop(); if f.kind == F_SEL { self.pending_opaque = Some(Span::new(f.start, we)); } self.pop_fn(); self.copr_body(); return Ok(()); }
                Some(5) if { self.close_coproc(ws)?; self.frames.is_empty() } => { self.pipe_pre = 4; self.no_kw = true; self.opaque_site(span)?; return Ok(()); }
                Some(5) => return Err(E_SYN),
                _ => {}
            }
        }
        if self.in_cond {
            let (is_re, is_pat) = (!quoted && raw == b"=~", !quoted && matches!(raw, b"==" | b"=" | b"!="));
            let is_bin = is_re || is_pat || (!quoted && in_tab(KW_COND_BIN, raw));
            let rhs = if is_re { 6 } else if is_pat { 5 } else { 4 };
            match (self.cond_st, is_bin) { (0, _) => { self.cond_un = !quoted && is_cond_un(raw); self.cond_st = if self.cond_un { 1 } else { 2 }; } (1, true) => { self.cond_un = false; self.cond_bin = true; self.cond_st = rhs; } (1, false) => { self.cond_un = false; self.cond_st = 3; } (2, true) => { self.cond_bin = true; self.cond_st = rhs; } (4..=255, _) => { self.cond_bin = false; self.cond_st = 3; } _ => return Err(E_SYN) }
            return Ok(());
        }
        self.stmt_cmd = true; self.after_op = 0; self.pipe_pre = 0; self.mark_if();
        if !self.cmd.has_word {
            if let Some(arr) = is_assign(raw) {
                if !raw.ends_with(b"=") && self.peek() == Some(b'(') { return Err(E_SYN); }
                self.copr_body();
                self.cmd.has_assign = true;
                if self.peek() == Some(b'(') {
                    if let Some(te) = self.scan_arr_adj(lim)? {
                        self.report.pilot = false;
                        if arr { self.opaque_site(Span::new(ws, te))?; }
                        self.bump();
                        if !arr && self.src.get(te.saturating_sub(1)) == Some(&b')') { self.scan_arr_elems(te - 1).map_err(|e| if e.0 == E_LEX.0 { E_SYN } else { e })?; }
                        else { self.scan_word_from(te, 1, false)?; }
                        self.pos = te;
                        return Ok(());
                    }
                    if arr { self.arr_opq = Some(ws); }
                    self.d_push()?; self.arr_d = 1; self.bump();
                    return Ok(());
                }
                if arr { self.opaque_site(span)?; }
                return Ok(());
            }
            if !quoted && self.peek() == Some(b'(') && self.peek_at(1) == Some(b')') {
                if self.cmd.has_assign || self.cmd.has_redir || raw.is_empty() || raw.contains(&b'=') || raw.iter().all(u8::is_ascii_digit) { return Err(E_SYN); }
                self.fns.try_push(span)?; self.report.pilot = false; self.bump(); self.bump(); self.d_push()?;
                self.frames.try_push(Frame { kind: F_FUNC, start: ws, phase: 2, has_name: true })?; return Ok(());
            }
            self.cmd.has_word = true; self.cmd.span = span; self.cmd.indet = val.is_none();
            self.cmd.dyn_ = val.is_none() && !opaque; self.cmd.name = val; self.cmd.pilot = pilot; self.cmd.opaque = opaque;
        } else {
            self.cmd.argc = self.cmd.argc.saturating_add(1);
            if self.cmd.argc >= ANALYSIS_ARGV { self.argv_hit = true; } else {
                self.cmd.opaque |= opaque; self.cmd.pilot &= pilot && (val.is_some() || self.cmd.allow_sc); self.cmd.dyn_ |= val.is_none() && !opaque; self.cmd.indet |= opaque;
                if self.cmd.argc == 1 { self.cmd.allow_sc = self.cmd.name.as_deref() == Some(b"printf") && val.is_some(); } self.cmd.args.try_push(val)?;
            }
        }
        Ok(())
    }
    fn run(&mut self, close: Option<u8>) -> R<()> {
        let lim = self.src.len();
        while self.pos < lim {
            self.skip_ws()?;
            if self.pos >= lim { break; }
            let Some(b) = self.peek() else { break };
            if close == Some(b) && !self.in_cond && self.frames.is_empty() && self.arr_d == 0 {
                self.end_pipe(); self.flush_cmd()?; self.flush_pending_opaque(self.pos)?; self.bump(); return Ok(());
            }
            self.tick()?;
            if !self.run_op(b, lim)? { self.run_word(lim)?; }
        }
        self.end_pipe(); self.flush_cmd()?;
        if !self.hds.is_empty() { self.heredocs()?; }
        self.flush_pending_opaque(self.pos)?; self.close_coproc(self.pos)?;
        if close.is_some() || self.arr_d > 0 { return Err(E_LEX); }
        if !self.frames.is_empty() || self.expect_redir.is_some() || self.in_cond { return Err(E_SYN); }
        Ok(())
    }
    fn finish(&mut self) -> R<()> {
        for site in self.report.sites.iter_mut() {
            (self.work)(1).map_err(|()| E_WORK)?;
            let Some(name) = site.name.as_deref() else { continue };
            (self.work)((name.len() as u64).div_ceil(32)).map_err(|()| E_WORK)?;
            let mut hidden = !is_closed(name);
            for &fs in self.fns.iter() { if hidden { break; } let cand = sl(self.src, fs.start as usize, fs.end as usize); (self.work)(1 + if name.len() == cand.len() { name.len() as u64 / 32 } else { 0 }).map_err(|()| E_WORK)?; hidden = cand == name; }
            site.indeterminate |= hidden; self.report.opaque |= hidden;
        }
        self.report.pilot &= !self.report.opaque;
        for mut i in 1..self.report.sites.len() { while i > 0 { self.charge(1)?; let (Some(a), Some(b)) = (self.report.sites.get(i - 1), self.report.sites.get(i)) else { break }; if a.span.start <= b.span.start { break; } self.report.sites.swap(i - 1, i); i -= 1; } }
        Ok(())
    }
    fn new(src: &'a [u8], hd_lim: u64, budget: &'a Budget, work: &'w mut dyn FnMut(u64) -> Result<(), ()>) -> Self {
        Self { src, pos: 0, next_cp: 0, tokens: 0, depth: 0, hd_lim, hd_used: 0, budget, work,
            report: Report { pilot: true, opaque: false, sites: KVec::new_in(budget) }, fns: KVec::new_in(budget), hds: KVec::new_in(budget), frames: KVec::new_in(budget),
            in_cond: false, cond_st: 0, cond_un: false, cond_bin: false, cond_grp: 0, stmt_cmd: false, after_op: 0, pipe_len: 0, pipe_pre: 0,
            expect_redir: None, redir_fd: None, redir_fd_var: false, cmd: Cmd::new(budget), fbuf: [0; FIELD_CAP], sbuf: KBytes::new_in(budget), arr_d: 0, arr_opq: None, no_kw: false, pending_opaque: None, word_opq: false, argv_hit: false }
    }
}

pub(in super::super) fn analyze(
    source: &[u8], heredoc_limit: u64, budget: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<Report, Error> {
    if source.len() > SOURCE_CAP { return Err(Error::Work); }
    let mut c = Ctx::new(source, heredoc_limit, budget, work);
    match c.run(None).and_then(|()| c.finish()) {
        Ok(()) if c.argv_hit => Err(Error::Work),
        Ok(()) => Ok(c.report),
        Err(e) if e.0 == E_LEX.0 || (e.0 == E_SYN.0 && !c.argv_hit) => Err(Error::Parser { line: 0, col: 0, message: KBytes::new_in(budget) }),
        Err(_) => Err(Error::Work),
    }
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

    #[test]
    fn bc2_sites_work_scales_per_32_bytes() -> Result<(), &'static str> {
        let budget = Budget::root(LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
        let measure = |src: &str, label: &'static str| -> Result<u64, &'static str> {
            let mut used = 0u64;
            let _ = super::analyze(src.as_bytes(), 1 << 20, &budget, &mut |u| { used += u; Ok(()) }).map_err(|_| label)?;
            Ok(used)
        };
        let pad = "a".repeat(960);
        let ws = " ".repeat(4096);
        let cmt = ["#".into(), "x".repeat(4095)].concat();
        let word = ["echo -".into(), pad.clone()].concat();
        let dq = ["echo \"".into(), pad.clone(), "\"".into()].concat();
        let sq = ["echo '".into(), pad.clone(), "'".into()].concat();
        let bt = ["echo `".into(), pad.clone(), "`".into()].concat();
        let ar = ["(( ".into(), "1+".repeat(256), "1 ))".into()].concat();
        for (label, src, max_work) in [
            ("ws", ws.as_str(), 140u64),
            ("comment", cmt.as_str(), 140),
            ("word", word.as_str(), 120),
            ("dq", dq.as_str(), 120),
            ("sq", sq.as_str(), 120),
            ("bt", bt.as_str(), 160),
            ("arith", ar.as_str(), 120),
        ] {
            let used = measure(src, label)?;
            if used == 0 || used > max_work { return Err(label); }
        }
        for (label, pre, ch, suf) in [
            ("param_op", "${x:-", 'a', "}"),
            ("param_sq", "${x:-'", 'a', "'}"),
            ("param_name", "${", 'a', "}"),
            ("param_brk", "${a[", 'a', "]:-x}"),
            ("arith_num", "(( ", '9', " ))"),
            ("arith_base", "(( 16#", 'f', " ))"),
            ("arith_qsub", "(( a['", 'a', "'] ))"),
            ("var_word", "echo $", 'a', ""),
            ("regex_sq", "[[ a =~ '", 'a', "' ]]"),
            ("for_var", "for ", 'a', " in x; do :; done"),
            ("word_brk", "echo [", 'a', "]"),
            ("arr_redir", "for x in a=(", 'a', ")$y; do :; done"),
        ] {
            let s1 = [pre, &ch.to_string().repeat(960), suf].concat();
            let s2 = [pre, &ch.to_string().repeat(3840), suf].concat();
            let (u1, u2) = (measure(&s1, label)?, measure(&s2, label)?);
            let d = u2.saturating_sub(u1);
            if u1 < 25 || u1 > 120 || !(85..=190).contains(&d) { return Err(label); }
        }
        Ok(())
    }

    #[test]
    fn bc2_sites_nested_bad_subst_and_op_spans() -> Result<(), &'static str> {
        let budget = Budget::root(LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
        let run = |src: &str| Report::analyze(src.as_bytes(), 1 << 20, &budget, &mut |_| Ok(()));
        for (src, exp_span) in [
            ("echo ${x:-${${a}}}", Some((10, 17))),
            ("echo ${x:=${${a}}}", Some((10, 17))),
            ("echo ${x:?${${a}}}", Some((10, 17))),
            ("echo ${x:+${${a}}}", Some((10, 17))),
            ("echo \"${x:-${${a}}}\"", Some((11, 18))),
            ("${x:-${${a}}} pwd", Some((5, 12))),
            ("mcp_read ${x:-${${a}}}", Some((14, 21))),
            ("echo ${x:-${${a}}}; mcp_read x", Some((10, 17))),
            ("echo ${x:-foo${${a}}bar}", Some((10, 23))),
            ("echo ${x:-${y:-${${a}}}}", Some((15, 22))),
            ("echo ${x:-${a[0]}}", Some((10, 17))),
            ("echo ${x/${${a}}/b}", Some((9, 16))),
            ("echo ${x/a/${${b}}}", Some((11, 18))),
            ("echo ${x:-${x@P}}", Some((10, 16))),
            ("echo ${x:-${x@Qextra}}", Some((10, 21))),
            ("echo ${x:-${!arr[0]}}", Some((10, 20))),
            ("echo ${x:-${!${a}}}", Some((10, 18))),
            ("echo ${x:-${#x:1}}", Some((10, 17))),
            ("echo ${${a}:-$(mcp_read x)}", Some((5, 27))),
            ("echo ${x:1:${${a}}}", Some((5, 19))),
            ("echo ${x:-${x@Q}}", None),
            ("echo ${x:-${!arr[@]}}", None),
            ("echo ${x:-${!pfx*}}", None),
            ("echo ${x:-${!#a}}", None),
            ("echo ${x:-${!!a}}", None),
            ("echo ${x/a/b}", None),
        ] {
            let r = run(src).map_err(|_| src)?;
            let got = r.sites.iter().find(|s| s.name.is_none() && s.args.is_empty()).map(|s| (s.span.start, s.span.end));
            if r.opaque != exp_span.is_some() || r.pilot || got != exp_span { return Err(src); }
        }
        if run("echo ${x:-${#${a}}}").is_ok() || run("echo ${x:-${a!}}").is_ok() { return Err("expected_syn"); }
        Ok(())
    }

    #[test]
    fn bc2_sites_bracket_cache_linear_work() -> Result<(), &'static str> {
        let budget = Budget::root(LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
        let measure = |src: &str, label: &'static str| -> Result<u64, &'static str> {
            let mut used = 0u64;
            let _ = super::analyze(src.as_bytes(), 1 << 20, &budget, &mut |u| { used += u; if used > 100_000 { Err(()) } else { Ok(()) } }).map_err(|_| label)?;
            Ok(used)
        };
        for (label, pre, unit, suf) in [
            ("param_bslash_rb", "echo ${x:-", "[", "\\]}"),
            ("regex_bslash_rb", "[[ a =~ ", "[", "\\] ]]"),
            ("param_open_close", "echo ${x:-", "[", "a]}"),
            ("param_open_opq_close", "echo ${x:-", "[", "$a]}"),
            ("param_posix_close", "echo ${x:-", "[[:", "]}"),
            ("regex_posix_close", "[[ a =~ ", "[[:", "] ]]"),
            ("param_2bslash_rb", "echo ${x:-", "[", "\\\\]}"),
            ("param_3bslash_rb", "echo ${x:-", "[", "\\\\\\]}"),
        ] {
            let u1 = measure(&[pre, &unit.repeat(1024), suf].concat(), label)?;
            let u4 = measure(&[pre, &unit.repeat(4000), suf].concat(), label)?;
            if u1 == 0 || u4 > u1 * 4 + 20 || u4 > 1_000 { return Err(label); }
        }
        Ok(())
    }

    #[test]
    fn bc2_sites_r2_review_regressions() -> Result<(), &'static str> {
        let budget = Budget::root(LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
        let run = |src: &str| Report::analyze(src.as_bytes(), 1 << 20, &budget, &mut |_| Ok(()));
        // F1: pipeline followed by `!` is syntax error; `time` is a regular opaque command.
        for bad in ["pwd | ! pwd", "echo } | ! pwd", "pwd | !", "pwd |& ! pwd"] {
            if !matches!(run(bad), Err(Error::Parser { .. })) { return Err(bad); }
        }
        for src in ["echo hi | time pwd", "pwd | time pwd", "pwd | time -p pwd", "pwd |& time pwd"] {
            let r = run(src).map_err(|_| src)?;
            if !r.opaque || !r.sites.iter().any(|s| s.name.as_deref() == Some(b"time") && s.indeterminate) { return Err(src); }
        }
        // F2: heredoc or group close followed by `[[` / `((` parses them as plain commands.
        for src in ["cat <<EOF\nhi\nEOF\n [[ a == b ]]", "cat <<EOF\nhi\nEOF\n{ pwd; } [[ a == b ]]", "{ pwd; } [[ a == b ]]"] {
            let r = run(src).map_err(|_| src)?;
            if !r.opaque || !r.sites.iter().any(|s| s.name.as_deref() == Some(b"[[") && s.indeterminate) { return Err(src); }
        }
        let r = run("cat <<EOF\nhi\nEOF\n(( 1 ))").map_err(|_| "hd_dp")?;
        if !r.opaque || !r.sites.iter().any(|s| s.name.as_deref() == Some(b"1") && s.indeterminate) { return Err("hd_dp"); }
        // F3: nested parens inside array assignments keep depth and emit no phantom sites.
        for src in ["a=((1))", "a=(((1)))", "a=( (1) )", "a=(1 (2) 3)", "a+=((1))"] {
            let r = run(src).map_err(|_| src)?;
            if r.opaque || !r.sites.is_empty() { return Err(src); }
        }
        let r = run("a[0]=((1))").map_err(|_| "arr_sub")?;
        if !r.opaque || r.sites.len() != 1 || r.sites.first().map(|s| (s.span.start, s.span.end)) != Some((0, 10)) { return Err("arr_sub"); }
        if !matches!(run("a=((1)"), Err(Error::Parser { .. })) { return Err("arr_uncl"); }
        // F4: nested parens in case patterns are rejected; dparen in case body stays allowed.
        for bad in ["case x in ((a))) ;; esac", "case x in a|(b)) ;; esac", "case x in ((a|b))) ;; esac"] {
            if !matches!(run(bad), Err(Error::Parser { .. })) { return Err(bad); }
        }
        if run("case x in a) (( 1 )) ;; esac").map_err(|_| "case_dp")?.opaque { return Err("case_dp"); }
        // F5: unclosed `*(` / `?(` extglobs swallow to EOF as dynamic indeterminate words.
        for src in ["*(", "*(printf", "?(}~done]]", "xin\"\"]]?(", "?(a\n@(a\nforthen"] {
            let r = run(src).map_err(|_| src)?;
            if r.opaque || r.sites.len() != 1 || r.sites.first().is_none_or(|s| s.name.is_some() || !s.dynamic || !s.indeterminate) { return Err(src); }
        }
        // F6: parameter/double-quote/brace/array nesting enforces ANALYSIS_DEPTH=64.
        let p64 = ["echo ".into(), "${".repeat(64), "a".into(), "}".repeat(64)].concat();
        let p65 = ["echo ".into(), "${".repeat(65), "a".into(), "}".repeat(65)].concat();
        let dq64 = ["echo \"".into(), "${".repeat(64), "a".into(), "}".repeat(64), "\"".into()].concat();
        let b64 = ["echo ${x:-".into(), "{".repeat(64), "}".repeat(64), "}".into()].concat();
        let a65 = ["a=".into(), "(".repeat(65), "1".into(), ")".repeat(65)].concat();
        if run(&p64).is_err() { return Err("p64"); }
        for lim_src in [p65.as_str(), dq64.as_str(), b64.as_str(), a65.as_str()] {
            if !matches!(run(lim_src), Err(Error::Work)) { return Err("depth_lim"); }
        }
        // Note 7: unclosed POSIX class disables subsequent bracket matching in the word.
        for src in ["echo ${x:-[[:$a]}", "echo ${x:-[[.$a]}", "echo ${x:-[[=$a]}", "[[ a =~ [[:$a] ]]"] {
            if run(src).map_err(|_| src)?.opaque { return Err(src); }
        }
        Ok(())
    }

    #[test]
    fn bc2_sites_r3_review_regressions() -> Result<(), &'static str> {
        let budget = Budget::root(LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
        let run = |src: &str| Report::analyze(src.as_bytes(), 1 << 20, &budget, &mut |_| Ok(()));
        // F1: array literal directly followed by a word stays one assignment word.
        for src in ["a=(1 2)pwd", "a=(1 2)echo", "a=(1 2)ls", "a=()pwd", "a=(1)pwd", "a=(1 2)!(a)", "a=(1 2)\\)"] {
            let r = run(src).map_err(|_| src)?;
            if r.opaque || r.pilot || !r.sites.is_empty() { return Err(src); }
        }
        for bad in ["a=(1 2)$(pwd)", "a=(1 2)$((1+2))", "a=(1 2)a=(3 4)pwd"] {
            if !matches!(run(bad), Err(Error::Parser { .. })) { return Err(bad); }
        }
        let r = run("arr=(x y)mcp_read k").map_err(|_| "arr_adj_cmd")?;
        if !r.opaque || r.sites.len() != 1 || r.sites.first().is_none_or(|s| s.name.as_deref() != Some(b"k") || !s.indeterminate) { return Err("arr_adj_cmd"); }
        let r = run("a=(1 2)`pwd`").map_err(|_| "arr_adj_bt")?;
        if r.opaque || r.sites.len() != 1 || r.sites.first().is_none_or(|s| s.name.as_deref() != Some(b"pwd")) { return Err("arr_adj_bt"); }
        // F2: pipe into a redirection-only stage clears after_op before another pipe.
        for (src, n) in [("pwd | 2>&1 | cat", 2), ("pwd | 2>&1 |", 1), ("pwd | > /scratch/x | cat", 2), ("pwd | &> x | cat", 2), ("pwd | 2>&1 | 3>&2 |", 1)] {
            let r = run(src).map_err(|_| src)?;
            if r.opaque || r.pilot || r.sites.len() != n { return Err(src); }
        }
        // F3: lex errors take precedence over ANALYSIS_ARGV=64; parse errors keep limit.
        let pfx = ["echo ".into(), "a ".repeat(64)].concat();
        for tail in ["`", "'", "\"", "$(", "${", "$((", "a=(1"] {
            if !matches!(run(&[pfx.as_str(), tail].concat()), Err(Error::Parser { .. })) { return Err(tail); }
        }
        for tail in ["", "| |", "&&", ";;"] {
            if !matches!(run(&[pfx.as_str(), tail].concat()), Err(Error::Work)) { return Err("argv_lim"); }
        }
        Ok(())
    }

    #[test]
    fn bc2_sites_r4_review_regressions() -> Result<(), &'static str> {
        let budget = Budget::root(LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
        let run = |src: &str| Report::analyze(src.as_bytes(), 1 << 20, &budget, &mut |_| Ok(()));
        // F1: unclosed extglob containing brace/var/glob/nested-extglob stays dynamic (pilot=false).
        for src in ["mcp_read +({a,b}", "mcp_read @({a,b}", "cat +({a,b}", "ls +({a,b}", "mcp_read +({a,b} ", "mcp_read +({a,b}x", "mcp_read +({a,b}; pwd", "mcp_read +({a,b}\npwd", "mcp_read +({a..z}", "mcp_read +($x", "mcp_read +([a]", "mcp_read +(*", "mcp_read +(@(a)", "mcp_read +(\"${x}\"", "mcp_read +('a)b'", "mcp_read +(\"a)b\""] {
            let r = run(src).map_err(|_| src)?;
            if r.pilot || r.opaque || r.sites.len() != 1 || r.sites.first().is_none_or(|s| !s.dynamic || s.args.first().is_some_and(Option::is_some)) { return Err(src); }
        }
        // F2: unclosed extglob followed by unclosed backtick/subst/quote raises syntax error.
        for bad in ["cat @( ||`", "mcp_read @( ||`", "mcp_read ls!( `", "mcp_read +({a,b} `", "mcp_read +({a,b}$(", "mcp_read +({a,b}'", "mcp_read +({a,b}\"", "mcp_read +({a,b}${", "mcp_read +(a\\n`", "mcp_read +(\"a)b\"`", "mcp_read +('a)b", "mcp_read +(\"a)b"] {
            if !matches!(run(bad), Err(Error::Parser { .. })) { return Err(bad); }
        }
        // Escaped extglob openers match lexer BalancedParens and stay literal/admittable.
        for (src, arg) in [("mcp_read \\@(", "@("), ("mcp_read \\+(a", "+(a"), ("mcp_read \\+(a)", "+(a)"), ("mcp_read \\!(", "!("), ("mcp_read \\*(", "*(")] {
            let r = run(src).map_err(|_| src)?;
            if !r.pilot || r.opaque || r.sites.first().is_none_or(|s| s.args.first().and_then(|a| a.as_deref()) != Some(arg.as_bytes())) { return Err(src); }
        }
        Ok(())
    }
}
