//! Compact explicit-stack arithmetic parser for the `bc2` build.
//! Reuses `crate::num::parse_arith_literal` and emits `syntax::Ast` nodes directly.
use crate::fiber::syntax::{
    ident_byte, ident_start, ArithAssignOp, ArithBinOp, ArithExpr, ArithId, ArithUnaryOp,
    Ast, Error, Span, DEPTH_CAP,
};
use crate::mem::{Budget, KVec};
use crate::num::parse_arith_literal;

const BIN_TOKS: &[u8] = b"**\0<<\0>>\0<=\0>=\0==\0!=\0&&\0||\0+\0-\0*\0/\0%\0<\0>\0&\0|\0^";
const BIN_OPS: [ArithBinOp; 19] = [
    ArithBinOp::Pow, ArithBinOp::Shl, ArithBinOp::Shr, ArithBinOp::Le, ArithBinOp::Ge,
    ArithBinOp::Eq, ArithBinOp::Ne, ArithBinOp::LogAnd, ArithBinOp::LogOr,
    ArithBinOp::Add, ArithBinOp::Sub, ArithBinOp::Mul, ArithBinOp::Div, ArithBinOp::Mod,
    ArithBinOp::Lt, ArithBinOp::Gt, ArithBinOp::BitAnd, ArithBinOp::BitOr, ArithBinOp::BitXor,
];
const BIN_PRECS: [u8; 19] = [11, 8, 8, 7, 7, 6, 6, 2, 1, 9, 9, 10, 10, 10, 7, 7, 5, 3, 4];
const ASG_TOKS: &[u8] = b"<<=\0>>=\0+=\0-=\0*=\0/=\0%=\0&=\0|=\0^=\0=";
const ASG_OPS: [ArithAssignOp; 11] = [
    ArithAssignOp::Shl, ArithAssignOp::Shr, ArithAssignOp::Add, ArithAssignOp::Sub,
    ArithAssignOp::Mul, ArithAssignOp::Div, ArithAssignOp::Mod, ArithAssignOp::BitAnd,
    ArithAssignOp::BitOr, ArithAssignOp::BitXor, ArithAssignOp::Assign,
];

#[derive(Clone, Copy)]
enum Op {
    Unary(ArithUnaryOp), Bin(ArithBinOp, u8), Comma,
    Assign(ArithAssignOp, Span, Option<ArithId>, Option<Span>),
    TernQ, TernC, Paren, Nested(u8), Sub(Span, usize),
}

