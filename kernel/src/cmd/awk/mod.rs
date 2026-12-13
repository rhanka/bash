//! AWK core (spec L14a): lexer, parser and BEGIN-phase execution.
//! S1 is test-only native entry; the command registers in `awk.rs` at S4.
use crate::limits::Resolved;
use crate::mem::{Budget, KBytes, KVec, MemError};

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

// --------------------------------------------------------------------- program
// S1 AST: BEGIN blocks of literal `print` statements. Later slices grow these
// types (expressions, fields, control flow) in the same indexed-node shape.

pub(crate) enum Lit {
    Str(KBytes),
    Num(KBytes),
}

pub(crate) struct PrintStmt {
    /// One entry per comma-separated argument; each holds concatenated literals.
    args: KVec<KVec<Lit>>,
}

pub(crate) enum Stmt {
    Print(PrintStmt),
}

pub(crate) struct Program {
    begins: KVec<KVec<Stmt>>,
}

struct Parser<'a> {
    lex: lex::Lexer<'a>,
    src: &'a [u8],
    budget: &'a Budget,
    caps: &'a Caps,
    cur: Token,
    tokens: u64,
    ops: u64,
    depth: u64,
}

impl<'a> Parser<'a> {
    fn new(src: &'a [u8], budget: &'a Budget, caps: &'a Caps) -> Res<Self> {
        let mut lex = lex::Lexer::new(src, budget);
        let cur = lex.next_token().map_err(Fail::Mem)?;
        Ok(Self { lex, src, budget, caps, cur, tokens: 0, ops: 0, depth: 0 })
    }
    fn op(&mut self, n: u64) -> Res<()> {
        if self.ops.saturating_add(n) > self.caps.ops {
            return Err(Fail::Ops(self.caps.ops));
        }
        self.ops += n;
        Ok(())
    }
    /// Consumes the current token, charging the token and operation budgets first.
    fn advance(&mut self) -> Res<Token> {
        if self.tokens >= self.caps.tokens {
            return Err(Fail::Token(self.caps.tokens));
        }
        self.tokens += 1;
        self.op(1)?;
        let old = core::mem::replace(&mut self.cur, self.lex.next_token().map_err(Fail::Mem)?);
        Ok(old)
    }
    fn enter(&mut self) -> Res<()> {
        if self.depth >= self.caps.depth {
            return Err(Fail::Depth(self.caps.depth));
        }
        self.depth += 1;
        Ok(())
    }
    /// Builds `awk: <head> at line <l>:<c>`; an `Expected` head gains `, got <NAME>`
    /// and an `Unexpected token` head gains `: <NAME>` before the position.
    fn diag(&self, head: &[u8], tok: &Token) -> Fail {
        let mut out = KBytes::new_in(self.budget);
        let build = (|| {
            out.try_extend_from_slice(b"awk: ").map_err(Fail::Mem)?;
            out.try_extend_from_slice(head).map_err(Fail::Mem)?;
            if head.starts_with(b"Expected") {
                out.try_extend_from_slice(b", got ").map_err(Fail::Mem)?;
                out.try_extend_from_slice(token_name(tok).as_bytes()).map_err(Fail::Mem)?;
            } else if head.starts_with(b"Unexpected") {
                out.try_extend_from_slice(b": ").map_err(Fail::Mem)?;
                out.try_extend_from_slice(token_name(tok).as_bytes()).map_err(Fail::Mem)?;
            }
            out.try_extend_from_slice(b" at line ").map_err(Fail::Mem)?;
            push_u64(&mut out, u64::from(tok.line))?;
            out.try_push(b':').map_err(Fail::Mem)?;
            push_u64(&mut out, u64::from(tok.col))
        })();
        match build {
            Ok(()) => Fail::Diag(out),
            Err(e) => e,
        }
    }
    fn expected(&self, want: &str, tok: &Token) -> Fail {
        let mut head = [0u8; 24];
        let wh = want.as_bytes();
        head[..9].copy_from_slice(b"Expected ");
        let n = wh.len().min(head.len() - 9);
        head[9..9 + n].copy_from_slice(&wh[..n]);
        self.diag(&head[..9 + n], tok)
    }
    fn unexpected(&self, tok: &Token) -> Fail {
        self.diag(b"Unexpected token", tok)
    }
}
