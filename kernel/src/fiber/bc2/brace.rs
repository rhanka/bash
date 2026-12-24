//! Brace word builder for `bc2` without `Ast::parse_arg_word`.
//! Emits `syntax::Ast` nodes directly for the shared `brace_job` evaluator.
use super::*;
use syntax::{BraceItem, Span, WordId, WordPart};

fn parse_i64(b: &[u8]) -> Option<i64> {
    let (neg, d) = match b.strip_prefix(b"-") { Some(r) => (true, r), None => (false, b) };
    if d.is_empty() || !d.iter().all(u8::is_ascii_digit) { return None; }
    let mut v = 0i64;
    for &c in d { v = v.checked_mul(10)?.checked_add(i64::from(c - b'0'))?; }
    if neg { v.checked_neg() } else { Some(v) }
}
fn parse_range(raw: &[u8]) -> Option<BraceItem> {
    let inner = raw.strip_prefix(b"{")?.strip_suffix(b"}")?;
    let a = inner.windows(2).position(|w| w == b"..")?;
    let (s1, rest) = (inner.get(..a)?, inner.get(a + 2..)?);
    let (s2, step) = match rest.windows(2).position(|w| w == b"..") {
        Some(p) => (rest.get(..p)?, Some(parse_i64(rest.get(p + 2..)?)?)),
        None => (rest, None),
    };
    if let (Some(n1), Some(n2)) = (parse_i64(s1), parse_i64(s2)) {
        return Some(BraceItem::Range { start_num: Some(n1), end_num: Some(n2), start_char: None, end_char: None, step, raw: Span::empty() });
    }
    if s1.len() == 1 && s2.len() == 1 && s1[0].is_ascii_alphabetic() && s2[0].is_ascii_alphabetic() {
        return Some(BraceItem::Range { start_num: None, end_num: None, start_char: Some(s1[0]), end_char: Some(s2[0]), step, raw: Span::empty() });
    }
    None
}
#[inline(never)]
fn scan_brace(raw: &[u8], open: usize) -> Option<(usize, bool)> {
    let (mut i, mut depth, mut comma) = (open + 1, 1u32, false);
    while i < raw.len() {
        match raw[i] {
            b'\\' => i += 2,
            b'\'' => i = raw.get(i + 1..)?.iter().position(|&c| c == b'\'').map(|p| i + 2 + p)?,
            b'"' => {
                i += 1;
                while i < raw.len() && raw[i] != b'"' { i += if raw[i] == b'\\' { 2 } else { 1 }; }
                if i >= raw.len() { return None; }
                i += 1;
            }
            b'{' => { depth += 1; i += 1; }
            b'}' => { depth -= 1; if depth == 0 { return Some((i, comma)); } i += 1; }
            b',' if depth == 1 => { comma = true; i += 1; }
            _ => i += 1,
        }
    }
    None
}
fn find_bracket(raw: &[u8], open: usize) -> Option<usize> {
    let mut i = open + 1;
    if raw.get(i).is_some_and(|&c| matches!(c, b'!' | b'^')) { i += 1; }
    if raw.get(i) == Some(&b']') { i += 1; }
    while let Some(&c) = raw.get(i) { if c == b'\\' { i += 2; continue; } if c == b']' { return Some(i); } i += 1; }
    None
}
fn push_param(ast: &mut Ast, raw: &[u8], i: &mut usize, braced: bool) -> Result<Option<WordPart>, Fail> {
    let s = if braced { *i + 2 } else { *i + 1 };
    let (name, next) = if braced {
        let Some(p) = raw.get(s..).and_then(|r| r.iter().position(|&c| c == b'}')) else { return Ok(None); };
        (raw.get(s..s + p).unwrap_or(b""), s + p + 1)
    } else if raw.get(s).is_some_and(|&c| matches!(c, b'?' | b'#')) {
        (raw.get(s..s + 1).unwrap_or(b""), s + 1)
    } else if raw.get(s).is_some_and(|&c| syntax::ident_start(c)) {
        let mut e = s + 1;
        while raw.get(e).is_some_and(|&c| syntax::ident_byte(c)) { e += 1; }
        (raw.get(s..e).unwrap_or(b""), e)
    } else { return Ok(None); };
    if !(syntax::identifier(name) || matches!(name, b"?" | b"#")) { return Ok(None); }
    let parameter = ast.push_bytes(name)?;
    *i = next;
    Ok(Some(WordPart::ParamExpand(ast.push_param(syntax::ParamExpand { parameter, key: None, op: None })?)))
}
#[inline(never)]
fn parse_dq(ast: &mut Ast, raw: &[u8], i: &mut usize, end: usize, live: &Budget) -> Result<Option<WordPart>, Fail> {
    let (mut at, mut run, mut inner) = (*i + 1, *i + 1, KVec::new_in(live));
    while at < end && raw[at] != b'"' {
        match raw[at] {
            b'\\' if at + 1 < end => {
                let n = raw[at + 1];
                if matches!(n, b'$' | b'`' | b'"' | b'\\') {
                    pexp::push_lit(ast, &mut inner, raw.get(run..at).unwrap_or(b""))?;
                    let s = ast.push_bytes(&[n])?;
                    inner.try_push(WordPart::Escaped(s))?; at += 2; run = at; continue;
                }
                at += 2;
            }
            b'$' if raw.get(at + 1) == Some(&b'(') => return Ok(None),
            b'$' if raw.get(at + 1).is_some_and(|&c| c == b'{' || lex::is_var_start(c)) => {
                pexp::push_lit(ast, &mut inner, raw.get(run..at).unwrap_or(b""))?;
                let braced = raw.get(at + 1) == Some(&b'{');
                let Some(p) = push_param(ast, raw, &mut at, braced)? else { return Ok(None); };
                inner.try_push(p)?; run = at;
            }
            _ => at += 1,
        }
    }
    if at >= end { return Ok(None); }
    pexp::push_lit(ast, &mut inner, raw.get(run..at).unwrap_or(b""))?;
    let ps = ast.parts.len();
    ast.parts.try_extend_from_slice(&inner)?; *i = at + 1;
    Ok(Some(WordPart::DoubleQuoted(Span::new(ps, ast.parts.len()))))
}
fn parse_word(raw: &[u8], live: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Option<(Ast, WordId, bool)>, Fail> {
    if raw.iter().any(|c| b"`~".contains(c)) { return Ok(None); }
    struct Frame { i: usize, end: usize, comma: bool, parts: KVec<WordPart>, items: KVec<BraceItem> }
    let (mut ast, mut stack) = (Ast::new_in(live), KVec::<Frame>::new_in(live));
    let mut f = Frame { i: 0, end: raw.len(), comma: false, parts: KVec::new_in(live), items: KVec::new_in(live) };
    let (mut run, mut has_brace) = (0usize, false);
    loop {
        if f.i >= f.end {
            pexp::push_lit(&mut ast, &mut f.parts, raw.get(run..f.end).unwrap_or(b""))?;
            let Some(mut parent) = stack.pop() else { let w = pexp::finish_word(&mut ast, &f.parts)?; return Ok(Some((ast, w, has_brace))); };
            let w = pexp::finish_word(&mut ast, &f.parts)?;
            f.items.try_push(BraceItem::Word(w))?;
            let bs = ast.brace_items.len();
            ast.brace_items.try_extend_from_slice(&f.items)?;
            parent.parts.try_push(WordPart::BraceExpand(Span::new(bs, ast.brace_items.len())))?;
            let next = f.end + 1;
            parent.i = next; run = next; f = parent; continue;
        }
        match raw[f.i] {
            b'\\' if f.i + 1 < f.end => {
                pexp::push_lit(&mut ast, &mut f.parts, raw.get(run..f.i).unwrap_or(b""))?;
                let s = ast.push_bytes(raw.get(f.i + 1..f.i + 2).unwrap_or(b""))?;
                f.parts.try_push(WordPart::Escaped(s))?; f.i += 2; run = f.i;
            }
            b'\'' => {
                pexp::push_lit(&mut ast, &mut f.parts, raw.get(run..f.i).unwrap_or(b""))?;
                let Some(rel) = raw.get(f.i + 1..f.end).and_then(|r| r.iter().position(|&x| x == b'\'')) else { return Ok(None); };
                let s = ast.push_bytes(raw.get(f.i + 1..f.i + 1 + rel).unwrap_or(b""))?;
                f.parts.try_push(WordPart::SingleQuoted(s))?; f.i += 2 + rel; run = f.i;
            }
            b'"' => {
                pexp::push_lit(&mut ast, &mut f.parts, raw.get(run..f.i).unwrap_or(b""))?;
                let Some(p) = parse_dq(&mut ast, raw, &mut f.i, f.end, live)? else { return Ok(None); };
                f.parts.try_push(p)?; run = f.i;
            }
            b'$' if raw.get(f.i + 1).is_some_and(|&x| matches!(x, b'(' | b'\'' | b'"')) => return Ok(None),
            b'<' | b'>' if raw.get(f.i + 1) == Some(&b'(') => return Ok(None),
            b'$' if raw.get(f.i + 1).is_some_and(|&x| x == b'{' || lex::is_var_start(x)) => {
                work(1).map_err(|()| Fail::Work)?;
                pexp::push_lit(&mut ast, &mut f.parts, raw.get(run..f.i).unwrap_or(b""))?;
                let braced = raw.get(f.i + 1) == Some(&b'{');
                let Some(p) = push_param(&mut ast, raw, &mut f.i, braced)? else { return Ok(None); };
                f.parts.try_push(p)?; run = f.i;
            }
            b'[' => f.i = find_bracket(raw.get(..f.end).unwrap_or(b""), f.i).map_or(f.i + 1, |e| e + 1),
            b'{' => {
                if let Some((close, has_comma)) = scan_brace(raw.get(..f.end).unwrap_or(b""), f.i) {
                    if has_comma {
                        work(1).map_err(|()| Fail::Work)?;
                        pexp::push_lit(&mut ast, &mut f.parts, raw.get(run..f.i).unwrap_or(b""))?;
                        has_brace = true; let open = f.i; stack.try_push(f)?;
                        f = Frame { i: open + 1, end: close, comma: true, parts: KVec::new_in(live), items: KVec::new_in(live) };
                        run = open + 1; continue;
                    }
                    if let Some(mut rng) = parse_range(raw.get(f.i..=close).unwrap_or(b"")) {
                        pexp::push_lit(&mut ast, &mut f.parts, raw.get(run..f.i).unwrap_or(b""))?;
                        has_brace = true;
                        if let BraceItem::Range { raw: r, .. } = &mut rng { *r = ast.push_bytes(raw.get(f.i..=close).unwrap_or(b""))?; }
                        let bs = ast.brace_items.len(); ast.brace_items.try_push(rng)?;
                        f.parts.try_push(WordPart::BraceExpand(Span::new(bs, ast.brace_items.len())))?;
                        f.i = close + 1; run = f.i; continue;
                    }
                }
                f.i += 1;
            }
            b',' if f.comma => {
                pexp::push_lit(&mut ast, &mut f.parts, raw.get(run..f.i).unwrap_or(b""))?;
                let w = pexp::finish_word(&mut ast, &f.parts)?;
                f.parts.clear(); f.items.try_push(BraceItem::Word(w))?; f.i += 1; run = f.i;
            }
            _ => f.i += 1,
        }
    }
}
/// `Some(0)` when its braces are literal, otherwise 1 plus 2 when it reads a parameter.
pub(super) fn admit(raw: &[u8], list: bool, live: &Budget) -> Result<Option<u8>, Fail> {
    if raw.len() > lex::SCAN_STEP { return Ok(None); }
    let Some((ast, _, has_brace)) = parse_word(raw, live, &mut |_| Ok(()))? else { return Ok(None); };
    if !has_brace { return Ok(Some(0)); }
    let seq = |i: &BraceItem| matches!(*i, BraceItem::Range { start_char: Some(a), end_char: Some(b), .. } if a.is_ascii_lowercase() != b.is_ascii_lowercase());
    if list && ast.brace_items.iter().any(seq) { return Ok(None); }
    Ok(Some(if ast.param_expands.is_empty() { 1 } else { 3 }))
}
impl Fiber {
    pub(super) fn bc_brace(&mut self, raw: &[u8], slot: &mut Option<(KVec<KBytes>, KVec<KBytes>)>, out: &mut KVec<KBytes>) -> Result<bool, Fail> {
        if slot.is_some() { return self.brace_job(&Ast::new_in(&self.live), WordId(0), slot, out); }
        let Some((ast, w, _)) = parse_word(raw, &self.live, &mut |u| self.charge_work(u).map_err(drop))? else { return Err(Fail::Unsupported("invalid shell chunk")) };
        self.brace_job(&ast, w, slot, out)
    }
}