fn tab_match(tab: &'static [u8], rest: &[u8]) -> Option<(usize, usize)> {
    tab.split(|&b| b == 0).enumerate().find_map(|(i, t)| rest.starts_with(t).then_some((i, t.len())))
}
fn peek_assign(rest: &[u8]) -> Option<(ArithAssignOp, usize)> {
    if rest.starts_with(b"==") { return None; }
    let (i, len) = tab_match(ASG_TOKS, rest)?;
    Some((*ASG_OPS.get(i)?, len))
}
fn peek_bin(rest: &[u8]) -> Option<(ArithBinOp, u8, usize)> {
    if peek_assign(rest).is_some() || rest.starts_with(b"++") || rest.starts_with(b"--") { return None; }
    let (i, len) = tab_match(BIN_TOKS, rest)?;
    Some((*BIN_OPS.get(i)?, *BIN_PRECS.get(i)?, len))
}
fn skip_ws(src: &[u8], at: &mut usize) {
    while src.get(*at).is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n')) { *at += 1; }
}
fn syn_err(ast: &mut Ast, msg: &[u8], tok: &[u8]) -> Result<ArithId, Error> {
    let (message, error_token) = (ast.push_bytes(msg)?, ast.push_bytes(tok)?);
    Ok(ast.push_arith(ArithExpr::SyntaxError { message, error_token })?)
}
fn check_depth(depth: &mut u32, budget: &Budget) -> Result<(), Error> {
    *depth += 1;
    if *depth > DEPTH_CAP { return Err(Error::Parser { line: 1, col: 1, message: crate::util::bytes_in(b"maximum recursion depth exceeded", budget)? }); }
    Ok(())
}
fn parse_s10(s: &[u8]) -> i64 {
    let mut i = 0;
    skip_ws(s, &mut i);
    let neg = match s.get(i) { Some(b'-') => { i += 1; true } Some(b'+') => { i += 1; false } _ => false };
    let mut v = 0i64;
    while let Some(&b) = s.get(i) {
        if !b.is_ascii_digit() { break; }
        v = v.wrapping_mul(10).wrapping_add(i64::from(b - b'0'));
        i += 1;
    }
    if neg { v.wrapping_neg() } else { v }
}
fn parse_base(b: &[u8]) -> bool {
    let mut v = 0u32;
    for &c in b {
        if !c.is_ascii_digit() { return false; }
        let Some(n) = v.checked_mul(10).and_then(|x| x.checked_add(u32::from(c - b'0'))) else { return false; };
        v = n;
    }
    (2..=64).contains(&v)
}
fn parse_num(ast: &mut Ast, src: &[u8], at: &mut usize) -> Result<ArithId, Error> {
    let s = *at;
    while src.get(*at).is_some_and(|&b| b.is_ascii_alphanumeric() || b == b'_') { *at += 1; }
    let err_msg = if src.get(*at) == Some(&b'#') {
        let base_s = src.get(s..*at).unwrap_or(b"");
        *at += 1;
        let ds = *at;
        while src.get(*at).is_some_and(|&b| b.is_ascii_alphanumeric() || matches!(b, b'@' | b'_')) { *at += 1; }
        if !parse_base(base_s) || ds == *at {
            return syn_err(ast, b"invalid arithmetic base", src.get(s..*at).unwrap_or(b""));
        }
        b"value too great for base".as_slice()
    } else {
        let tok = src.get(s..*at).unwrap_or(b"");
        if let [b'0', b'x' | b'X', r @ ..] = tok {
            if r.is_empty() { return syn_err(ast, b"invalid hex constant", tok); }
            b"invalid hex constant".as_slice()
        } else if tok.len() >= 2 && tok.starts_with(b"0") {
            b"value too great for base".as_slice()
        } else {
            b"invalid number".as_slice()
        }
    };
    let tok = src.get(s..*at).unwrap_or(b"");
    let node = match parse_arith_literal(tok) {
        Ok(v) if v >= crate::num::MAX_SAFE_INT_F64 => ArithExpr::NumberOverflow,
        Ok(v) => ArithExpr::Number(v as i64),
        Err(_) => return syn_err(ast, err_msg, tok),
    };
    Ok(ast.push_arith(node)?)
}
fn root_err(ast: &mut Ast, src: &[u8], mut at: usize, err: ArithId) -> Result<ArithId, Error> {
    skip_ws(src, &mut at);
    if at < src.len() {
        return syn_err(ast, b"syntax error in expression", src.get(at..).unwrap_or(b""));
    }
    Ok(err)
}
fn pop_bin(ast: &mut Ast, vals: &mut KVec<ArithId>, op: ArithBinOp) -> Result<bool, Error> {
    let (Some(right), Some(left)) = (vals.pop(), vals.pop()) else { return Ok(false); };
    vals.try_push(ast.push_arith(ArithExpr::Binary { op, left, right })?)?;
    Ok(true)
}
fn reduce_unaries(ast: &mut Ast, ops: &mut KVec<Op>, vals: &mut KVec<ArithId>) -> Result<(), Error> {
    while let Some(Op::Unary(op)) = ops.last().copied() {
        ops.pop();
        let Some(operand) = vals.pop() else { return Ok(()); };
        vals.try_push(ast.push_arith(ArithExpr::Unary { op, operand, prefix: true })?)?;
    }
    Ok(())
}
fn reduce_bin(ast: &mut Ast, ops: &mut KVec<Op>, vals: &mut KVec<ArithId>, prec: u8, right: bool) -> Result<(), Error> {
    while let Some(Op::Bin(op, p)) = ops.last().copied() {
        if if right { p <= prec } else { p < prec } { break; }
        ops.pop();
        if !pop_bin(ast, vals, op)? { return Ok(()); }
    }
    Ok(())
}
fn reduce_expr(ast: &mut Ast, ops: &mut KVec<Op>, vals: &mut KVec<ArithId>, stop_comma: bool) -> Result<(), Error> {
    loop {
        match ops.last().copied() {
            Some(Op::Bin(op, _)) => { ops.pop(); pop_bin(ast, vals, op)?; }
            Some(Op::Assign(op, var, subscript, string_key)) => {
                ops.pop();
                let Some(value) = vals.pop() else { break; };
                vals.try_push(ast.push_arith(ArithExpr::Assign { op, var, subscript, string_key, value })?)?;
            }
            Some(Op::TernC) => {
                ops.pop();
                let (Some(alternate), Some(consequent), Some(cond)) = (vals.pop(), vals.pop(), vals.pop()) else { break; };
                vals.try_push(ast.push_arith(ArithExpr::Ternary { cond, consequent, alternate })?)?;
            }
            Some(Op::Comma) if !stop_comma => { ops.pop(); pop_bin(ast, vals, ArithBinOp::Comma)?; }
            _ => break,
        }
    }
    Ok(())
}

