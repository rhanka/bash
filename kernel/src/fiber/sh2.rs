// Spike C0 (SZ 6.4 BR78): bytecode + resumable dispatch. A: simple/pipe/list/if/while/for/assign/$name/quoting/$. B: + $( ) > >> < ${n:-w} $((a+b)) [[ == ]] echo -n -e -E.
use crate::mem::{Budget, KBytes, KVec, MemError};
extern crate alloc;
use alloc::vec::Vec;
use alloc::borrow::ToOwned;
pub struct ShErr(pub u16);
pub const E_BUDGET: u16 = 1;
pub const E_DEPTH: u16 = 2;
pub const E_WORK: u16 = 3;
pub const E_SYNTAX: u16 = 4;
pub const E_UNSUPPORTED: u16 = 5;
pub const E_SUBST: u16 = 6;
impl From<MemError> for ShErr {
    fn from(_: MemError) -> Self { ShErr(E_BUDGET) }
}
pub type ShRes<T> = Result<T, ShErr>;
const MAX_DEPTH: usize = 64;
const MAX_WORK: u64 = 1 << 20;
const MAX_SRC: usize = 1 << 20;
pub const OP_STR: u8 = 1;
pub const OP_VAR: u8 = 2;
pub const OP_SET: u8 = 3;
pub const OP_CALL: u8 = 4;
pub const OP_JMP: u8 = 5;
pub const OP_JZ: u8 = 6;
pub const OP_JNZ: u8 = 7;
pub const OP_SUBST: u8 = 8;
pub const OP_REDIR: u8 = 9;
pub const OP_PARAM_DEF: u8 = 10;
pub const OP_ARITH: u8 = 11;
pub const OP_COND_EQ: u8 = 12;
pub const OP_PIPE0: u8 = 13;
pub const OP_HALT: u8 = 15;
pub const OP_NOT: u8 = 16;
fn err(e: u16) -> ShErr { ShErr(e) }
fn at(s: &[u8], i: usize) -> ShRes<u8> { s.get(i).copied().ok_or(err(E_SYNTAX)) }
fn atn(s: &[u8], i: usize) -> u8 { match s.get(i) { Some(v) => *v, None => 0 } }
fn sl(s: &[u8], a: usize, b: usize) -> ShRes<&[u8]> { s.get(a..b).ok_or(err(E_SYNTAX)) }
fn work_ok(w: &mut u64, n: u64) -> ShRes<()> {
    match w.checked_add(n) { Some(v) if v <= MAX_WORK => { *w = v; Ok(()) } _ => Err(err(E_WORK)) }
}
fn idx32(v: usize) -> ShRes<u32> { if v > u32::MAX as usize { Err(err(E_WORK)) } else { Ok(v as u32) } }
fn nx(i: usize) -> ShRes<usize> { i.checked_add(1).ok_or(err(E_WORK)) }
pub const T_WORD: u8 = 1;
pub const T_SEMI: u8 = 2;
pub const T_NEWLINE: u8 = 3;
pub const T_AND: u8 = 4;
pub const T_OR: u8 = 5;
pub const T_PIPE: u8 = 6;
pub const T_BANG: u8 = 7;
pub const T_IF: u8 = 8;
pub const T_THEN: u8 = 9;
pub const T_ELSE: u8 = 10;
pub const T_ELIF: u8 = 11;
pub const T_FI: u8 = 12;
pub const T_WHILE: u8 = 13;
pub const T_DO: u8 = 14;
pub const T_DONE: u8 = 15;
pub const T_FOR: u8 = 16;
pub const T_IN: u8 = 17;
pub const T_EOF: u8 = 18;
struct Tok { kind: u8, s: u32, e: u32 }
fn kw_id(w: &[u8]) -> u8 {
    match w {
        b"if" => T_IF, b"then" => T_THEN, b"else" => T_ELSE, b"elif" => T_ELIF, b"fi" => T_FI,
        b"while" => T_WHILE, b"do" => T_DO, b"done" => T_DONE, b"for" => T_FOR, b"in" => T_IN, _ => T_WORD,
    }
}
fn lex(src: &[u8], budget: &Budget, work: &mut u64) -> ShRes<KVec<Tok>> {
    if src.len() > MAX_SRC { return Err(err(E_WORK)); }
    let mut t: KVec<Tok> = KVec::new_in(budget);
    let mut i = 0usize;
    let n = src.len();
    let mut ls = true;
    while i < n {
        work_ok(work, 1)?;
        let b = at(src, i)?;
        if b == b' ' || b == b'\t' || b == b'\r' { i = nx(i)?; continue; }
        if b == b'#' && ls {
            while i < n && at(src, i)? != b'\n' { i = nx(i)?; }
            continue;
        }
        ls = false;
        if b == b'\n' { let s = idx32(i)?; i = nx(i)?; t.try_push(Tok { kind: T_NEWLINE, s, e: s })?; ls = true; continue; }
        if b == b';' { let s = idx32(i)?; i = nx(i)?; t.try_push(Tok { kind: T_SEMI, s, e: s })?; continue; }
        if b == b'|' {
            let s = idx32(i)?;
            if sx(src, i, 1) == b'|' { t.try_push(Tok { kind: T_OR, s, e: s })?; i = i.checked_add(2).ok_or(err(E_WORK))?; }
            else { t.try_push(Tok { kind: T_PIPE, s, e: s })?; i = nx(i)?; }
            continue;
        }
        if b == b'&' {
            let s = idx32(i)?;
            if sx(src, i, 1) == b'&' { t.try_push(Tok { kind: T_AND, s, e: s })?; i = i.checked_add(2).ok_or(err(E_WORK))?; continue; }
            return Err(err(E_SYNTAX));
        }
        if b == b'!' {
            let p = sx(src, i, 1);
            if p == 0 || p == b' ' || p == b'\t' || p == b'\n' { let s = idx32(i)?; t.try_push(Tok { kind: T_BANG, s, e: s })?; i = nx(i)?; continue; }
        }
        let st = i;
        while i < n {
            work_ok(work, 1)?;
            let c = at(src, i)?;
            if c == b'$' && (sx(src, i, 1) == b'(' || sx(src, i, 1) == b'{') {
                let open = sx(src, i, 1);
                let close: u8 = if open == b'(' { b')' } else { b'}' };
                i = i.checked_add(2).ok_or(err(E_WORK))?;
                let mut d: usize = 1;
                while i < n && d > 0 {
                    work_ok(work, 1)?;
                    let e = at(src, i)?;
                    if e == open && open == b'(' { d = d.checked_add(1).ok_or(err(E_WORK))?; }
                    else if e == close { d = d.checked_sub(1).ok_or(err(E_WORK))?; }
                    else if e == b'\'' {
                        i = nx(i)?;
                        while i < n && at(src, i)? != b'\'' { i = nx(i)?; }
                    } else if e == b'"' {
                        i = nx(i)?;
                        while i < n && at(src, i)? != b'"' { i = nx(i)?; }
                    }
                    i = nx(i)?;
                }
                if d != 0 { return Err(err(E_SYNTAX)); }
                continue;
            }
            if c == b' ' || c == b'\t' || c == b'\r' || c == b'\n' || c == b';' || c == b'|' || c == b'&' { break; }
            if c == b'\\' { i = i.checked_add(2).ok_or(err(E_WORK))?; continue; }
            if c == b'\'' {
                i = nx(i)?; let mut ok = false;
                while i < n { if at(src, i)? == b'\'' { ok = true; i = nx(i)?; break; } i = nx(i)?; }
                if !ok { return Err(err(E_SYNTAX)); }
                continue;
            }
            if c == b'"' {
                i = nx(i)?; let mut ok = false;
                while i < n {
                    let d = at(src, i)?;
                    if d == b'"' { ok = true; i = nx(i)?; break; }
                    if d == b'\\' { i = i.checked_add(2).ok_or(err(E_WORK))?; continue; }
