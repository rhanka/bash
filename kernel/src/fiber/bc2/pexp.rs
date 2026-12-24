//! Braced and special parameter expansions without `Ast::parse_word`.
//! Parses admitted forms directly into `syntax::Ast` for the shared `param.rs` evaluator.
use super::*;
use crate::fiber::param::{LevelMode, Seg, Src};
use syntax::{Ast, CaseDir, ParamExpand, ParamOp, RemovalSide, ReplaceAnchor, Span, WordId, WordPart};

pub(super) const P_LIST: u8 = 1;
pub(super) const P_UNSET: u8 = 2;
pub(super) const P_FATAL: u8 = 4;
pub(super) const P_ERR: u8 = 8;

fn close(rest: &[u8]) -> Option<usize> {
    let (mut i, mut depth, mut q) = (1, 1u32, 0u8);
    while i < lex::SCAN_STEP {
        let c = *rest.get(i)?;
        match (q, c) {
            (b'\'', b'\'') | (b'"', b'"') => q = 0,
            (b'\'', _) => {}
            (_, b'\\') => i += 1,
            (_, b'`') => return None,
            (_, b'$') if rest.get(i + 1) == Some(&b'(') && rest.get(i + 2) != Some(&b'(') => return None,
            (0, b'\'' | b'"') => q = c,
            (0, b'$') if rest.get(i + 1) == Some(&b'{') => { depth += 1; i += 1; }
            (0, b'{') => return None,
            (0, b'}') => { depth -= 1; if depth == 0 { return Some(i + 1); } }
            _ => {}
        }
        i += 1;
    }
    None
}
fn scan_name(b: &[u8]) -> usize {
    match b.first().copied() {
        Some(b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-') => 1,
        Some(c) if c.is_ascii_digit() => b.iter().take_while(|x| x.is_ascii_digit()).count(),
        Some(c) if syntax::ident_start(c) => b.iter().take_while(|&&x| syntax::ident_byte(x)).count(),
        _ => 0,
    }
}
fn has_sub(b: &[u8], n: usize) -> bool {
    if !b.first().is_some_and(|&c| syntax::ident_start(c)) || b.get(n) != Some(&b'[') { return false; }
    let (mut i, mut d) = (n + 1, 1u32);
    while let Some(&c) = b.get(i) {
        match c {
            b'\\' if i + 1 < b.len() => i += 2,
            b'[' => { d += 1; i += 1; }
            b']' => { d -= 1; if d == 0 { return true; } i += 1; }
            _ => i += 1,
        }
    }
    false
}
fn split_top(b: &[u8], sep: u8) -> (usize, Option<usize>) {
    let (mut i, mut pd, mut bd, mut brd, mut q) = (0usize, 0u32, 0u32, 0u32, 0u8);
    while let Some(&c) = b.get(i) {
        match (q, c) {
            (b'\'', b'\'') | (b'"', b'"') => q = 0, (b'\'', _) => {}
            (_, b'\\') => { i += 2; continue; }
            (0, b'\'' | b'"') if sep == b'/' => q = c,
            (0, b'(') if sep == b':' => pd += 1, (0, b')') if sep == b':' => pd = pd.saturating_sub(1),
            (0, b'{') => brd += 1, (0, b'}') => brd = brd.saturating_sub(1),
            (0, b'[') => bd += 1, (0, b']') => bd = bd.saturating_sub(1),
            (0, x) if x == sep && pd == 0 && bd == 0 && brd == 0 => return (i, Some(i + 1)),
            _ => {}
        }
        i += 1;
    }
    (b.len(), None)
}
pub(super) fn push_lit(ast: &mut Ast, parts: &mut KVec<WordPart>, b: &[u8]) -> Result<(), Fail> {
    if !b.is_empty() { let s = ast.push_bytes(b)?; parts.try_push(WordPart::Literal(s))?; }
    Ok(())
}
pub(super) fn finish_word(ast: &mut Ast, parts: &KVec<WordPart>) -> Result<WordId, Fail> {
    let ps = ast.parts.len();
    ast.parts.try_extend_from_slice(parts)?;
    Ok(ast.push_word(Span::new(ps, ast.parts.len()))?)
}
fn bad(ast: &mut Ast, inner: &[u8]) -> Result<Option<u32>, Fail> {
    let text = ast.push_bytes(inner)?;
    Ok(Some(ast.push_param(ParamExpand { parameter: text, key: None, op: Some(ParamOp::BadSubstitution { text }) })?))
}
fn step(work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<(), Fail> {
    work(1).map_err(|()| Fail::Work)
}
fn arith(ast: &mut Ast, src: &[u8], live: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Option<syntax::ArithId>, Fail> {
    match arith_parse::parse_into(ast, src, live, work) {
        Ok(id) => Ok(Some(id)),
        Err(syntax::Error::Memory(e)) => Err(Fail::Mem(e)),
        Err(syntax::Error::Work) => Err(Fail::Work),
        Err(_) => Ok(None),
    }
}
fn parse_word(ast: &mut Ast, raw: &[u8], depth: u8, live: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Option<WordId>, Fail> {
    if depth > 16 { return Ok(None); }
    struct Fr<'a> { b: &'a [u8], i: usize, run: usize, dq: bool, parts: KVec<WordPart>, kind: u8 }
    let mut stack: KVec<Fr<'_>> = KVec::new_in(live);
    let mut f = Fr { b: raw, i: 0, run: 0, dq: false, parts: KVec::new_in(live), kind: 0 };
    loop {
        if f.i >= f.b.len() {
            push_lit(ast, &mut f.parts, f.b.get(f.run..f.b.len()).unwrap_or(b""))?;
            if stack.pop().is_some() { return Ok(None); }
            return Ok(Some(finish_word(ast, &f.parts)?));
        }
        let c = f.b[f.i];
        if f.kind == 1 && c == b'"' {
            push_lit(ast, &mut f.parts, f.b.get(f.run..f.i).unwrap_or(b""))?;
            let Some(mut p) = stack.pop() else { return Ok(None); };
            let ps = ast.parts.len();
            ast.parts.try_extend_from_slice(&f.parts)?;
            p.parts.try_push(WordPart::DoubleQuoted(Span::new(ps, ast.parts.len())))?;
            p.i += f.i + 2; p.run = p.i; f = p; continue;
        }
        match c {
            b'\\' if f.i + 1 < f.b.len() => {
                let n = f.b[f.i + 1];
                if !f.dq || matches!(n, b'$' | b'`' | b'"' | b'\\' | b'}') {
                    push_lit(ast, &mut f.parts, f.b.get(f.run..f.i).unwrap_or(b""))?;
                    let s = ast.push_bytes(&[n])?;
                    f.parts.try_push(WordPart::Escaped(s))?;
                    f.i += 2; f.run = f.i; continue;
                }
                f.i += 2;
            }
            b'\'' if !f.dq => {
                push_lit(ast, &mut f.parts, f.b.get(f.run..f.i).unwrap_or(b""))?;
                let Some(rel) = f.b.get(f.i + 1..).and_then(|r| r.iter().position(|&x| x == b'\'')) else { return Ok(None); };
                let s = ast.push_bytes(f.b.get(f.i + 1..f.i + 1 + rel).unwrap_or(b""))?;
                f.parts.try_push(WordPart::SingleQuoted(s))?;
                f.i += 2 + rel; f.run = f.i;
            }
            b'"' if !f.dq => {
                step(work)?;
                push_lit(ast, &mut f.parts, f.b.get(f.run..f.i).unwrap_or(b""))?;
                let rest = f.b.get(f.i + 1..).unwrap_or(b"");
                stack.try_push(f)?;
                f = Fr { b: rest, i: 0, run: 0, dq: true, parts: KVec::new_in(live), kind: 1 };
            }
            b'`' => return Ok(None),
            b'*' | b'?' if !f.dq => {
                push_lit(ast, &mut f.parts, f.b.get(f.run..f.i).unwrap_or(b""))?;
                let pattern = ast.push_bytes(&[c])?;
                f.parts.try_push(WordPart::Glob { pattern })?;
                f.i += 1; f.run = f.i;
            }
            b'$' => {
                step(work)?;
                let r = f.b.get(f.i + 1..).unwrap_or(b"");
                if r.starts_with(b"((") {
                    let Some(end) = lex::arith_end(r.get(2..).unwrap_or(b""), false) else { return Ok(None); };
                    push_lit(ast, &mut f.parts, f.b.get(f.run..f.i).unwrap_or(b""))?;
                    let inner = r.get(2..2 + end).unwrap_or(b"");
                    let Some(expr) = arith(ast, inner, live, work)? else { return Ok(None); };
                    let raw = ast.push_bytes(inner)?;
                    f.parts.try_push(WordPart::ArithExpand { expr, raw })?;
                    f.i += 5 + end; f.run = f.i;
                } else if r.starts_with(b"(") || r.starts_with(b"'") || r.starts_with(b"\"") {
                    return Ok(None);
                } else if r.starts_with(b"{") {
                    let Some(used) = close(r) else { return Ok(None); };
                    push_lit(ast, &mut f.parts, f.b.get(f.run..f.i).unwrap_or(b""))?;
                    let Some(idx) = parse_braced(ast, r.get(1..used - 1).unwrap_or(b""), depth + 1, live, work)? else { return Ok(None); };
                    f.parts.try_push(WordPart::ParamExpand(idx))?;
                    f.i += 1 + used; f.run = f.i;
                } else {
                    let n = scan_name(r);
                    if n == 0 { f.i += 1; continue; }
                    push_lit(ast, &mut f.parts, f.b.get(f.run..f.i).unwrap_or(b""))?;
                    let parameter = ast.push_bytes(r.get(..n).unwrap_or(b""))?;
                    f.parts.try_push(WordPart::ParamExpand(ast.push_param(ParamExpand { parameter, key: None, op: None })?))?;
                    f.i += 1 + n; f.run = f.i;
                }
            }
            _ => f.i += 1,
        }
    }
}
fn parse_braced(ast: &mut Ast, inner: &[u8], depth: u8, live: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Option<u32>, Fail> {
    if depth > 16 { return Ok(None); }
    step(work)?;
    if inner.is_empty() { let p = ast.push_bytes(b"")?; return Ok(Some(ast.push_param(ParamExpand { parameter: p, key: None, op: None })?)); }
    if let Some(rest) = inner.strip_prefix(b"#") {
        if rest.is_empty() { let p = ast.push_bytes(b"#")?; return Ok(Some(ast.push_param(ParamExpand { parameter: p, key: None, op: None })?)); }
        let n = scan_name(rest);
        if n == 0 { return bad(ast, inner); }
        if has_sub(rest, n) { return Ok(None); }
        let parameter = ast.push_bytes(rest.get(..n).unwrap_or(b""))?;
        let op = if n == rest.len() { ParamOp::Length } else if rest.get(n) == Some(&b':') { ParamOp::LengthSliceError } else { return Ok(None); };
        return Ok(Some(ast.push_param(ParamExpand { parameter, key: None, op: Some(op) })?));
    }
    if let Some(rest) = inner.strip_prefix(b"!") {
        if rest.is_empty() { let p = ast.push_bytes(b"!")?; return Ok(Some(ast.push_param(ParamExpand { parameter: p, key: None, op: None })?)); }
        if let Some(lb) = rest.iter().position(|&b| b == b'[') {
            let (arr, after) = (rest.get(..lb).unwrap_or(b""), rest.get(lb..).unwrap_or(b""));
            if syntax::identifier(arr) && matches!(after, b"[@]" | b"[*]") { return Ok(None); }
        }
        if let Some((&last, pfx)) = rest.split_last().filter(|(c, p)| matches!(c, b'*' | b'@') && !p.is_empty() && syntax::identifier(p)) {
            let prefix = ast.push_bytes(pfx)?;
            return Ok(Some(ast.push_param(ParamExpand { parameter: prefix, key: None, op: Some(ParamOp::VarNamePrefix { prefix, star: last == b'*' }) })?));
        }
        let n = scan_name(rest);
        if n == 0 { return bad(ast, inner); }
        if has_sub(rest, n) { return Ok(None); }
        let parameter = ast.push_bytes(rest.get(..n).unwrap_or(b""))?;
        let inner_op = if n == rest.len() { None } else { Some(match parse_braced(ast, rest, depth + 1, live, work)? { Some(i) => i, None => return Ok(None) }) };
        return Ok(Some(ast.push_param(ParamExpand { parameter, key: None, op: Some(ParamOp::Indirection { inner_op }) })?));
    }
    let n = scan_name(inner);
    if n == 0 { return bad(ast, inner); }
    if has_sub(inner, n) || inner.get(n) == Some(&b'!') { return Ok(None); }
    let parameter = ast.push_bytes(inner.get(..n).unwrap_or(b""))?;
    let tail = inner.get(n..).unwrap_or(b"");
    let op = match tail {
        b"" => None,
        [b':', b'-', r @ ..] | [b'-', r @ ..] => Some(ParamOp::DefaultValue { word: match parse_word(ast, r, depth + 1, live, work)? { Some(w) => w, None => return Ok(None) }, check_empty: tail.first() == Some(&b':') }),
        [b':', b'=', r @ ..] | [b'=', r @ ..] => Some(ParamOp::AssignDefault { word: match parse_word(ast, r, depth + 1, live, work)? { Some(w) => w, None => return Ok(None) }, check_empty: tail.first() == Some(&b':') }),
        [b':', b'+', r @ ..] | [b'+', r @ ..] => Some(ParamOp::UseAlternative { word: match parse_word(ast, r, depth + 1, live, work)? { Some(w) => w, None => return Ok(None) }, check_empty: tail.first() == Some(&b':') }),
        [b':', b'?', r @ ..] | [b'?', r @ ..] => Some(ParamOp::ErrorIfUnset { word: if r.is_empty() { None } else { Some(match parse_word(ast, r, depth + 1, live, work)? { Some(w) => w, None => return Ok(None) }) }, check_empty: tail.first() == Some(&b':') }),
        [b'#', b'#', r @ ..] | [b'#', r @ ..] => Some(ParamOp::PatternRemoval { pattern: match parse_word(ast, r, depth + 1, live, work)? { Some(w) => w, None => return Ok(None) }, side: RemovalSide::Prefix, greedy: tail.starts_with(b"##") }),
        [b'%', b'%', r @ ..] | [b'%', r @ ..] => Some(ParamOp::PatternRemoval { pattern: match parse_word(ast, r, depth + 1, live, work)? { Some(w) => w, None => return Ok(None) }, side: RemovalSide::Suffix, greedy: tail.starts_with(b"%%") }),
        [b':', r @ ..] => {
            let (oe, ls) = split_top(r, b':');
            let offset = match arith(ast, r.get(..oe).unwrap_or(b""), live, work)? { Some(x) => x, None => return Ok(None) };
            let length = match ls { Some(s) => Some(match arith(ast, r.get(s..).unwrap_or(b""), live, work)? { Some(x) => x, None => return Ok(None) }), None => None };
            Some(ParamOp::Substring { offset, length })
        }
        [b'/', r @ ..] => {
            let (all, anchor, body) = match r { [b'/', x @ ..] => (true, None, x), [b'#', x @ ..] => (false, Some(ReplaceAnchor::Start), x), [b'%', x @ ..] => (false, Some(ReplaceAnchor::End), x), x => (false, None, x) };
            let (pe, rs) = split_top(body, b'/');
            let pattern = match parse_word(ast, body.get(..pe).unwrap_or(b""), depth + 1, live, work)? { Some(w) => w, None => return Ok(None) };
            let replacement = match rs { Some(s) => Some(match parse_word(ast, body.get(s..).unwrap_or(b""), depth + 1, live, work)? { Some(w) => w, None => return Ok(None) }), None => None };
            Some(ParamOp::PatternReplacement { pattern, replacement, all, anchor })
        }
        [c @ (b'^' | b',' | b'~'), ..] => {
            let all = tail.get(1) == Some(c);
            let direction = match c { b'^' => CaseDir::Upper, b',' => CaseDir::Lower, _ => CaseDir::Toggle };
            let r = tail.get(1 + usize::from(all)..).unwrap_or(b"");
            let pattern = if r.is_empty() { None } else { Some(match parse_word(ast, r, depth + 1, live, work)? { Some(w) => w, None => return Ok(None) }) };
            Some(ParamOp::CaseModification { direction, all, pattern })
        }
        [b'@', op @ (b'Q' | b'E' | b'P' | b'A' | b'K' | b'a' | b'k' | b'u' | b'U' | b'L')] => Some(ParamOp::Transform { operator: *op }),
        _ => Some(ParamOp::BadSubstitution { text: ast.push_bytes(inner)? }),
    };
    Ok(Some(ast.push_param(ParamExpand { parameter, key: None, op })?))
}
fn build(span: &[u8], quoted: bool, live: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Option<(Ast, WordId)>, Fail> {
    let Some(body) = span.strip_prefix(b"$") else { return Ok(None); };
    let mut ast = Ast::new_in(live);
    if quoted { step(work)?; }
    let idx = if let Some(inner) = body.strip_prefix(b"{").and_then(|b| b.strip_suffix(b"}")) {
        step(work)?;
        match parse_braced(&mut ast, inner, 0, live, work)? { Some(i) => i, None => return Ok(None) }
    } else if body.len() == 1 && b"$!-@*".contains(&body[0]) {
        let p = ast.push_bytes(body)?;
        ast.push_param(ParamExpand { parameter: p, key: None, op: None })?
    } else { return Ok(None); };
    let ps = ast.parts.len();
    ast.parts.try_push(WordPart::ParamExpand(idx))?;
    let w = if quoted {
        let dq = Span::new(ps, ast.parts.len());
        let ds = ast.parts.len();
        ast.parts.try_push(WordPart::DoubleQuoted(dq))?;
        ast.push_word(Span::new(ds, ast.parts.len()))?
    } else { ast.push_word(Span::new(ps, ast.parts.len()))? };
    Ok(Some((ast, w)))
}
/// Bytes after the dollar sign and the class of an admitted expansion.
pub(super) fn admit(rest: &[u8], quoted: bool, live: &Budget) -> Result<Option<(usize, u8)>, Fail> {
    let used = match rest.first() {
        Some(b'{') => match close(rest) { Some(n) => n, None => return Ok(None) },
        Some(b'$' | b'!' | b'-' | b'@' | b'*') => 1,
        _ => return Ok(None),
    };
    let mut span = bytes_in(b"$", live)?;
    span.try_extend_from_slice(rest.get(..used).unwrap_or(b""))?;
    let Some((ast, _)) = build(&span, quoted, live, &mut |_| Ok(()))? else { return Ok(None); };
    let assigns = span.contains(&b'=') || span.windows(2).any(|w| w == b"++" || w == b"--");
    let mut class = if ast.arith_nodes.is_empty() { 0 } else if assigns { P_UNSET | P_FATAL | P_ERR } else { P_UNSET | P_ERR };
    for pe in ast.param_expands.iter() {
        let name = ast.bytes(pe.parameter);
        if name.contains(&b'[') || matches!(name, b"FUNCNAME" | b"BASH_LINENO" | b"BASH_SOURCE") { return Ok(None); }
        if matches!(name, b"@" | b"*") { class |= P_LIST; }
        class |= match pe.op {
            Some(ParamOp::DefaultValue { .. } | ParamOp::UseAlternative { .. }) => 0,
            Some(ParamOp::AssignDefault { .. } | ParamOp::ErrorIfUnset { .. }) => P_FATAL,
            Some(ParamOp::ArrayKeys { .. }) => return Ok(None),
            Some(ParamOp::Indirection { .. } | ParamOp::VarNamePrefix { .. }) => P_LIST | P_UNSET | P_ERR,
            Some(ParamOp::BadSubstitution { .. } | ParamOp::LengthSliceError) => P_ERR,
            _ if matches!(name, b"?" | b"#" | b"@" | b"*") => 0,
            _ => P_UNSET,
        };
    }
    Ok(Some((used, class)))
}
impl Fiber {
    pub(super) fn bc_pexp(&mut self, span: &[u8], quoted: bool, split: bool, pat: bool) -> Result<Result<KBytes, KVec<Seg>>, Fail> {
        let Some((ast, w)) = build(span, quoted, &self.live, &mut |u| self.charge_work(u).map_err(drop))? else { return Err(Fail::Unsupported("invalid shell chunk")) };
        if split { return Ok(Err(self.eval_fields(&ast, Src::Word(w))?)); }
        let mut ev = self.start_level_word(&ast, Src::Word(w), false, false, if pat { LevelMode::Pattern } else { LevelMode::Scalar })?;
        self.run_sync(&ast, &mut ev)?;
        Ok(Ok(ev.take_scalar(self)))
    }
}