// Returns Ok(Some(true)) when expecting another value, Ok(Some(false)) after a primary, Ok(None) on syntax error node.
#[inline(never)]
fn step_val<'a>(ast: &mut Ast, src: &[u8], rest: &'a [u8], at: &mut usize, depth: &mut u32, ops: &mut KVec<Op>, vals: &mut KVec<ArithId>, last_tok: &mut &'a [u8], budget: &Budget) -> Result<Result<bool, ArithId>, Error> {
    let Some(&b) = rest.first() else { return Ok(Err(syn_err(ast, b"operand expected", last_tok)?)); };
    match b {
        b'+' | b'-' | b'!' | b'~' => {
            let (op, len) = match rest {
                [b'+', b'+', ..] => (ArithUnaryOp::Inc, 2), [b'-', b'-', ..] => (ArithUnaryOp::Dec, 2),
                [b'+', ..] => (ArithUnaryOp::Pos, 1), [b'-', ..] => (ArithUnaryOp::Neg, 1),
                [b'!', ..] => (ArithUnaryOp::LogNot, 1), _ => (ArithUnaryOp::BitNot, 1),
            };
            *last_tok = rest.get(..len).unwrap_or(b"");
            ops.try_push(Op::Unary(op))?; *at += len; return Ok(Ok(true));
        }
        b'(' => { check_depth(depth, budget)?; ops.try_push(Op::Paren)?; *at += 1; return Ok(Ok(true)); }
        b'\'' => {
            let Some(rel) = rest.get(1..).and_then(|r| r.iter().position(|&c| c == b'\'')) else { return Ok(Err(syn_err(ast, b"unclosed single quote", rest)?)); };
            let raw = rest.get(1..1 + rel).unwrap_or(b"");
            let content = ast.push_bytes(raw)?;
            vals.try_push(ast.push_arith(ArithExpr::SingleQuote { content, value: parse_s10(raw) })?)?;
            *at += 2 + rel;
        }
        b'$' if rest.starts_with(b"$((") || rest.starts_with(b"$[") => {
            check_depth(depth, budget)?;
            let close = if rest.starts_with(b"$((") { b')' } else { b']' };
            ops.try_push(Op::Nested(close))?; *at += if close == b')' { 3 } else { 2 }; return Ok(Ok(true));
        }
        b'$' if rest.starts_with(b"${") => {
            let Some(rel) = rest.get(2..).and_then(|r| r.iter().position(|&c| c == b'}')) else { return Ok(Err(syn_err(ast, b"bad substitution", rest)?)); };
            let sp = ast.push_bytes(rest.get(2..2 + rel).unwrap_or(b""))?;
            vals.try_push(ast.push_arith(ArithExpr::BracedExp(sp))?)?; *at += 3 + rel;
        }
        b'$' => match rest.get(1).copied() {
            Some(c) if ident_start(c) => {
                let mut e = *at + 2;
                while src.get(e).is_some_and(|&x| ident_byte(x)) { e += 1; }
                let name = ast.push_bytes(src.get(*at + 1..e).unwrap_or(b""))?;
                vals.try_push(ast.push_arith(ArithExpr::Var { name, has_dollar: true })?)?; *at = e;
            }
            Some(b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-' | b'0'..=b'9') => {
                let name = ast.push_bytes(rest.get(1..2).unwrap_or(b""))?;
                vals.try_push(ast.push_arith(ArithExpr::SpecialVar { name })?)?; *at += 2;
            }
            _ => return Ok(Err(syn_err(ast, b"operand expected", rest)?)),
        },
        c if c.is_ascii_digit() => {
            let id = parse_num(ast, src, at)?;
            if matches!(ast.arith_nodes.get(id.0 as usize), Some(ArithExpr::SyntaxError { .. })) { return Ok(Err(id)); }
            vals.try_push(id)?;
        }
        c if ident_start(c) => {
            let s = *at; *at += 1;
            while src.get(*at).is_some_and(|&x| ident_byte(x)) { *at += 1; }
            let name = ast.push_bytes(src.get(s..*at).unwrap_or(b""))?;
            skip_ws(src, at);
            if src.get(*at) == Some(&b'[') {
                let ins = *at + 1;
                if let Some(&q @ (b'\'' | b'"')) = src.get(ins) {
                    if let Some(rel) = src.get(ins + 1..).and_then(|r| r.iter().position(|&x| x == q)) {
                        let mut k = ins + 2 + rel;
                        skip_ws(src, &mut k);
                        if src.get(k) == Some(&b']') {
                            let ks = ast.push_bytes(src.get(ins..ins + 2 + rel).unwrap_or(b""))?;
                            vals.try_push(ast.push_arith(ArithExpr::ArrayElement { array: name, index: None, string_key: Some(ks) })?)?;
                            *at = k + 1; return Ok(Ok(false));
                        }
                    }
                }
                check_depth(depth, budget)?; ops.try_push(Op::Sub(name, ins))?; *at += 1; return Ok(Ok(true));
            }
            vals.try_push(ast.push_arith(ArithExpr::Var { name, has_dollar: false })?)?;
        }
        _ => return Ok(Err(syn_err(ast, b"operand expected", rest)?)),
    }
    Ok(Ok(false))
}

