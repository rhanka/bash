//! AWK core (spec L14a): lexer, parser, rule phases, fields and regex.
//! S1-S3 are test-only native entries; the command registers in `awk.rs` at S4.
use crate::limits::Resolved;
use crate::mem::{Budget, KBytes, KVec, MemError};

pub(crate) mod eval;
pub(crate) mod lex;
mod regex;
mod regex_tbl;

use crate::num::parse_f64_prefix;
use crate::util::bytes_in;
use lex::Token;

pub(crate) const VAR_OFS: usize = 0; pub(crate) const VAR_ORS: usize = 1; pub(crate) const VAR_OFMT: usize = 2;
pub(crate) const VAR_FS: usize = 3; pub(crate) const VAR_SUBSEP: usize = 4; pub(crate) const VAR_RSTART: usize = 5;
pub(crate) const VAR_RLENGTH: usize = 6; pub(crate) const VAR_ARGC: usize = 7; pub(crate) const VAR_NR: usize = 8;
pub(crate) const VAR_FNR: usize = 9; pub(crate) const VAR_NF: usize = 10; pub(crate) const VAR_FILENAME: usize = 11;

/// Parser budgets of section 5.8, read from the limit table by index:
/// 14 `maxAwkParserTokens`, 15 `maxAwkParserDepth`, 16 `maxAwkParserOperations`.
#[derive(Clone, Copy, Debug)]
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
        RBrace => "RBRACE", LParen => "LPAREN", RParen => "RPAREN", LBracket => "LBRACKET",
        RBracket => "RBRACKET", Comma => "COMMA",
        Begin => "BEGIN", End => "END", Print => "PRINT", Printf => "PRINTF",
        Name => "NAME", Number => "NUMBER", Str => "STRING", Regex => "REGEX", Other => "OTHER",
        Dollar => "DOLLAR", Match => "MATCH", NotMatch => "NOT_MATCH",
        Plus => "PLUS", Minus => "MINUS", Star => "MULTIPLY", Slash => "DIVIDE",
        Percent => "MODULO", Caret | StarStar => "POWER", Inc => "INCREMENT", Dec => "DECREMENT",
        Assign => "ASSIGN", PlusEq => "PLUS_ASSIGN", MinusEq => "MINUS_ASSIGN",
        StarEq => "MUL_ASSIGN", SlashEq => "DIV_ASSIGN", PercentEq => "MOD_ASSIGN",
        CaretEq => "POW_ASSIGN", Lt => "LT", Le => "LE", Eq => "EQ", Ne => "NE",
        Ge => "GE", Gt => "GT", And => "AND", Or => "OR", Not => "NOT",
        Question => "QUESTION", Colon => "COLON",
    }
}

// --------------------------------------------------------------------- program
// Compact indexed AST nodes (`Expr` and `Stmt` are Copy; strings and var names
// live in flat arenas on `Program`).

#[derive(Clone, Copy)]
pub(crate) enum UnOp { Plus, Neg, Not }

#[derive(Clone, Copy)]
pub(crate) enum BinOp {
    Add, Sub, Mul, Div, Mod, Pow, Concat,
    Lt, Le, Eq, Ne, Ge, Gt, Match, NotMatch, And, Or,
}

#[derive(Clone, Copy)]
pub(crate) enum AssignOp { Eq, Bin(BinOp) }

#[derive(Clone, Copy)]
pub(crate) enum LValue { Var(u32), Field(u32) }

#[derive(Clone, Copy)]
pub(crate) enum Expr {
    Uninit,
    Num(f64),
    Str(u32),
    Regex(u32),
    Var(u32),
    Field(u32),
    Unary(UnOp, u32),
    Binary(BinOp, u32, u32),
    Ternary(u32, u32, u32),
    Assign(AssignOp, LValue, u32),
    Inc(LValue, bool, bool),
    Comma(u32, u32),
}

#[derive(Clone, Copy)]
pub(crate) enum Stmt {
    Expr(u32),
    Print(u32, u16),
}

#[derive(Clone, Copy)]
pub(crate) enum Pat { All, Expr(u32), Range(u32, u32) }

#[derive(Clone, Copy)]
pub(crate) struct Rule { pub pat: Pat, pub action: Option<(u32, u16)> }

pub(crate) struct Program {
    pub vars: KVec<KBytes>,
    pub strs: KVec<KBytes>,
    pub regexes: KVec<KBytes>,
    pub exprs: KVec<Expr>,
    pub print_args: KVec<u32>,
    pub stmts: KVec<Stmt>,
    pub begins: KVec<(u32, u16)>,
    pub rules: KVec<Rule>,
    pub ends: KVec<(u32, u16)>,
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
    rec: u16,
    prog: Program,
}

