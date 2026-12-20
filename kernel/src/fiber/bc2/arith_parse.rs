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
    TernQ, TernC, Paren, Nested(u8), Sub(Span),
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
fn parse_num(ast: &mut Ast, src: &[u8], at: &mut usize) -> Result<ArithId, Error> {
    let s = *at;
    while src.get(*at).is_some_and(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'#' | b'@')) { *at += 1; }
    let tok = src.get(s..*at).unwrap_or(b"");
    let node = match parse_arith_literal(tok) {
        Ok(v) if v >= crate::num::MAX_SAFE_INT_F64 => ArithExpr::NumberOverflow,
        Ok(v) => ArithExpr::Number(v as i64),
        Err(crate::num::ArithNumError::ValueTooGreatForBase) => return syn_err(ast, b"value too great for base", tok),
        Err(_) => return syn_err(ast, b"syntax error: invalid arithmetic operator", tok),
    };
    Ok(ast.push_arith(node)?)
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