/// Parses an arithmetic expression into an existing `Ast` without `syntax::parser`.
pub(super) fn parse_into(ast: &mut Ast, src: &[u8], budget: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<ArithId, Error> {
    let (mut ops, mut vals) = (KVec::<Op>::new_in(budget), KVec::<ArithId>::new_in(budget));
    let (mut at, mut depth, mut expect_val, mut last_tok) = (0usize, 0u32, true, b"".as_slice());
    skip_ws(src, &mut at);
    if at >= src.len() { return Ok(ast.push_arith(ArithExpr::Number(0))?); }
    loop {
        skip_ws(src, &mut at);
        let rest = src.get(at..).unwrap_or(b"");
        if expect_val {
            work(1).map_err(|()| Error::Work)?;
            match step_val(ast, src, rest, &mut at, &mut depth, &mut ops, &mut vals, &mut last_tok, budget)? {
                Ok(ev) => { expect_val = ev; continue; }
                Err(id) => return root_err(ast, src, at, id),
            }
        }
        if rest.starts_with(b"++") || rest.starts_with(b"--") {
            work(1).map_err(|()| Error::Work)?;
            let op = if rest.starts_with(b"++") { ArithUnaryOp::Inc } else { ArithUnaryOp::Dec };
            if let Some(operand) = vals.pop() { vals.try_push(ast.push_arith(ArithExpr::Unary { op, operand, prefix: false })?)?; }
            at += 2; continue;
        }
        if rest.first() == Some(&b'[') {
            let err = match vals.last().and_then(|id| ast.arith_nodes.get(id.0 as usize).copied()) {
                Some(ArithExpr::ArrayElement { array, index: Some(index), .. }) => ArithExpr::DoubleSubscript { array, index },
                _ => ArithExpr::NumberSubscript { number: Span::empty(), error_token: ast.push_bytes(rest)? },
            };
            return Ok(ast.push_arith(err)?);
        }
        reduce_unaries(ast, &mut ops, &mut vals)?;
        match rest.first().copied() {
            None => {
                reduce_expr(ast, &mut ops, &mut vals, false)?;
                if let Some(top) = ops.last() {
                    let msg = if matches!(top, Op::TernQ) { b"`:' expected for conditional expression".as_slice() } else { b"missing `)'".as_slice() };
                    return syn_err(ast, msg, b"");
                }
                return Ok(match vals.pop() { Some(id) => id, None => ast.push_arith(ArithExpr::Number(0))? });
            }
            Some(b')') => {
                reduce_expr(ast, &mut ops, &mut vals, false)?;
                let nested = match ops.pop() {
                    Some(Op::Paren) => { depth = depth.saturating_sub(1); at += 1; false }
                    Some(Op::Nested(b')')) if rest.get(1) == Some(&b')') => { depth = depth.saturating_sub(1); at += 2; true }
                    Some(Op::TernQ) => { let e = syn_err(ast, b"`:' expected for conditional expression", rest)?; return root_err(ast, src, at, e); }
                    _ => return syn_err(ast, b"syntax error in expression", rest),
                };
                if let Some(id) = vals.pop() { vals.try_push(ast.push_arith(if nested { ArithExpr::Nested(id) } else { ArithExpr::Group(id) })?)?; }
            }
            Some(b']') => {
                reduce_expr(ast, &mut ops, &mut vals, false)?;
                match ops.pop() {
                    Some(Op::Sub(array, ins)) => {
                        depth = depth.saturating_sub(1);
                        let index = vals.pop();
                        let string_key = Some(ast.push_bytes(src.get(ins..at).unwrap_or(b"").trim_ascii())?);
                        vals.try_push(ast.push_arith(ArithExpr::ArrayElement { array, index, string_key })?)?; at += 1;
                    }
                    Some(Op::Nested(b']')) => {
                        depth = depth.saturating_sub(1);
                        if let Some(id) = vals.pop() { vals.try_push(ast.push_arith(ArithExpr::Nested(id))?)?; } at += 1;
                    }
                    _ => return syn_err(ast, b"syntax error in expression", rest),
                }
            }
            Some(b'?') => { reduce_bin(ast, &mut ops, &mut vals, 0, false)?; work(1).map_err(|()| Error::Work)?; ops.try_push(Op::TernQ)?; last_tok = b""; at += 1; expect_val = true; }
            Some(b':') => {
                reduce_expr(ast, &mut ops, &mut vals, false)?;
                if !matches!(ops.pop(), Some(Op::TernQ)) { return syn_err(ast, b"syntax error in expression", rest); }
                ops.try_push(Op::TernC)?; last_tok = b""; at += 1; expect_val = true;
            }
            Some(b',') => { reduce_expr(ast, &mut ops, &mut vals, true)?; work(1).map_err(|()| Error::Work)?; ops.try_push(Op::Comma)?; last_tok = b","; at += 1; expect_val = true; }
            _ => {
                if let Some((op, len)) = peek_assign(rest) {
                    if matches!(ops.last(), Some(Op::Bin(..) | Op::TernC)) {
                        return syn_err(ast, b"syntax error in expression", rest);
                    }
                    let Some(lhs) = vals.pop() else { return syn_err(ast, b"syntax error in expression", rest); };
                    let (v, s, k) = match ast.arith_nodes.get(lhs.0 as usize).copied() {
                        Some(ArithExpr::Var { name, has_dollar: false }) => (name, None, None),
                        Some(ArithExpr::ArrayElement { array, index, string_key }) => (array, index, string_key),
                        _ => return syn_err(ast, b"syntax error in expression", rest),
                    };
                    work(1).map_err(|()| Error::Work)?;
                    last_tok = rest.get(..len).unwrap_or(b"");
                    ops.try_push(Op::Assign(op, v, s, k))?; at += len; expect_val = true;
                } else if let Some((op, prec, len)) = peek_bin(rest) {
                    reduce_bin(ast, &mut ops, &mut vals, prec, op == ArithBinOp::Pow)?;
                    work(1).map_err(|()| Error::Work)?;
                    last_tok = rest.get(..len).unwrap_or(b"");
                    ops.try_push(Op::Bin(op, prec))?; at += len; expect_val = true;
                } else { return syn_err(ast, b"syntax error in expression", rest); }
            }
        }
    }
}

/// Parses a standalone arithmetic expression into `(Ast, ArithId)`.
pub(in crate::fiber) fn parse(src: &[u8], budget: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<(Ast, ArithId), Error> {
    let mut ast = Ast::new_in(budget);
    let id = parse_into(&mut ast, src, budget, work)?;
    Ok((ast, id))
}