impl<'a> Parser<'a> {
    fn new(src: &'a [u8], budget: &'a Budget, caps: &'a Caps) -> Res<Self> {
        let mut lex = lex::Lexer::new(src, budget);
        let cur = lex.next_token().map_err(Fail::Mem)?;
        let mut vars = KVec::new_in(budget);
        for name in [
            b"OFS".as_slice(), b"ORS".as_slice(), b"OFMT".as_slice(), b"FS".as_slice(),
            b"SUBSEP".as_slice(), b"RSTART".as_slice(), b"RLENGTH".as_slice(),
            b"ARGC".as_slice(), b"NR".as_slice(), b"FNR".as_slice(), b"NF".as_slice(),
            b"FILENAME".as_slice(),
        ] {
            vars.try_push(bytes_in(name, budget).map_err(Fail::Mem)?).map_err(Fail::Mem)?;
        }
        let prog = Program {
            vars,
            strs: KVec::new_in(budget),
            regexes: KVec::new_in(budget),
            exprs: KVec::new_in(budget),
            print_args: KVec::new_in(budget),
            stmts: KVec::new_in(budget),
            begins: KVec::new_in(budget),
            rules: KVec::new_in(budget),
            ends: KVec::new_in(budget),
        };
        Ok(Self { lex, src, budget, caps, cur, tokens: 0, ops: 0, depth: 0, rec: 0, prog })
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
    fn static_diag(&self, msg: &[u8]) -> Fail {
        match bytes_in(msg, self.budget) {
            Ok(b) => Fail::Diag(b),
            Err(e) => Fail::Mem(e),
        }
    }
    fn push_expr(&mut self, e: Expr) -> Res<u32> {
        let idx = u32::try_from(self.prog.exprs.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
        self.prog.exprs.try_push(e).map_err(Fail::Mem)?;
        Ok(idx)
    }
    fn intern_var(&mut self, span: (usize, usize)) -> Res<u32> {
        let name = &self.src[span.0..span.1];
        if let Some(pos) = self.prog.vars.iter().position(|v| v.as_slice() == name) {
            return u32::try_from(pos).map_err(|_| Fail::Mem(MemError::Overflow));
        }
        let idx = u32::try_from(self.prog.vars.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
        self.prog.vars.try_push(bytes_in(name, self.budget).map_err(Fail::Mem)?).map_err(Fail::Mem)?;
        Ok(idx)
    }
    fn lvalue(&self, id: u32) -> Option<LValue> {
        match self.prog.exprs.get(id as usize) {
            Some(Expr::Var(vid)) => Some(LValue::Var(*vid)),
            Some(Expr::Field(inner)) => Some(LValue::Field(*inner)),
            _ => None,
        }
    }
    fn skip_newlines(&mut self) -> Res<()> {
        while self.cur.is(lex::Kind::Newline) {
            self.advance()?;
            self.op(1)?;
        }
        Ok(())
    }
    /// Parses a whole AWK program: BEGIN rules, pattern/action rules, and END rules.
    fn program(&mut self) -> Res<()> {
        use lex::Kind::*;
        loop {
            while matches!(self.cur.kind, Newline | Semicolon) { self.advance()?; self.op(1)?; }
            match self.cur.kind {
                Eof => { self.advance()?; return Ok(()); }
                Begin => {
                    self.advance()?; self.op(1)?; self.skip_newlines()?;
                    let block = self.block()?;
                    self.prog.begins.try_push(block).map_err(Fail::Mem)?;
                }
                End => {
                    self.advance()?; self.op(1)?; self.skip_newlines()?;
                    let block = if self.cur.is(LBrace) { self.block()? } else {
                        let start = u32::try_from(self.prog.stmts.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
                        self.prog.stmts.try_push(Stmt::Print(0, 0)).map_err(Fail::Mem)?;
                        (start, 1)
                    };
                    self.prog.ends.try_push(block).map_err(Fail::Mem)?;
                }
                LBrace => {
                    let block = self.block()?;
                    self.prog.rules.try_push(Rule { pat: Pat::All, action: Some(block) }).map_err(Fail::Mem)?;
                }
                _ => {
                    let p1 = self.parse_expr(0, false)?;
                    let pat = if self.cur.is(Comma) { self.advance()?; self.skip_newlines()?; Pat::Range(p1, self.parse_expr(0, false)?) } else { Pat::Expr(p1) };
                    self.skip_newlines()?;
                    let action = if self.cur.is(LBrace) { Some(self.block()?) } else { None };
                    self.prog.rules.try_push(Rule { pat, action }).map_err(Fail::Mem)?;
                }
            }
        }
    }
    fn block(&mut self) -> Res<(u32, u16)> {
        use lex::Kind::*;
        if !self.cur.is(LBrace) {
            return Err(self.unexpected(&self.cur));
        }
        self.enter()?;
        self.advance()?;
        self.op(1)?;
        let start = u32::try_from(self.prog.stmts.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
        let mut count = 0u16;
        loop {
            while matches!(self.cur.kind, Newline | Semicolon) {
                self.advance()?;
                self.op(1)?;
            }
            match self.cur.kind {
                RBrace => {
                    self.advance()?;
                    self.op(1)?;
                    self.depth -= 1;
                    return Ok((start, count));
                }
                Eof => return Err(self.expected("RBRACE", &self.cur)),
                _ => {
                    let stmt = self.stmt()?;
                    self.prog.stmts.try_push(stmt).map_err(Fail::Mem)?;
                    count = count.checked_add(1).ok_or(Fail::Mem(MemError::Overflow))?;
                }
            }
        }
    }
    fn stmt(&mut self) -> Res<Stmt> {
        if self.cur.is(lex::Kind::Print) {
            return self.print_stmt();
        }
        Ok(Stmt::Expr(self.parse_expr(0, false)?))
    }
    fn print_stmt(&mut self) -> Res<Stmt> {
        use lex::Kind::*;
        self.advance()?;
        self.op(1)?;
        let start = u32::try_from(self.prog.print_args.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
        let mut count = 0u16;
        if !matches!(self.cur.kind, Newline | Semicolon | RBrace | Eof) {
            loop {
                let e = self.parse_expr(0, true)?;
                self.prog.print_args.try_push(e).map_err(Fail::Mem)?;
                count = count.checked_add(1).ok_or(Fail::Mem(MemError::Overflow))?;
                if self.cur.is(Comma) {
                    self.advance()?;
                    self.skip_newlines()?;
                    continue;
                }
                break;
            }
        }
        self.op(1)?;
        Ok(Stmt::Print(start, count))
    }
    fn parse_expr(&mut self, min_bp: u8, in_print: bool) -> Res<u32> {
        if self.rec >= 512 {
            return Err(Fail::Depth(self.caps.depth));
        }
        self.rec += 1;
        let res = self.parse_expr_inner(min_bp, in_print);
        self.rec -= 1;
        res
    }
    /// The `$` operand: one bounded primary continuation, charged to the depth
    /// and stack guards before it is pushed (section 5.8).
    fn field_operand(&mut self) -> Res<u32> {
        if self.rec >= 512 {
            return Err(Fail::Depth(self.caps.depth));
        }
        self.enter()?;
        self.rec += 1;
        let res = self.parse_primary();
        self.rec -= 1;
        self.depth -= 1;
        res
    }
    fn parse_expr_inner(&mut self, min_bp: u8, in_print: bool) -> Res<u32> {
        use lex::Kind::*;
        let mut lhs = if min_bp < 21 && matches!(self.cur.kind, Plus | Minus | Not | Inc | Dec) {
            let k = self.cur.kind;
            self.advance()?;
            let rhs = self.parse_expr(19, in_print)?;
            match k {
                Plus => self.push_expr(Expr::Unary(UnOp::Plus, rhs))?,
                Minus => self.push_expr(Expr::Unary(UnOp::Neg, rhs))?,
                Not => self.push_expr(Expr::Unary(UnOp::Not, rhs))?,
                _ => match self.lvalue(rhs) {
                    Some(lv) => self.push_expr(Expr::Inc(lv, k == Inc, false))?,
                    None => {
                        let u = if k == Inc { UnOp::Plus } else { UnOp::Neg };
                        let inner = self.push_expr(Expr::Unary(u, rhs))?;
                        self.push_expr(Expr::Unary(u, inner))?
                    }
                },
            }
        } else {
            self.parse_primary()?
        };
        loop {
            if matches!(self.cur.kind, Inc | Dec) {
                if 23 < min_bp { break; }
                let Some(lv) = self.lvalue(lhs) else {
                    return Err(self.static_diag(b"awk: Invalid increment operand"));
                };
                let is_inc = self.cur.is(Inc);
                self.advance()?;
                lhs = self.push_expr(Expr::Inc(lv, is_inc, true))?;
                continue;
            }
            if self.cur.is(Question) {
                if 4 < min_bp { break; }
                self.advance()?;
                self.skip_newlines()?;
                let t = self.parse_expr(1, in_print)?;
                if !self.cur.is(Colon) {
                    return Err(self.expected("COLON", &self.cur));
                }
                self.advance()?;
                self.skip_newlines()?;
                let e = self.parse_expr(3, in_print)?;
                lhs = self.push_expr(Expr::Ternary(lhs, t, e))?;
                continue;
            }
            if let Some(op) = assign_op(self.cur.kind) {
                if 2 < min_bp { break; }
                let Some(lv) = self.lvalue(lhs) else {
                    return Err(self.static_diag(b"awk: Invalid assignment target"));
                };
                self.advance()?;
                let rhs = self.parse_expr(1, in_print)?;
                lhs = self.push_expr(Expr::Assign(op, lv, rhs))?;
                continue;
            }
            if let Some((op, l_bp, r_bp, skip_nl)) = infix_bin(self.cur.kind, in_print) {
                if l_bp < min_bp { break; }
                self.advance()?;
                if skip_nl { self.skip_newlines()?; }
                let rhs = self.parse_expr(r_bp, in_print)?;
                lhs = self.push_expr(Expr::Binary(op, lhs, rhs))?;
                continue;
            }
            if matches!(self.cur.kind, Number | Str | Name | LParen | Not | Inc | Dec | Dollar | Regex | Other) {
                if 13 < min_bp { break; }
                let rhs = self.parse_expr(14, in_print)?;
                lhs = self.push_expr(Expr::Binary(BinOp::Concat, lhs, rhs))?;
                continue;
            }
            break;
        }
        Ok(lhs)
    }
    fn parse_primary(&mut self) -> Res<u32> {
        use lex::Kind::*;
        match self.cur.kind {
            Str => {
                self.op(1)?;
                let tok = self.advance()?;
                let idx = u32::try_from(self.prog.strs.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
                self.prog.strs.try_push(tok.text).map_err(Fail::Mem)?;
                self.op(1)?;
                self.push_expr(Expr::Str(idx))
            }
            Regex => {
                self.op(1)?;
                let tok = self.advance()?;
                let idx = u32::try_from(self.prog.regexes.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
                self.prog.regexes.try_push(tok.text).map_err(Fail::Mem)?;
                self.op(1)?;
                self.push_expr(Expr::Regex(idx))
            }
            Number => {
                self.op(1)?;
                let tok = self.advance()?;
                let v = parse_f64_prefix(&self.src[tok.span.0..tok.span.1]).unwrap_or(0.0);
                self.op(1)?;
                self.push_expr(Expr::Num(v))
            }
            Name => {
                self.op(1)?;
                let tok = self.advance()?;
                let vid = self.intern_var(tok.span)?;
                self.op(1)?;
                self.push_expr(Expr::Var(vid))
            }
            Dollar => {
                self.op(1)?;
                self.advance()?;
                let inner = self.field_operand()?;
                self.push_expr(Expr::Field(inner))
            }
            Other => {
                self.op(1)?;
                self.advance()?;
                self.push_expr(Expr::Uninit)
            }
            LParen => {
                self.enter()?;
                self.op(2)?;
                self.advance()?;
                let mut e = self.parse_expr(0, false)?;
                while self.cur.is(Comma) {
                    self.advance()?;
                    self.skip_newlines()?;
                    let rhs = self.parse_expr(0, false)?;
                    e = self.push_expr(Expr::Comma(e, rhs))?;
                }
                if !self.cur.is(RParen) {
                    return Err(self.expected("RPAREN", &self.cur));
                }
                self.advance()?;
                self.op(2)?;
                self.depth -= 1;
                Ok(e)
            }
            _ => Err(self.unexpected(&self.cur)),
        }
    }
}

fn assign_op(k: lex::Kind) -> Option<AssignOp> {
    use lex::Kind::*;
    Some(match k {
        Assign => AssignOp::Eq,
        PlusEq => AssignOp::Bin(BinOp::Add),
        MinusEq => AssignOp::Bin(BinOp::Sub),
        StarEq => AssignOp::Bin(BinOp::Mul),
        SlashEq => AssignOp::Bin(BinOp::Div),
        PercentEq => AssignOp::Bin(BinOp::Mod),
        CaretEq => AssignOp::Bin(BinOp::Pow),
        _ => return None,
    })
}

fn infix_bin(k: lex::Kind, in_print: bool) -> Option<(BinOp, u8, u8, bool)> {
    use lex::Kind::*;
    Some(match k {
        Caret | StarStar => (BinOp::Pow, 22, 21, false),
        Star => (BinOp::Mul, 17, 18, false),
        Slash => (BinOp::Div, 17, 18, false),
        Percent => (BinOp::Mod, 17, 18, false),
        Plus => (BinOp::Add, 15, 16, false),
        Minus => (BinOp::Sub, 15, 16, false),
        Lt => (BinOp::Lt, 11, 12, false),
        Le => (BinOp::Le, 11, 12, false),
        Eq => (BinOp::Eq, 11, 12, false),
        Ne => (BinOp::Ne, 11, 12, false),
        Ge => (BinOp::Ge, 11, 12, false),
        Gt if !in_print => (BinOp::Gt, 11, 12, false),
        Match => (BinOp::Match, 9, 10, false),
        NotMatch => (BinOp::NotMatch, 9, 10, false),
        And => (BinOp::And, 7, 8, true),
        Or => (BinOp::Or, 5, 6, true),
        _ => return None,
    })
}

/// Temporary native test entry for S1-S3 (spec section 2): parse and run `src`
/// over named preloaded `sources`, returning `(status, stdout, stderr)`.
pub(crate) fn run_sources(src: &[u8], sources: &[(&[u8], &[u8])], budget: &Budget, caps: &Caps) -> (i32, KBytes, KBytes) {
    let run = |b: &Budget| -> Res<(i32, KBytes, KBytes)> {
        let mut p = Parser::new(src, b, caps)?;
        p.program()?;
        eval::execute(b, &p.prog, sources)
    };
    match run(budget) {
        Ok(res) => res,
        Err(fail) => {
            let code = status(&fail);
            let line = fail_line(budget, &fail).unwrap_or_else(|_| KBytes::new_in(budget));
            (code, KBytes::new_in(budget), line)
        }
    }
}

pub(crate) fn run_begin(src: &[u8], budget: &Budget, caps: &Caps) -> (i32, KBytes, KBytes) {
    run_sources(src, &[], budget, caps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::LimitId;

    fn run(src: &str, caps: &Caps) -> Result<(i32, String, String), String> {
        let budget = Budget::root(LimitId::HEADROOM, 1 << 30).map_err(|e| format!("budget: {e:?}"))?;
        let (code, out, err) = run_begin(src.as_bytes(), &budget, caps);
        Ok((code, String::from_utf8_lossy(out.as_slice()).into_owned(), String::from_utf8_lossy(err.as_slice()).into_owned()))
    }

    fn eq(src: &str, caps: &Caps, want: (i32, &str, &str)) -> Result<(), String> {
        let got = run(src, caps)?;
        let want = (want.0, want.1.to_owned(), want.2.to_owned());
        if got == want {
            Ok(())
        } else {
            Err(format!("{src:?} caps {caps:?}: got {got:?}, want {want:?}"))
        }
    }

    fn roomy() -> Caps {
        Caps::roomy()
    }

    fn eq_src(src: &str, sources: &[(&[u8], &[u8])], want: (i32, &str, &str)) -> Result<(), String> {
        let budget = Budget::root(LimitId::HEADROOM, 1 << 30).map_err(|e| format!("budget: {e:?}"))?;
        let (code, out, err) = run_sources(src.as_bytes(), sources, &budget, &roomy());
        let got = (code, String::from_utf8_lossy(out.as_slice()).into_owned(), String::from_utf8_lossy(err.as_slice()).into_owned());
        let want = (want.0, want.1.to_owned(), want.2.to_owned());
        if got == want { Ok(()) } else { Err(format!("{src:?}: got {got:?}, want {want:?}")) }
    }

    fn check_in(rows: &[(&str, &str, (i32, &str, &str))]) -> Result<(), String> {
        for &(src, stdin, want) in rows { eq_src(src, &[(b"", stdin.as_bytes())], want)?; }
        Ok(())
    }

    #[test]
    fn empty_whitespace_and_comments() -> Result<(), String> {
        let caps = roomy();
        eq("", &caps, (0, "", ""))?;
        eq(" ", &caps, (0, "", ""))?;
        eq("# comment only", &caps, (0, "", ""))?;
        eq("BEGIN { # inline\nprint \"x\" }", &caps, (0, "x\n", ""))?;
        eq("BEGIN {print \"a\"} BEGIN {print \"b\"}", &caps, (0, "a\nb\n", ""))?;
        Ok(())
    }

    #[test]
    fn newlines_around_begin_and_groups() -> Result<(), String> {
        let caps = roomy();
        eq("BEGIN\n{print \"x\"}", &caps, (0, "x\n", ""))?;
        eq("BEGIN {\nprint \"x\"\n}", &caps, (0, "x\n", ""))?;
        eq("BEGIN { print (\n\"x\"\n) }", &caps, (1, "", "awk: Unexpected token: NEWLINE at line 1:16\n"))?;
        eq("BEGIN{print \"x\"}\nBEGIN{print \"y\"}", &caps, (0, "x\ny\n", ""))?;
        Ok(())
    }

    #[test]
    fn string_escapes() -> Result<(), String> {
        let caps = roomy();
        eq(r#"BEGIN{print "a\tb\nc\rd\be\ff\vg\ah\\i\"j"}"#, &caps, (0, "a\tb\nc\rd\u{8}e\u{c}f\u{b}g\u{7}h\\i\"j\n", ""))?;
        eq(r#"BEGIN{print "\101\x42\q\x\xZ\x4\x414\777\0Z"}"#, &caps, (0, "ABqxxZ\u{4}A4\u{1ff}\u{0}Z\n", ""))?;
        eq("BEGIN{print \"café ☃\"}", &caps, (0, "café ☃\n", ""))?;
        Ok(())
    }

    #[test]
    fn diagnostics() -> Result<(), String> {
        let caps = roomy();
        eq("BEGIN {print 1", &caps, (1, "", "awk: Expected RBRACE, got EOF at line 1:15\n"))?;
        eq("BEGIN { print \"abc }", &caps, (1, "", "awk: Expected RBRACE, got EOF at line 1:21\n"))?;
        eq("BEGIN { print (\"x\" }", &caps, (1, "", "awk: Expected RPAREN, got RBRACE at line 1:20\n"))?;
        eq("BEGIN { print @ }", &caps, (0, "\n", ""))?;
        eq("BEGIN { print() }", &caps, (1, "", "awk: Unexpected token: RPAREN at line 1:15\n"))?;
        Ok(())
    }

    #[test]
    fn parser_budgets() -> Result<(), String> {
        let toks = Caps { tokens: 5, depth: u64::MAX, ops: u64::MAX };
        eq("", &toks, (0, "", ""))?;
        eq("\n", &toks, (0, "", ""))?;
        eq("# c", &toks, (0, "", ""))?;
        eq("BEGIN{print \"x\"}", &toks, (126, "", "bash: awk: token limit exceeded (5)\n"))?;
        let ops = Caps { tokens: u64::MAX, depth: u64::MAX, ops: 12 };
        eq("", &ops, (0, "", ""))?;
        eq("\n", &ops, (0, "", ""))?;
        eq("# c", &ops, (0, "", ""))?;
        eq("BEGIN{print \"x\"}", &ops, (126, "", "bash: awk: parser operation limit exceeded (12)\n"))?;
        let dep0 = Caps { tokens: u64::MAX, depth: 0, ops: u64::MAX };
        eq("", &dep0, (0, "", ""))?;
        eq("\n", &dep0, (0, "", ""))?;
        eq("BEGIN{print \"x\"}", &dep0, (126, "", "bash: awk: parser depth limit exceeded (0)\n"))?;
        Ok(())
    }

    #[test]
    fn deep_parser_then_fresh_run() -> Result<(), String> {
        let dep3 = Caps { tokens: u64::MAX, depth: 3, ops: u64::MAX };
        eq("BEGIN{print(((\"x\")))}", &dep3, (126, "", "bash: awk: parser depth limit exceeded (3)\n"))?;
        eq("BEGIN{print(\"x\")}", &dep3, (0, "x\n", ""))?;
        eq("BEGIN{print \"again\"}", &roomy(), (0, "again\n", ""))?;
        Ok(())
    }

    #[test]
    fn s2_newlines_and_numbers() -> Result<(), String> {
        let c = roomy();
        eq("BEGIN { print 1 +\n2 }", &c, (1, "", "awk: Unexpected token: NEWLINE at line 1:18\n"))?;
        eq("BEGIN { x =\n4; print x }", &c, (1, "", "awk: Unexpected token: NEWLINE at line 1:12\n"))?;
        eq("BEGIN { print 1\n+ 2 }", &c, (0, "1\n", ""))?;
        eq("BEGIN { print (1 ?\n10 :\n20) }", &c, (0, "10\n", ""))?;
        eq("BEGIN { print 1,\\\n2; print \"ab\\\ncd\" }", &c, (0, "1 2\nab\ncd\n", ""))?;
        eq("BEGIN { print 1,\n2; print (1,\n2); print 1 &&\n2; print 0 ||\n2 }", &c, (0, "1 2\n2\n1\n1\n", ""))?;
        eq("BEGIN { print 010, 1e2, 1E-2, 1e+2, .25, 3., 0.5, 0, 00 }", &c, (0, "10 100 0.01 100 0.25 3 0.5 0 0\n", ""))?;
        eq("BEGIN { print 0x10, 0b10, 0xff, 1e, 1e+, 1E- }", &c, (0, "0 0 0 1 1 1\n", ""))?;
        eq("BEGIN { print . }", &c, (0, "\n", ""))?;
        Ok(())
    }

    #[test]
    fn s2_arith_coercion_and_relations() -> Result<(), String> {
        let c = roomy();
        eq("BEGIN { print 1+2, 5-8, 3*4, 7/2, -5%3, 5%-3, -5%-3, 5.5%2 }", &c, (0, "3 -3 12 3.5 -2 2 -2 1.5\n", ""))?;
        eq("BEGIN { print 2^3^2, -2^2, (-2)^2, 2**3, 2**(-1), +3, -(-3) }", &c, (0, "512 -4 4 8 0.5 3 3\n", ""))?;
        eq("BEGIN { x = 10; x /= 2; print x, 1/0, 0/0, 1%0, 0%0 }", &c, (0, "5 0 0 0 0\n", ""))?;
        eq("BEGIN { print 2^-1 }", &c, (1, "", "awk: Unexpected token: MINUS at line 1:17\n"))?;
        eq("BEGIN { print \"a\" 1+2, 1+2 \"a\", \"x\" (1+2) }", &c, (0, "a3 3a x3\n", ""))?;
        eq("BEGIN { print \"12xx\"+1, \"+3.5abc\"+0, \"  -1e2z\"*2, \"abc\"+1, \"\"+1, \".5x\"+1, \"0x10\"+1 }", &c, (0, "13 3.5 -200 1 1 1.5 1\n", ""))?;
        eq("BEGIN { inf=1e308*10; ninf=-1e308*10; print x, x+1, \"a\" x \"b\", inf, ninf, inf-inf, (-1)^0.5, \"Infinity\"+1, \"inf\"+1 }", &c, (0, " 1 ab Infinity -Infinity 0 0 Infinity 1\n", ""))?;
        eq("BEGIN { print (\"02\"==\"2\"), (\"02\"<\"10\"), (\"02\"==2), (\"2xx\"==2), (\"2xx\"==\"2\") }", &c, (0, "1 1 1 0 0\n", ""))?;
        eq("BEGIN { print (\"0x0\"==0), (\"0x10\"==0), (\"0b10\"==0), (\"0x0\"==\"0\"), (\"\"==0), (\"  \"==0) }", &c, (0, "1 1 1 1 0 0\n", ""))?;
        eq("BEGIN { print (u==0), (u==\"\"), (u<0), (u<\"a\"), (u!=0), (u<=0), (u>=0) }", &c, (0, "0 1 1 1 1 1 0\n", ""))?;
        eq("BEGIN { print (\" 2 \"==2), (\" +2\"==2), (\"1e2\"==\"100\"), (\"-0\"==0), (\"+1.5e1\"==\"15\"), (\"1e2\"<\"99\") }", &c, (0, "1 1 1 1 1 0\n", ""))?;
        eq("BEGIN { print (\"！\" > \"😀\"), (\"！\" < \"😀\"), (\"😀\" < \"𐀀\") }", &c, (0, "1 0 0\n", ""))?;
        Ok(())
    }

    #[test]
    fn s2_logic_assign_print_and_lvalues() -> Result<(), String> {
        let c = roomy();
        eq("BEGIN { a=b=c=d=0; print (0 && (a=1)), (1 && (b=1)), (1 || (c=1)), (0 || (d=1)), a, b, c, d }", &c, (0, "0 1 1 1 0 1 0 1\n", ""))?;
        eq("BEGIN { e=f=g=h=0; print (1 ? (e=1) : (f=1)), (0 ? (g=1) : (h=1)), e, f, g, h }", &c, (0, "1 1 1 0 0 1\n", ""))?;
        eq("BEGIN { print !0, !-0, !1, !\"\", !\"0\", !\"00\", !\"0.0\", !\" 0\", !\"-0\", !\"false\", !u }", &c, (0, "1 1 0 1 1 0 0 0 0 0 1\n", ""))?;
        eq("BEGIN { a = b = 5; x = 10; x += 2; x -= 3; x *= 4; x /= 6; x %= 4; x ^= 3; print a, b, x }", &c, (0, "5 5 8\n", ""))?;
        eq("BEGIN { x = 5; print ++x, x++, x, --x, x--, x, ++u, v--, u, v }", &c, (0, "6 6 7 6 6 5 1 0 1 -1\n", ""))?;
        eq("BEGIN { x = 1; print (x += x += 2), x }", &c, (0, "6 6\n", ""))?;
        eq("BEGIN { x = 1; print x++ + ++x, x }", &c, (0, "4 3\n", ""))?;
        eq("BEGIN { x = 2; x **= 3 }", &c, (1, "", "awk: Unexpected token: ASSIGN at line 1:20\n"))?;
        eq("BEGIN { (x+1) = 3 }", &c, (1, "", "awk: Invalid assignment target\n"))?;
        eq("BEGIN { 1 = 2 }", &c, (1, "", "awk: Invalid assignment target\n"))?;
        eq("BEGIN { \"a\" = 2 }", &c, (1, "", "awk: Invalid assignment target\n"))?;
        eq("BEGIN { (a, b) = 1 }", &c, (1, "", "awk: Invalid assignment target\n"))?;
        eq("BEGIN { 1++ }", &c, (1, "", "awk: Invalid increment operand\n"))?;
        eq("BEGIN { (x+1)++ }", &c, (1, "", "awk: Invalid increment operand\n"))?;
        eq("BEGIN { print ++1, --5, --\"a\", ++(x+1) }", &c, (0, "1 5 0 1\n", ""))?;
        eq("BEGIN { print 1, 2, 3; print (1, 2); print (1, 2), 3; print (a=1, a+2), a }", &c, (0, "1 2 3\n2\n2 3\n3 1\n", ""))?;
        eq("BEGIN { print 1 < 2, (2 > 1), (1 > 2) }", &c, (0, "1 1 0\n", ""))?;
        eq("BEGIN { OFS=\",\"; ORS=\"|\"; print 1, 2; print 3; print \"\" }", &c, (0, "1,2|3||", ""))?;
        eq("BEGIN { print 1.5, 2, 1/3, 1234567, 1e-5, 0.0001, 123456.789 }", &c, (0, "1.5 2 0.333333 1234567 1e-5 0.0001 123457\n", ""))?;
        eq("BEGIN { OFMT=\"%.2f\"; print 1.5, 2, 1/3, -2.345, 0, -0 }", &c, (0, "1.50 2 0.33 -2.35 0 0\n", ""))?;
        eq("BEGIN { OFMT=\"%d\"; print 3.7, 4; CONVFMT=\"%.1f\"; print 1.25, 1.25 \"\" }", &c, (0, "3 4\n1 1.25\n", ""))?;
        eq("BEGIN { print (CONVFMT == \"\"), \"[\" CONVFMT \"]\" }", &c, (0, "1 []\n", ""))?;
        eq("BEGIN { inf = 1e308 * 10; print (inf - inf) + 1, \"\" (inf - inf), !(inf - inf), ((inf - inf) == 0) }", &c, (0, "0 NaN 0 0\n", ""))?;
        eq("BEGIN { inf = 1e308 * 10; print inf + (-inf), inf * 0, inf / inf, inf % 2, 1 ^ inf, (-1) ^ 0.5 }", &c, (0, "0 0 0 0 0 0\n", ""))?;
        eq("BEGIN { print (0/0)+1, \"\" (0/0), !(0/0), ((0/0)==0); OFMT=\"%.2f\"; inf=1e308*10; print inf-inf, (-1)^0.5 + 1, \"\" ((-1)^0.5) }", &c, (0, "1 0 1 1\n0.00 0.00 NaN\n", ""))?;
        eq("BEGIN { OFMT=\"%s\"; inf=1e308*10; print inf-inf; OFMT=\"%d\"; print inf-inf }", &c, (0, "NaN\n0\n", ""))?;
        eq("BEGIN { print ((2 ^ 1023.6) > 1e308), ((2 ^ 1023.6) < 1e309) }", &c, (0, "1 1\n", ""))?;
        Ok(())
    }

    #[test]
    fn s3_phases_rules_and_ranges() -> Result<(), String> {
        check_in(&[
            ("BEGIN{print \"b1\"}BEGIN{print \"b2\"}", "", (0, "b1\nb2\n", "")),
            ("END{print \"e1\"}END{print \"e2\"}", "x\n", (0, "e1\ne2\n", "")),
            ("BEGIN{print \"b1\"}{print \"r:\" $0}END{print \"e1\"}BEGIN{print \"b2\"}END{print \"e2\"}", "one\ntwo\n", (0, "b1\nb2\nr:one\nr:two\ne1\ne2\n", "")),
            ("END{print \"e_empty\"}", "", (0, "e_empty\n", "")),
            ("BEGIN\n{\nprint 1\n}\nEND\n{\nprint 2\n}", "", (0, "1\n2\n", "")),
            ("BEGIN { print \"b\" }\n\n/x/\n{ print \"a:\" $0 }\n\nEND { print \"e\" }", "x\ny\n", (0, "b\na:x\ne\n", "")),
            ("END", "", (0, "\n", "")),
            ("1", "one\ntwo\n", (0, "one\ntwo\n", "")),
            ("0", "one\ntwo\n", (0, "", "")),
            ("/b/", "a\nb\ncb\n", (0, "b\ncb\n", "")),
            ("1 { print \"one:\" $0 } /b/ { print \"two:\" $0 } 1", "a\nb\n", (0, "one:a\na\none:b\ntwo:b\nb\n", "")),
            ("{}", "x\n", (0, "", "")),
            ("/start/, /end/ { print FNR, $0 }", "before\nstart end\nafter\nstart\nmid\nend\nstart2\n", (0, "2 start end\n4 start\n5 mid\n6 end\n7 start2\n", "")),
            ("/x/, /y/ { print \"r1:\" $0 } /a/, /b/ { print \"r2:\" $0 }", "x\na\ny\nb\n", (0, "r1:x\nr1:a\nr2:a\nr1:y\nr2:y\nr2:b\n", "")),
        ])?;
        eq_src("/02/, /end/ { print FILENAME, FNR, NR, $0 }", &[(b"a", b" a  02\tZ\nb:3\n"), (b"b", b"x,y\nend")], (0, "a 1 1  a  02\tZ\na 2 2 b:3\nb 1 3 x,y\nb 2 4 end\n", ""))?;
        eq_src("{ print NR, \"[\" $0 \"]\" }", &[(b"f", b"\xef\xbb\xbfa\xffb\r\n\nc")], (0, "1 [a\u{fffd}b\r]\n2 []\n3 [c]\n", ""))?;
        Ok(())
    }

    #[test]
    fn s3_fields_and_fs() -> Result<(), String> {
        check_in(&[
            ("{ print NF \"|\" $1 \"|\" $2 \"|\" $3 \"|\" $10 \"|\" $(-1) }", "  a   02\tZ \n   \t  \n\n", (0, "3|a|02|Z||\n0|||||\n0|||||\n", "")),
            ("{ print NF \"|\" $1 \"|\" $2 \"|\" $3 }", "p\u{a0}q\x0br\x0cs\r\n", (0, "4|p|q|r\n", "")),
            ("{ print NF, \"[\" $0 \"]\", \"[\" $1 \"]\" }", " \t\x0b\x0c\u{a0} ", (0, "0 [ \t\x0b\x0c\u{a0} ] []\n", "")),
            ("BEGIN { FS=\":\" } { print NF, \"[\" $1 \"]\", \"[\" $2 \"]\", \"[\" $3 \"]\", \"[\" $4 \"]\" }", ":a::b:\n\n", (0, "5 [] [a] [] [b]\n0 [] [] [] []\n", "")),
            ("BEGIN { FS=\"[:]+\" } { print NF, \"[\" $1 \"]\", \"[\" $2 \"]\", \"[\" $3 \"]\" }", "a::b:c:\n", (0, "4 [a] [b] [c]\n", "")),
            ("BEGIN { FS=\".\" } { print NF, $1, $2 }", "a.b\ncxd\n", (0, "4  \n4  \n", "")),
            ("BEGIN { FS=\"[\" } { print NF, $1, $2 }", "a[b\n", (0, "2 a b\n", "")),
            ("BEGIN { FS=\"[a\" } { print NF, $1, $2 }", "x[ay\n", (0, "2 x y\n", "")),
            ("BEGIN { FS=\"(a|b)\" } { print NF, \"[\" $1 \"]\", \"[\" $2 \"]\", \"[\" $3 \"]\" }", "xaybz\n", (0, "3 [x] [y] [z]\n", "")),
            ("BEGIN { FS=\"^\" } { print NF, \"[\" $1 \"]\", \"[\" $2 \"]\" }", "ab\n", (0, "2 [] [ab]\n", "")),
            ("BEGIN { FS=\"x*\" } { print NF, $1 }", "ab\n", (2, "", "awk: start index out of bounds: 3\n")),
            ("BEGIN { FS=\"\" } { print NF, $1 }", "ab\n", (2, "", "awk: start index out of bounds: 3\n")),
            ("BEGIN { FS=\"\" } { print NF }", "\n", (0, "0\n", "")),
            ("{ $2 = \"X\"; print $0 \"|\" NF }", "a  b   c\n", (0, "a X c|3\n", "")),
            ("{ $5 = \"end\"; print NF, \"[\" $0 \"]\", \"[\" $3 \"]\", \"[\" $5 \"]\" }", "a b\n", (0, "5 [a b   end] [] [end]\n", "")),
            ("{ FS = \":\"; print NF, $1, $2; $0 = \"u:v\"; print NF, $1, $2 }", "a:b c\n", (0, "2 a:b c\n2 u v\n", "")),
            ("{ $1.9 = \"z\"; print $1, $2.7, NF; NF = 2.9; print NF, \"[\" $0 \"]\" }", "a b c\n", (0, "z b 3\n2 [z b]\n", "")),
            ("{ NF = 5; print NF, \"[\" $0 \"]\"; NF = 1; print NF, \"[\" $0 \"]\"; NF = 0; print NF, \"[\" $0 \"]\" }", "a b c\n", (0, "5 [a b c  ]\n1 [a]\n0 []\n", "")),
            ("{ $(-1) = \"z\"; print NF, $0, $(-1); NF = -1; print NF, \"[\" $0 \"]\", \"[\" $1 \"]\"; NF = -2; print NF, \"[\" $0 \"]\" }", "a b c\n", (0, "3 a b c \n-1 [a b] [a]\n-2 []\n", "")),
            ("{ $1 += 5; $2 *= 2; $3 -= 1; $4 /= 2; $5 %= 3; $6 ^= 2; print $0 }", "10 3 5 9 7 3\n", (0, "15 6 4 4.5 1 9\n", "")),
            ("{ print ++$1, $1++, --$2, $2--, $0 }", "4 8\n", (0, "5 5 7 7 6 6\n", "")),
            ("{ $(1+1) += 10; print $0 }", "1 2 3\n", (0, "1 12 3\n", "")),
            ("{ $0 += 1; print $0, NF }", "5 6\n", (0, "6 1\n", "")),
            ("BEGIN { $0 = \"hello world\"; print; print $1, $2 }", "", (0, "hello world\nhello world\n", "")),
        ])
    }

    #[test]
    fn review_r1_zero_width_fs() -> Result<(), String> {
        check_in(&[
            ("BEGIN { FS=\"\\\\b\" } { print NF }", " a \n", (0, "3\n", "")),
            ("BEGIN { FS=\"\\\\b\" } { print NF, \"[\" $1 \"]\", \"[\" $2 \"]\", \"[\" $3 \"]\", \"[\" $4 \"]\" }", " a \n", (0, "3 [ ] [a] [ ] []\n", "")),
            ("BEGIN { FS=\"\\\\B\" } { print NF, \"[\" $1 \"]\", \"[\" $2 \"]\", \"[\" $3 \"]\" }", "ab cd\n", (0, "3 [a] [b c] [d]\n", "")),
            ("BEGIN { FS=\"o*\" } { print NF, \"[\" $1 \"]\", \"[\" $2 \"]\" }", "foo bar\n", (2, "", "awk: start index out of bounds: 8\n")),
            ("BEGIN { FS=\"\\\\b\" } { print NF }", "ab\n", (2, "", "awk: start index out of bounds: 3\n")),
        ])
    }

    #[test]
    fn review_r1_field_depth() -> Result<(), String> {
        check_in(&[
            ("{ print $$1 }", "2 x y\n", (0, "x\n", "")),
            ("{ print $$$1 }", "2 1 zero\n", (0, "2\n", "")),
            ("{ print $$(1+1), $NF }", "2 3 4\n", (0, "4 4\n", "")),
        ])?;
        let dep1 = Caps { tokens: u64::MAX, depth: 1, ops: u64::MAX };
        eq("{ print $1 }", &dep1, (126, "", "bash: awk: parser depth limit exceeded (1)\n"))?;
        eq("{ print $$1 }", &dep1, (126, "", "bash: awk: parser depth limit exceeded (1)\n"))?;
        let dep2 = Caps { tokens: u64::MAX, depth: 2, ops: u64::MAX };
        eq("{ print $1 }", &dep2, (0, "", ""))?;
        eq("{ print $$1 }", &dep2, (126, "", "bash: awk: parser depth limit exceeded (2)\n"))?;
        let dep3 = Caps { tokens: u64::MAX, depth: 3, ops: u64::MAX };
        eq("{ print $$1 }", &dep3, (0, "", ""))?;
        let deep = format!("{{ print {}1 }}", "$".repeat(300));
        eq(&deep, &Caps { tokens: u64::MAX, depth: 256, ops: u64::MAX }, (126, "", "bash: awk: parser depth limit exceeded (256)\n"))?;
        Ok(())
    }

    #[test]
    fn s3_regex_unicode_and_counters() -> Result<(), String> {
        check_in(&[
            ("/a\\/b/ { print \"hit:\" $0 }", "a/b\na-b\n", (0, "hit:a/b\n", "")),
            ("BEGIN { print (\"a/b\" ~ /a\\/b/), (\"a\\\\/b\" ~ /a\\\\\\/b/), (\"/tmp/x\" ~ /^\\/tmp\\/x$/) }", "", (0, "1 1 1\n", "")),
            ("BEGIN { print (\"a/b\" ~ /[a\\/b]/), (\"/\" ~ /[/]/) }", "", (1, "", "awk: Expected RPAREN, got RBRACKET at line 1:45\n")),
            ("BEGIN { x = /abc }", "", (1, "", "awk: Expected RBRACE, got EOF at line 1:19\n")),
            ("/abc", "", (0, "", "")),
            ("BEGIN { print @/re/ }", "", (1, "", "awk: Unexpected token: RBRACE at line 1:21\n")),
            ("BEGIN { x = /a\nb/ }", "", (1, "", "awk: Unexpected token: RBRACE at line 2:4\n")),
            ("BEGIN { r = @/foo/; print r }", "", (1, "", "awk: Unexpected token: SEMICOLON at line 1:19\n")),
            ("{ a = 10 / 2; b = /foo/; c = 8; c /= 2; print a, b, c }", "foo\nbar\n", (0, "5 1 4\n5 0 4\n", "")),
            ("{ print /a/, 6 / 2 }", "a\n", (0, "1 3\n", "")),
            ("BEGIN { p = \"a[0-9]+\"; print (\"abc\" ~ /b/), (\"abc\" !~ /b/), (\"a12\" ~ p), (\"a12\" !~ p), (123 ~ 2), (\"123\" ~ 2) }", "", (0, "1 0 1 0 1 1\n", "")),
            ("BEGIN { print (\"abc\" ~ \"[\"), (\"abc\" !~ \"[\"), (\"ab\" ~ /a(?=b)/), (\"aa\" ~ /(a)\\1/) }", "", (0, "0 1 0 0\n", "")),
            ("BEGIN { print (\"a5\" ~ /[[:alpha:]][[:digit:]]/), (\"A\" ~ /[[:upper:]]/), (\"f\" ~ /[[:xdigit:]]/) }", "", (0, "1 1 1\n", "")),
            ("BEGIN { print (\"α\" ~ /\\pL/), (\"α\" ~ /\\p{L}/), (\"5\" ~ /\\p{Nd}/), (\"é\" ~ /\\p{Latin}/), (\"a\" ~ /\\p{Letter}/), (\"😀\" ~ /\\p{Emoji}/) }", "", (0, "1 1 1 1 0 0\n", "")),
            ("BEGIN { print (\"a1_ \" ~ /^\\w+\\s$/), (\"9\" ~ /\\d/), (\"x\" ~ /\\D/), (\"\\t\" ~ /\\s/), (\"x\" ~ /\\S/), (\"a\" ~ /\\W/) }", "", (0, "1 1 1 1 1 0\n", "")),
            ("BEGIN { print (\"abab\" ~ /^(?:ab)+$/), (\"😀\" ~ /^.$/), (\"a\\rb\" ~ /^a.b$/), (\"a\\nb\" ~ /^a.b$/) }", "", (0, "1 1 1 0\n", "")),
            ("BEGIN { print (\"ABC\" ~ /(?i)abc/), (\"ABC\" ~ /(?i:ab)c/), (\"foo bar\" ~ /\\bbar\\b/), (\"foobar\" ~ /\\bbar\\b/), (\"foobar\" ~ /\\Bbar\\b/), (\"a\\nb\" ~ /(?m)^b$/) }", "", (0, "1 0 1 0 1 1\n", "")),
            ("BEGIN { print \"[\" FS \"]\", \"[\" OFS \"]\", (ORS == \"\\n\"), OFMT, (SUBSEP == \"\\x1c\"), RSTART, RLENGTH, \"[\" RS \"]\", \"[\" CONVFMT \"]\", \"[\" IGNORECASE \"]\", \"[\" RT \"]\", \"[\" ERRNO \"]\", ARGC, NR, FNR, NF, \"[\" FILENAME \"]\" }", "", (0, "[ ] [ ] 1 %.6g 1 0 -1 [] [] [] [] [] 1 0 0 0 []\n", "")),
            ("BEGIN { RS = \":\"; IGNORECASE = 1; CONVFMT = \"%.1f\" } { print NR, $0, /abc/, (\"ABC\" ~ /abc/), 1.25 \"\" }", "a:b\nabc\nABC\n", (0, "1 a:b 0 0 1.25\n2 abc 1 0 1.25\n3 ABC 0 0 1.25\n", "")),
            ("{ BEGINFILE = 1 } BEGINFILE { print \"hit:\", $0 } ENDFILE { print \"end:\", $0 }", "one\ntwo\n", (0, "hit: one\nhit: two\n", "")),
        ])?;
        eq_src("{ print FILENAME, FNR, NR, \"[\" $0 \"]\" } END { print \"END:\", FILENAME, FNR, NR, NF, \"[\" $0 \"]\", \"[\" $1 \"]\" }", &[(b"empty", b""), (b"a", b" a  02\tZ\nb:3\n"), (b"empty", b""), (b"b", b"x,y\nend"), (b"empty", b"")], (0, "a 1 1 [ a  02\tZ]\na 2 2 [b:3]\nb 1 3 [x,y]\nb 2 4 [end]\nEND: empty 0 4 1 [end] [end]\n", ""))?;
        eq_src("NR == 1 { NR = 10; FNR = 5; FILENAME = \"custom\" } { print FILENAME, FNR, NR, $0 } END { print \"END:\", FILENAME, FNR, NR }", &[(b"a", b" a  02\tZ\nb:3\n"), (b"b", b"x,y\nend")], (0, "custom 5 10  a  02\tZ\ncustom 6 11 b:3\nb 1 12 x,y\nb 2 13 end\nEND: b 2 13\n", ""))?;
        Ok(())
    }
}
