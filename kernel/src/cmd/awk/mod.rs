//! AWK core (spec L14a): lexer, parser and BEGIN-phase execution.
//! S1 is test-only native entry; the command registers in `awk.rs` at S4.
use crate::limits::Resolved;
use crate::mem::{Budget, KBytes, MemError};

pub(crate) mod lex;

use lex::Token;

/// Parser budgets of section 5.8, read from the limit table by index:
/// 14 `maxAwkParserTokens`, 15 `maxAwkParserDepth`, 16 `maxAwkParserOperations`.
#[derive(Clone, Copy)]
pub(crate) struct Caps {
    pub tokens: u64,
    pub depth: u64,
    pub ops: u64,
}

impl Caps {
    pub(crate) fn from_limits(lim: &Resolved) -> Self {
        Self { tokens: lim.vals[14], depth: lim.vals[15], ops: lim.vals[16] }
    }
    pub(crate) fn roomy() -> Self {
        Self { tokens: u64::MAX, depth: u64::MAX, ops: u64::MAX }
    }
}

/// A parse failure: a diagnostic line, or a parser budget with its cap value.
pub(crate) enum Fail {
    Diag(KBytes),
    Token(u64),
    Depth(u64),
    Ops(u64),
    Mem(MemError),
}

type Res<T> = Result<T, Fail>;

fn push_u64(out: &mut KBytes, mut n: u64) -> Res<()> {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.try_extend_from_slice(&buf[i..]).map_err(Fail::Mem)
}

/// The exact stderr line (with its LF) for a failure, per sections 5.2 and 5.8.
pub(crate) fn fail_line(budget: &Budget, fail: &Fail) -> Res<KBytes> {
    let mut out = KBytes::new_in(budget);
    let map = |r: Result<(), MemError>| r.map_err(Fail::Mem);
    match fail {
        Fail::Diag(text) => {
            map(out.try_extend_from_slice(text))?;
        }
        Fail::Token(cap) => {
            map(out.try_extend_from_slice(b"bash: awk: token limit exceeded ("))?;
            push_u64(&mut out, *cap)?;
            map(out.try_push(b')'))?;
        }
        Fail::Depth(cap) => {
            map(out.try_extend_from_slice(b"bash: awk: parser depth limit exceeded ("))?;
            push_u64(&mut out, *cap)?;
            map(out.try_push(b')'))?;
        }
        Fail::Ops(cap) => {
            map(out.try_extend_from_slice(b"bash: awk: parser operation limit exceeded ("))?;
            push_u64(&mut out, *cap)?;
            map(out.try_push(b')'))?;
        }
        Fail::Mem(e) => return Err(Fail::Mem(*e)),
    }
    map(out.try_push(b'\n'))?;
    Ok(out)
}

fn status(fail: &Fail) -> i32 {
    match fail {
        Fail::Diag(_) => 1,
        Fail::Mem(_) => 1,
        _ => 126,
    }
}

pub(crate) fn token_name(tok: &Token) -> &str {
    use lex::Kind::*;
    match tok.kind {
        Eof => "EOF", Newline => "NEWLINE", Semicolon => "SEMICOLON", LBrace => "LBRACE",
        RBrace => "RBRACE", LParen => "LPAREN", RParen => "RPAREN", Comma => "COMMA",
        Begin => "BEGIN", End => "END", Print => "PRINT", Printf => "PRINTF",
        Name => "NAME", Number => "NUMBER", Str => "STRING", Other => "OTHER",
    }
}
