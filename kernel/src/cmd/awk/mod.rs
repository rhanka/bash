//! AWK core (spec L14a): lexer, parser, rule phases, fields and regex.
//! S1-S3 are test-only native entries; the command registers in `awk.rs` at S4.
pub(crate) use crate::fiber::Fail;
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
pub(crate) const VAR_ARGV: usize = 12; pub(crate) const VAR_ENVIRON: usize = 13;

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

pub(crate) type Res<T> = Result<T, Fail>;

#[inline(never)]
pub(crate) fn push_u64(out: &mut KBytes, n: u64) -> Res<()> {
    let mut buf = [0u8; 20];
    out.try_extend_from_slice(super::support::fmt_u64(n, &mut buf)).map_err(Fail::Mem)
}

#[inline(never)]
pub(crate) fn raw_limit(budget: &Budget, head: &[u8], cap: u64, bytes: bool, limit: &'static str) -> Fail {
    let what = head.strip_prefix(b"awk: ").unwrap_or(head);
    super::support::build_limit(budget, b"awk", what, cap, bytes, limit, true)
}

#[inline(never)]
fn cmd_limit(budget: &Budget, what: &[u8], cap: u64, limit: &'static str) -> Fail {
    super::support::build_limit(budget, b"awk", what, cap, false, limit, false)
}

const TOKEN_NAMES: &str = "EOF\0RPAREN\0RBRACKET\0BEGIN\0END\0NAME\0NUMBER\0STRING\0REGEX\0OTHER\0INCREMENT\0DECREMENT\0NEWLINE\0SEMICOLON\0LBRACE\0RBRACE\0LPAREN\0LBRACKET\0COMMA\0PRINT\0PRINTF\0IF\0ELSE\0WHILE\0DO\0FOR\0IN\0BREAK\0CONTINUE\0NEXT\0NEXTFILE\0EXIT\0RETURN\0DELETE\0DOLLAR\0QUESTION\0COLON\0NOT\0ASSIGN\0PLUS_ASSIGN\0MINUS_ASSIGN\0MUL_ASSIGN\0DIV_ASSIGN\0MOD_ASSIGN\0POW_ASSIGN\0CARET\0CARET\0STAR\0SLASH\0PERCENT\0PLUS\0MINUS\0LT\0LE\0EQ\0NE\0GE\0GT\0MATCH\0NOT_MATCH\0AND\0OR\0PIPE\0FUNCTION\0APPEND\0GETLINE";

pub(crate) fn kind_name(k: lex::Kind) -> &'static str {
    TOKEN_NAMES.split('\0').nth(k as usize).unwrap_or("")
}

pub(crate) fn token_name(tok: &Token) -> &str { kind_name(tok.kind) }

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
pub(crate) enum LValue { Var(u32), Field(u32), Array(u32, u32) }

#[derive(Clone, Copy)]
pub(crate) enum Expr {
    Uninit,
    Num(f64),
    Str(u32),
    Regex(u32),
    Var(u32),
    Field(u32),
    Arr(u32, u32),
    Unary(UnOp, u32),
    Binary(BinOp, u32, u32),
    In(u32, u32),
    Ternary(u32, u32, u32),
    Assign(AssignOp, LValue, u32),
    Inc(LValue, bool, bool),
    Tuple(u32, u16),
    Call(u32, u32, u16),
    /// `getline [var] [< source]`: destination variable id (or MAX for `$0`), source expr (or MAX for main input), pipe flag.
    Getline(u32, u32, bool),
}

#[repr(u8)]
#[derive(Clone, Copy)]
pub(crate) enum SigKind { Break = 0, Continue, Next, Nextfile, Exit, Return }

#[derive(Clone, Copy)]
pub(crate) enum Stmt {
    Nop, Expr(u32), Print(u32, u16, u32, bool), Printf(u32, u16, u32, bool), Block(u32, u16),
    If(u32, u32, u32), While(u32, u32), DoWhile(u32, u32), For(u32, u32), ForIn(u32, u32, u32),
    Signal(SigKind, u32), Delete(u32, u32),
}

/// One `function` definition: the interned name, its formal parameters in the
/// shared `Program::params` arena, and the body statement range.
#[derive(Clone, Copy)]
pub(crate) struct Func { pub name: u32, pub pstart: u32, pub pcount: u32, pub bstart: u32, pub bcount: u32 }

#[derive(Clone, Copy)]
pub(crate) enum Pat { All, Expr(u32), Range(u32, u32) }

#[derive(Clone, Copy)]
pub(crate) struct Rule { pub pat: Pat, pub action: Option<(u32, u16)> }

pub(crate) struct Program {
    pub var_count: u32,
    pub vars: KVec<KBytes>,
    pub strs: KVec<KBytes>,
    pub regexes: KVec<KBytes>,
    pub exprs: KVec<Expr>,
    pub print_args: KVec<u32>,
    pub stmts: KVec<Stmt>,
    pub begins: KVec<u64>,
    pub rules: KVec<Rule>,
    pub ends: KVec<u64>,
    pub funcs: KVec<Func>,
    pub params: KVec<u32>,
}

pub(crate) fn pack_u64(a: u32, b: u32) -> u64 { (u64::from(a) << 32) | u64::from(b) }
pub(crate) fn unpack_u64(v: u64) -> (u32, u32) { ((v >> 32) as u32, v as u32) }

impl Program {
    #[inline(never)]
    pub(crate) fn empty(budget: &Budget) -> Self {
        Self {
            var_count: BUILTIN_VARS.len() as u32,
            vars: KVec::new_in(budget), strs: KVec::new_in(budget), regexes: KVec::new_in(budget),
            exprs: KVec::new_in(budget), print_args: KVec::new_in(budget), stmts: KVec::new_in(budget),
            begins: KVec::new_in(budget), rules: KVec::new_in(budget), ends: KVec::new_in(budget),
            funcs: KVec::new_in(budget), params: KVec::new_in(budget),
        }
    }
    #[inline(never)]
    pub(crate) fn release(&mut self) {
        self.var_count = BUILTIN_VARS.len() as u32;
        for v in [&mut self.vars, &mut self.strs, &mut self.regexes] { v.clear(); v.shrink_to_fit(); }
        self.exprs.clear(); self.exprs.shrink_to_fit();
        self.print_args.clear(); self.print_args.shrink_to_fit();
        self.stmts.clear(); self.stmts.shrink_to_fit();
        for v in [&mut self.begins, &mut self.ends] { v.clear(); v.shrink_to_fit(); }
        self.rules.clear(); self.rules.shrink_to_fit();
        self.funcs.clear(); self.funcs.shrink_to_fit();
        self.params.clear(); self.params.shrink_to_fit();
    }
}

type PRes<T> = Result<T, ()>;

struct Parser<'a> {
    lex: lex::Lexer<'a>,
    src: &'a [u8],
    budget: &'a Budget,
    caps: &'a Caps,
    cur: Token,
    cur_text: KBytes,
    tokens: u64,
    ops: u64,
    depth: u64,
    rec: u16,
    /// Set once a `cmd | getline` ends without `?`: no enclosing operator may extend it.
    pipe_end: bool,
    prog: &'a mut Program,
    work: &'a mut dyn FnMut(u64) -> Res<()>,
    fail: &'a mut Fail,
}

impl<'a> Parser<'a> {
    #[inline(never)]
    fn set_fail(&mut self, f: Fail) { *self.fail = f; }
    fn mem<T>(&mut self, r: Result<T, MemError>) -> PRes<T> { r.map_err(|e| self.set_fail(Fail::Mem(e))) }
    fn res<T>(&mut self, r: Res<T>) -> PRes<T> { r.map_err(|f| self.set_fail(f)) }
    #[inline(never)]
    fn op(&mut self, n: u64) -> PRes<()> {
        if self.ops.saturating_add(n) > self.caps.ops { self.set_fail(cmd_limit(self.budget, b"parser operation", self.caps.ops, "maxAwkParserOperations")); return Err(()); }
        self.ops += n;
        Ok(())
    }
    /// Consumes the current token, charging the token and operation budgets first.
    #[inline(never)]
    fn advance(&mut self) -> PRes<Token> {
        if self.tokens >= self.caps.tokens { self.set_fail(cmd_limit(self.budget, b"token", self.caps.tokens, "maxAwkParserTokens")); return Err(()); }
        self.tokens += 1;
        if self.tokens & 15 == 0 { let r = (self.work)(1); self.res(r)?; }
        self.op(1)?;
        let next = self.lex.next_token(&mut self.cur_text);
        let tok = self.mem(next)?;
        Ok(core::mem::replace(&mut self.cur, tok))
    }
    #[inline(never)]
    fn enter(&mut self) -> PRes<()> {
        if self.depth >= self.caps.depth { self.set_fail(cmd_limit(self.budget, b"parser depth", self.caps.depth, "maxAwkParserDepth")); return Err(()); }
        self.depth += 1;
        Ok(())
    }
    #[inline(never)]
    fn diag(&mut self, a: &[u8], mid: &[u8], sep: &[u8], tok: &Token) {
        let mut out = KBytes::new_in(self.budget);
        let build = (|| {
            for s in [b"awk: ", a, mid, sep, kind_name(tok.kind).as_bytes(), b" at line "] { out.try_extend_from_slice(s).map_err(Fail::Mem)?; }
            push_u64(&mut out, u64::from(tok.line))?; out.try_push(b':').map_err(Fail::Mem)?; push_u64(&mut out, u64::from(tok.col))
        })();
        self.set_fail(match build { Ok(()) => Fail::Arith(out), Err(e) => e });
    }
    #[inline(never)]
    fn expected<T>(&mut self, want: lex::Kind, tok: &Token) -> PRes<T> { self.diag(b"Expected ", kind_name(want).as_bytes(), b", got ", tok); Err(()) }
    #[inline(never)]
    fn unexpected<T>(&mut self, tok: &Token) -> PRes<T> { self.diag(b"Unexpected token: ", b"", b"", tok); Err(()) }
    fn static_diag<T>(&mut self, msg: &[u8]) -> PRes<T> { self.set_fail(bytes_in(msg, self.budget).map_or_else(Fail::Mem, Fail::Arith)); Err(()) }
    #[inline(never)]
    fn push_expr(&mut self, e: Expr) -> PRes<u32> {
        let idx = self.mem(u32::try_from(self.prog.exprs.len()).map_err(|_| MemError::Overflow))?;
        let r = self.prog.exprs.try_push(e);
        self.mem(r)?;
        Ok(idx)
    }
    fn op_adv(&mut self) -> PRes<Token> {
        self.op(1)?;
        self.advance()
    }
    #[inline(never)]
    fn push_cur_text(&mut self, is_re: bool) -> PRes<u32> {
        let text = core::mem::replace(&mut self.cur_text, KBytes::new_in(self.budget));
        let _ = self.op_adv()?;
        let dst = if is_re { &mut self.prog.regexes } else { &mut self.prog.strs };
        let idx = match u32::try_from(dst.len()) { Ok(i) => i, Err(_) => { self.set_fail(Fail::Mem(MemError::Overflow)); return Err(()); } };
        let r = dst.try_push(text);
        self.mem(r)?;
        self.op(1)?;
        self.push_expr(if is_re { Expr::Regex(idx) } else { Expr::Str(idx) })
    }
    #[inline(never)]
    fn intern_var(&mut self, span: (usize, usize)) -> PRes<u32> {
        let r = intern_var_name(self.prog, &self.src[span.0..span.1], self.budget);
        self.res(r)
    }
    fn lvalue(&self, id: u32) -> Option<LValue> {
        match self.prog.exprs.get(id as usize) {
            Some(Expr::Var(vid)) => Some(LValue::Var(*vid)),
            Some(Expr::Field(inner)) => Some(LValue::Field(*inner)),
            Some(Expr::Arr(vid, idx)) => Some(LValue::Array(*vid, *idx)),
            _ => None,
        }
    }
    #[inline(never)]
    fn need(&mut self, k: lex::Kind) -> PRes<()> {
        let tok = self.cur;
        if !tok.is(k) { return self.expected(k, &tok); }
        self.advance()?;
        Ok(())
    }
    #[inline(never)]
    fn skip_newlines(&mut self) -> PRes<()> {
        while self.cur.is(lex::Kind::Newline) {
            self.advance()?;
            self.op(1)?;
        }
        Ok(())
    }
    /// Parses a whole AWK program: BEGIN rules, pattern/action rules, and END rules.
    #[inline(never)]
    fn program(&mut self) -> PRes<()> {
        use lex::Kind::*;
        loop {
            while matches!(self.cur.kind, Newline | Semicolon) { self.advance()?; self.op(1)?; }
            match self.cur.kind {
                Eof => { self.advance()?; return Ok(()); }
                Begin => {
                    self.advance()?; self.op(1)?; self.skip_newlines()?;
                    let block = self.block()?;
                    let r = self.prog.begins.try_push(pack_u64(block.0, u32::from(block.1))); self.mem(r)?;
                }
                End => {
                    self.advance()?; self.op(1)?; self.skip_newlines()?;
                    let block = if self.cur.is(LBrace) { self.block()? } else {
                        let start = self.mem(u32::try_from(self.prog.stmts.len()).map_err(|_| MemError::Overflow))?;
                        let r = self.prog.stmts.try_push(Stmt::Print(0, 0, u32::MAX, false)); self.mem(r)?;
                        (start, 1)
                    };
                    let r = self.prog.ends.try_push(pack_u64(block.0, u32::from(block.1))); self.mem(r)?;
                }
                Function => { self.function()?; }
                LBrace => {
                    let block = self.block()?;
                    let r = self.prog.rules.try_push(Rule { pat: Pat::All, action: Some(block) }); self.mem(r)?;
                }
                _ => {
                    let p1 = self.parse_expr(0, false)?;
                    let pat = if self.cur.is(Comma) { self.advance()?; self.skip_newlines()?; Pat::Range(p1, self.parse_expr(0, false)?) } else { Pat::Expr(p1) };
                    self.skip_newlines()?;
                    let action = if self.cur.is(LBrace) { Some(self.block()?) } else { None };
                    let r = self.prog.rules.try_push(Rule { pat, action }); self.mem(r)?;
                }
            }
        }
    }
    /// `function NAME ( params ) block`: a repeated definition keeps the last body.
    #[inline(never)]
    fn function(&mut self) -> PRes<()> {
        use lex::Kind::*;
        self.advance()?; self.op(1)?;
        let tok = self.cur;
        if !tok.is(Name) { return self.unexpected(&tok); }
        self.advance()?; self.op(1)?;
        let name = self.intern_var(tok.span)?;
        self.need(LParen)?;
        let pstart = self.mem(u32::try_from(self.prog.params.len()).map_err(|_| MemError::Overflow))?;
        let mut pcount = 0u32;
        if !self.cur.is(RParen) {
            loop {
                let t = self.cur;
                if !t.is(Name) { return self.unexpected(&t); }
                self.advance()?; self.op(1)?;
                let vid = self.intern_var(t.span)?;
                let r = self.prog.params.try_push(vid); self.mem(r)?;
                pcount += 1;
                if !self.cur.is(Comma) { break; }
                self.advance()?; self.op(1)?; self.skip_newlines()?;
            }
        }
        self.need(RParen)?;
        self.skip_newlines()?;
        let (bstart, bcount) = self.block()?;
        let f = Func { name, pstart, pcount, bstart, bcount: u32::from(bcount) };
        match self.prog.funcs.iter().position(|x| x.name == name) {
            Some(ix) => self.prog.funcs[ix] = f,
            None => { let r = self.prog.funcs.try_push(f); self.mem(r)?; }
        }
        Ok(())
    }
    #[inline(never)]
    fn block(&mut self) -> PRes<(u32, u16)> {
        use lex::Kind::*;
        let tok = self.cur;
        if !tok.is(LBrace) { return self.unexpected(&tok); }
        self.enter()?; self.advance()?; self.op(1)?;
        let mut items: KVec<Stmt> = KVec::new_in(self.budget);
        loop {
            while matches!(self.cur.kind, Newline | Semicolon) { self.advance()?; self.op(1)?; }
            let tok = self.cur;
            match tok.kind {
                RBrace => {
                    self.advance()?; self.op(1)?; self.depth -= 1;
                    let start = self.mem(u32::try_from(self.prog.stmts.len()).map_err(|_| MemError::Overflow))?;
                    let count = self.mem(u16::try_from(items.len()).map_err(|_| MemError::Overflow))?;
                    for s in items.as_slice() { let r = self.prog.stmts.try_push(*s); self.mem(r)?; }
                    return Ok((start, count));
                }
                Eof => return self.expected(RBrace, &tok),
                _ => { let stmt = self.stmt()?; let r = items.try_push(stmt); self.mem(r)?; }
            }
        }
    }
    fn stmt_box(&mut self) -> PRes<u32> {
        let s = self.stmt()?; let idx = self.mem(u32::try_from(self.prog.stmts.len()).map_err(|_| MemError::Overflow))?;
        let r = self.prog.stmts.try_push(s); self.mem(r)?; Ok(idx)
    }
    #[inline(never)]
    fn stmt(&mut self) -> PRes<Stmt> {
        use lex::Kind::*;
        let k = self.cur.kind;
        match k {
            LBrace => { let (s, c) = self.block()?; Ok(Stmt::Block(s, c)) }
            Semicolon => { self.advance()?; Ok(Stmt::Nop) }
            Print => self.print_stmt(false),
            Printf => self.print_stmt(true),
            If => self.if_stmt(), While => self.while_stmt(), Do => self.do_stmt(), For => self.for_stmt(),
            Break | Continue | Next | Nextfile => {
                self.advance()?;
                let sig = match k { Break => SigKind::Break, Continue => SigKind::Continue, Next => SigKind::Next, _ => SigKind::Nextfile };
                Ok(Stmt::Signal(sig, u32::MAX))
            }
            Exit | Return => {
                self.advance()?;
                let e = if matches!(self.cur.kind, Newline | Semicolon | RBrace | Eof) { u32::MAX } else { self.parse_expr(0, false)? };
                Ok(Stmt::Signal(if k == Exit { SigKind::Exit } else { SigKind::Return }, e))
            }
            Delete => self.delete_stmt(),
            _ => Ok(Stmt::Expr(self.parse_expr(0, false)?)),
        }
    }
    #[inline(never)]
    fn opt_expr(&mut self, stop: lex::Kind) -> PRes<u32> { if self.cur.is(stop) { Ok(u32::MAX) } else { self.parse_expr(0, false) } }
    #[inline(never)]
    fn paren_cond(&mut self) -> PRes<u32> { self.need(lex::Kind::LParen)?; let c = self.parse_expr(0, false)?; self.need(lex::Kind::RParen)?; Ok(c) }
    fn body_box(&mut self) -> PRes<u32> { self.skip_newlines()?; self.stmt_box() }
    #[inline(never)]
    fn if_stmt(&mut self) -> PRes<Stmt> {
        self.enter()?; self.advance()?;
        let (cond, then_s) = (self.paren_cond()?, self.body_box()?);
        while matches!(self.cur.kind, lex::Kind::Newline | lex::Kind::Semicolon) { self.advance()?; }
        let else_s = if self.cur.is(lex::Kind::Else) { self.advance()?; self.body_box()? } else { u32::MAX };
        self.depth -= 1; Ok(Stmt::If(cond, then_s, else_s))
    }
    #[inline(never)]
    fn while_stmt(&mut self) -> PRes<Stmt> { self.enter()?; self.advance()?; let (c, b) = (self.paren_cond()?, self.body_box()?); self.depth -= 1; Ok(Stmt::While(c, b)) }
    #[inline(never)]
    fn do_stmt(&mut self) -> PRes<Stmt> {
        self.enter()?; self.advance()?; let b = self.body_box()?; self.skip_newlines()?;
        self.need(lex::Kind::While)?; let c = self.paren_cond()?; self.depth -= 1; Ok(Stmt::DoWhile(b, c))
    }
    #[inline(never)]
    fn for_stmt(&mut self) -> PRes<Stmt> {
        use lex::Kind::*;
        self.enter()?; self.advance()?; self.need(LParen)?;
        // The init parses as an ordinary expression: `for (k in a)` arrives as one `in`
        // expression whose key is a plain variable, so the for-in form needs no parse path.
        let init = self.opt_expr(Semicolon)?;
        if self.cur.is(RParen) {
            if let Some((var, arr)) = self.for_in_pair(init) {
                self.advance()?;
                let body = self.body_box()?; self.depth -= 1;
                return Ok(Stmt::ForIn(var, arr, body));
            }
        }
        self.need(Semicolon)?; let cond = self.opt_expr(Semicolon)?;
        self.need(Semicolon)?; let step = self.opt_expr(RParen)?; self.need(RParen)?;
        let body = self.body_box()?; let (fidx, _) = self.push_args(&[init, cond, step])?; self.depth -= 1; Ok(Stmt::For(fidx, body))
    }
    fn for_in_pair(&self, init: u32) -> Option<(u32, u32)> {
        match *self.prog.exprs.get(init as usize)? {
            Expr::In(key, arr) => match *self.prog.exprs.get(key as usize)? { Expr::Var(var) => Some((var, arr)), _ => None },
            _ => None,
        }
    }
    #[inline(never)]
    fn delete_stmt(&mut self) -> PRes<Stmt> {
        self.advance()?;
        let paren = self.cur.is(lex::Kind::LParen);
        if paren { self.advance()?; }
        if !self.cur.is(lex::Kind::Name) { return self.static_diag(b"awk: delete requires array element or array"); }
        let sp = self.advance()?.span; let vid = self.intern_var(sp)?;
        let idx = if self.cur.is(lex::Kind::LBracket) { self.parse_subscript()? } else { u32::MAX };
        if paren { self.need(lex::Kind::RParen)?; }
        Ok(Stmt::Delete(vid, idx))
    }
    fn push_args(&mut self, items: &[u32]) -> PRes<(u32, u16)> {
        let start = self.mem(u32::try_from(self.prog.print_args.len()).map_err(|_| MemError::Overflow))?;
        let count = self.mem(u16::try_from(items.len()).map_err(|_| MemError::Overflow))?;
        for &id in items { let r = self.prog.print_args.try_push(id); self.mem(r)?; }
        Ok((start, count))
    }
    /// `print`/`printf` arguments, then an optional `> file` or `>> file` primary
    /// target. `printf` always needs at least one expression.
    #[inline(never)]
    fn print_stmt(&mut self, is_printf: bool) -> PRes<Stmt> {
        use lex::Kind::*;
        self.advance()?;
        self.op(1)?;
        let mut items: KVec<u32> = KVec::new_in(self.budget);
        if !matches!(self.cur.kind, Newline | Semicolon | RBrace | Eof | Gt | Append) {
            loop {
                let e = self.parse_expr(0, true)?;
                let r = items.try_push(e); self.mem(r)?;
                if self.cur.is(Comma) {
                    self.advance()?;
                    self.skip_newlines()?;
                    continue;
                }
                break;
            }
        }
        // `printf (fmt, args)` arrives as one parenthesized tuple: it is the whole list.
        let tuple = if is_printf && items.len() == 1 {
            match self.prog.exprs.get(items.as_slice()[0] as usize) {
                Some(Expr::Tuple(s, c)) => Some((*s, *c)),
                _ => None,
            }
        } else { None };
        let (start, count) = match tuple { Some(t) => t, None => self.push_args(items.as_slice())? };
        // `printf` needs its format expression, unlike a bare `print`.
        if is_printf && count == 0 { let tok = self.cur; return self.unexpected(&tok); }
        let (target, append) = match self.cur.kind {
            Gt => { self.advance()?; self.op(1)?; (self.parse_primary()?, false) }
            Append => { self.advance()?; self.op(1)?; (self.parse_primary()?, true) }
            _ => (u32::MAX, false),
        };
        self.op(1)?;
        Ok(if is_printf { Stmt::Printf(start, count, target, append) } else { Stmt::Print(start, count, target, append) })
    }
    fn parse_expr(&mut self, min_bp: u8, in_print: bool) -> PRes<u32> {
        if self.rec >= 512 {
            self.set_fail(cmd_limit(self.budget, b"parser depth", self.caps.depth, "maxAwkParserDepth"));
            return Err(());
        }
        self.rec += 1;
        let res = self.parse_expr_inner(min_bp, in_print);
        self.rec -= 1;
        if min_bp == 0 { self.pipe_end = false; }
        res
    }
    /// The `$` operand: one bounded primary continuation, charged to the depth
    /// and stack guards before it is pushed (section 5.8).
    fn unary_expr(&mut self, k: lex::Kind, rhs: u32) -> PRes<u32> {
        use lex::Kind::*;
        match k {
            Plus => self.push_expr(Expr::Unary(UnOp::Plus, rhs)),
            Minus => self.push_expr(Expr::Unary(UnOp::Neg, rhs)),
            Not => self.push_expr(Expr::Unary(UnOp::Not, rhs)),
            _ => match self.lvalue(rhs) {
                Some(lv) => self.push_expr(Expr::Inc(lv, k == Inc, false)),
                None => {
                    let u = if k == Inc { UnOp::Plus } else { UnOp::Neg };
                    let inner = self.push_expr(Expr::Unary(u, rhs))?;
                    self.push_expr(Expr::Unary(u, inner))
                }
            },
        }
    }
    /// Includes `^` (`$2^2` is `$4`), whose exponent takes no unary operator.
    fn field_operand(&mut self, unary: bool) -> PRes<u32> {
        use lex::Kind::*;
        if self.rec >= 512 {
            self.set_fail(cmd_limit(self.budget, b"parser depth", self.caps.depth, "maxAwkParserDepth"));
            return Err(());
        }
        self.enter()?;
        self.rec += 1;
        let k = self.cur.kind;
        let res = if unary && matches!(k, Plus | Minus | Not | Inc | Dec) {
            self.advance()?;
            let rhs = self.field_operand(true)?;
            self.unary_expr(k, rhs)
        } else if !matches!(k, Number | Str | Name | Dollar | LParen | Other) {
            let mut tok = self.cur; if k == Regex { tok.kind = Slash; }
            self.diag(b"Unexpected token in field index: ", b"", b"", &tok); Err(())
        } else {
            let mut lhs = self.parse_primary()?;
            if matches!(self.cur.kind, Caret | StarStar) {
                self.advance()?;
                let rhs = self.field_operand(false)?;
                lhs = self.push_expr(Expr::Binary(BinOp::Pow, lhs, rhs))?;
            }
            Ok(lhs)
        };
        self.rec -= 1;
        self.depth -= 1;
        res
    }
    fn parse_expr_inner(&mut self, min_bp: u8, in_print: bool) -> PRes<u32> {
        use lex::Kind::*;
        let lhs = if min_bp < 23 && matches!(self.cur.kind, Plus | Minus | Not | Inc | Dec) {
            let k = self.cur.kind;
            self.advance()?;
            let rhs = self.parse_expr(21, in_print)?;
            self.unary_expr(k, rhs)?
        } else {
            self.parse_primary()?
        };
        self.parse_infix(lhs, min_bp, in_print)
    }
    fn parse_infix(&mut self, mut lhs: u32, min_bp: u8, in_print: bool) -> PRes<u32> {
        use lex::Kind::*;
        loop {
            if self.pipe_end { break; }
            if matches!(self.cur.kind, Inc | Dec) {
                if 25 < min_bp { break; }
                let Some(lv) = self.lvalue(lhs) else {
                    return self.static_diag(b"awk: Invalid increment operand");
                };
                let is_inc = self.cur.is(Inc);
                self.advance()?;
                lhs = self.push_expr(Expr::Inc(lv, is_inc, true))?;
                continue;
            }
            if self.cur.is(Pipe) && !in_print {
                // Allow a pipe inside either ternary arm, below logical OR.
                if min_bp > 3 { break; }
                self.advance()?;
                if !self.cur.is(Getline) {
                    return self.static_diag(b"awk: Expected 'getline' after '|' in expression context");
                }
                lhs = self.parse_getline(Some(lhs))?;
                // Only a ternary may select on the result (oracle, review B1).
                self.pipe_end = !self.cur.is(Question);
                continue;
            }
            if self.cur.is(In) {
                if 9 < min_bp { break; }
                self.advance()?;
                let tok = self.cur;
                if !tok.is(Name) { return self.unexpected(&tok); }
                self.advance()?;
                let vid = self.intern_var(tok.span)?;
                lhs = self.push_expr(Expr::In(lhs, vid))?;
                continue;
            }
            if self.cur.is(Question) {
                if 4 < min_bp { break; }
                self.advance()?;
                self.skip_newlines()?;
                let t = self.parse_expr(1, in_print)?;
                self.pipe_end = false;
                self.need(Colon)?;
                self.skip_newlines()?;
                // The else arm may assign (oracle: `c ? a : v = b`).
                let e = self.parse_expr(2, in_print)?;
                lhs = self.push_expr(Expr::Ternary(lhs, t, e))?;
                continue;
            }
            if let Some(op) = assign_op(self.cur.kind) {
                if 2 < min_bp { break; }
                let Some(lv) = self.lvalue(lhs) else {
                    return self.static_diag(b"awk: Invalid assignment target");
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
            if (CONCAT_MASK & (1u128 << (self.cur.kind as u8))) != 0 {
                // Join left to right, below match and comparison but above membership.
                if 10 < min_bp { break; }
                let rhs = self.parse_expr(11, in_print)?;
                lhs = self.push_expr(Expr::Binary(BinOp::Concat, lhs, rhs))?;
                continue;
            }
            break;
        }
        Ok(lhs)
    }
    #[inline(never)]
    fn parse_subscript(&mut self) -> PRes<u32> {
        self.enter()?; self.advance()?;
        let mut idx = self.parse_expr(0, false)?;
        while self.cur.is(lex::Kind::Comma) {
            self.advance()?; self.skip_newlines()?;
            let (rhs, sep) = (self.parse_expr(0, false)?, self.push_expr(Expr::Var(VAR_SUBSEP as u32))?);
            idx = self.push_expr(Expr::Binary(BinOp::Concat, idx, sep))?;
            idx = self.push_expr(Expr::Binary(BinOp::Concat, idx, rhs))?;
        }
        self.need(lex::Kind::RBracket)?; self.depth -= 1; Ok(idx)
    }
    /// Parses one comma-separated argument list starting at `(`, into the shared
    /// `print_args` arena. Used by call sites and parenthesized expressions.
    #[inline(never)]
    fn arg_list(&mut self, allow_empty: bool) -> PRes<(u32, u16)> {
        self.enter()?; self.advance()?;
        let mut items: KVec<u32> = KVec::new_in(self.budget);
        if self.cur.is(lex::Kind::RParen) && !allow_empty { let tok = self.cur; return self.unexpected(&tok); }
        if !self.cur.is(lex::Kind::RParen) {
            loop {
                let e = self.parse_expr(0, false)?;
                let r = items.try_push(e); self.mem(r)?;
                if !self.cur.is(lex::Kind::Comma) { break; }
                self.advance()?; self.skip_newlines()?;
            }
        }
        self.need(lex::Kind::RParen)?; self.depth -= 1;
        self.push_args(items.as_slice())
    }
    #[inline(never)]
    fn parse_paren(&mut self) -> PRes<u32> {
        self.op(2)?;
        // A parenthesized expression is never empty: `print()` fails on its `)`.
        let (start, count) = self.arg_list(false)?;
        let out = if count == 1 { self.prog.print_args.as_slice()[start as usize] } else { self.push_expr(Expr::Tuple(start, count))? };
        self.op(2)?; Ok(out)
    }
    /// `getline [var] [< restricted-source]`: only a plain name is a destination, so a
    /// following `$field` stays an ordinary concatenation operand (oracle, case 58).
    #[inline(never)]
    fn parse_getline(&mut self, pipe: Option<u32>) -> PRes<u32> {
        self.op_adv()?;
        let mut dest = u32::MAX;
        if self.cur.is(lex::Kind::Name) {
            let tok = self.op_adv()?;
            dest = self.intern_var(tok.span)?;
            self.op(1)?;
        }
        let src = if let Some(cmd) = pipe { cmd } else if self.cur.is(lex::Kind::Lt) {
            self.advance()?;
            self.op(1)?;
            self.parse_expr(16, false)?
        } else { u32::MAX };
        self.push_expr(Expr::Getline(dest, src, pipe.is_some()))
    }
    #[inline(never)]
    fn parse_primary(&mut self) -> PRes<u32> {
        use lex::Kind::*;
        let tok = self.cur;
        match tok.kind {
            Str | Regex => self.push_cur_text(tok.is(Regex)),
            Number => {
                let tok = self.op_adv()?;
                let v = parse_f64_prefix(&self.src[tok.span.0..tok.span.1]).unwrap_or(0.0);
                self.op(1)?;
                self.push_expr(Expr::Num(v))
            }
            Name => {
                let tok = self.op_adv()?;
                let vid = self.intern_var(tok.span)?;
                self.op(1)?;
                if self.cur.is(LBracket) {
                    let idx = self.parse_subscript()?;
                    self.push_expr(Expr::Arr(vid, idx))
                } else if self.cur.is(LParen) {
                    let (pstart, pcount) = self.arg_list(true)?;
                    self.push_expr(Expr::Call(vid, pstart, pcount))
                } else {
                    self.push_expr(Expr::Var(vid))
                }
            }
            Dollar => {
                self.op_adv()?;
                let inner = self.field_operand(true)?;
                self.push_expr(Expr::Field(inner))
            }
            Getline => self.parse_getline(None),
            Other => { self.op_adv()?; self.push_expr(Expr::Uninit) }
            LParen => self.parse_paren(),
            _ => self.unexpected(&tok),
        }
    }
}

const CONCAT_MASK: u128 = (1u128 << lex::Kind::Name as u8) | (1u128 << lex::Kind::Number as u8)
    | (1u128 << lex::Kind::Str as u8) | (1u128 << lex::Kind::Regex as u8) | (1u128 << lex::Kind::Other as u8)
    | (1u128 << lex::Kind::Inc as u8) | (1u128 << lex::Kind::Dec as u8) | (1u128 << lex::Kind::LParen as u8)
    | (1u128 << lex::Kind::Dollar as u8) | (1u128 << lex::Kind::Not as u8);

const ASSIGN_OPS: [AssignOp; 7] = [
    AssignOp::Eq, AssignOp::Bin(BinOp::Add), AssignOp::Bin(BinOp::Sub),
    AssignOp::Bin(BinOp::Mul), AssignOp::Bin(BinOp::Div), AssignOp::Bin(BinOp::Mod), AssignOp::Bin(BinOp::Pow),
];

fn assign_op(k: lex::Kind) -> Option<AssignOp> {
    ASSIGN_OPS.get((k as usize).wrapping_sub(lex::Kind::Assign as usize)).copied()
}

const INFIX_OPS: [(BinOp, u8, u8, bool); 17] = [
    (BinOp::Pow, 24, 23, false), (BinOp::Pow, 24, 23, false), (BinOp::Mul, 19, 20, false), (BinOp::Div, 19, 20, false),
    (BinOp::Mod, 19, 20, false), (BinOp::Add, 17, 18, false), (BinOp::Sub, 17, 18, false), (BinOp::Lt, 13, 14, false),
    (BinOp::Le, 13, 14, false), (BinOp::Eq, 13, 14, false), (BinOp::Ne, 13, 14, false), (BinOp::Ge, 13, 14, false),
    (BinOp::Gt, 13, 14, false), (BinOp::Match, 11, 12, false), (BinOp::NotMatch, 11, 12, false), (BinOp::And, 7, 8, true), (BinOp::Or, 5, 6, true),
];

fn infix_bin(k: lex::Kind, in_print: bool) -> Option<(BinOp, u8, u8, bool)> {
    if in_print && k == lex::Kind::Gt { return None; }
    INFIX_OPS.get((k as usize).wrapping_sub(lex::Kind::Caret as usize)).copied()
}

const BUILTIN_VARS: &[&[u8]] = &[
    b"OFS", b"ORS", b"OFMT", b"FS", b"SUBSEP", b"RSTART", b"RLENGTH", b"ARGC", b"NR", b"FNR", b"NF", b"FILENAME", b"ARGV", b"ENVIRON",
];

pub(crate) fn intern_var_name(prog: &mut Program, name: &[u8], budget: &Budget) -> Res<u32> {
    if let Some(pos) = BUILTIN_VARS.iter().position(|&v| v == name) {
        return Ok(pos as u32);
    }
    if let Some(pos) = prog.vars.iter().position(|v| v.as_slice() == name) {
        return Ok(BUILTIN_VARS.len() as u32 + pos as u32);
    }
    let idx = prog.var_count;
    prog.var_count = idx.checked_add(1).ok_or(Fail::Mem(MemError::Overflow))?;
    prog.vars.try_push(bytes_in(name, budget).map_err(Fail::Mem)?).map_err(Fail::Mem)?;
    Ok(idx)
}

#[inline(never)]
pub(crate) fn parse_program(src: &[u8], budget: &Budget, caps: &Caps, prog: &mut Program, work: &mut dyn FnMut(u64) -> Res<()>) -> Res<()> {
    work((src.len() as u64).div_ceil(256).max(1))?;
    let mut lex = lex::Lexer::new(src);
    let mut cur_text = KBytes::new_in(budget);
    let cur = lex.next_token(&mut cur_text).map_err(Fail::Mem)?;
    prog.var_count = BUILTIN_VARS.len() as u32;
    let mut fail = Fail::Output;
    let mut p = Parser { lex, src, budget, caps, cur, cur_text, tokens: 0, ops: 0, depth: 0, rec: 0, pipe_end: false, prog, work, fail: &mut fail };
    let r = p.program();
    if r.is_err() { return Err(fail); }
    Ok(())
}

/// Temporary native test entry for S1-S3 (spec section 2): parse and run `src`
/// over named preloaded `sources`, returning `(status, stdout, stderr)`.
#[cfg(test)]
pub(crate) fn run_sources(src: &[u8], sources: &[(&[u8], &[u8])], budget: &Budget, caps: &Caps) -> (i32, KBytes, KBytes) {
    let mut prog = Program::empty(budget);
    let mut noop = |_: u64| Ok(());
    let run = parse_program(src, budget, caps, &mut prog, &mut noop)
        .and_then(|()| eval::execute(budget, &prog, sources));
    match run {
        Ok(res) => res,
        Err(fail) => {
            let mut line = KBytes::new_in(budget);
            let code = match fail {
                Fail::Arith(m) => { line = m; let _ = line.try_push(b'\n'); 1 }
                Fail::CmdLimit { text, .. } => { let _ = line.try_extend_from_slice(b"bash: "); let _ = line.try_extend_from_slice(&text); let _ = line.try_push(b'\n'); 126 }
                Fail::RawLimit { text, .. } => { let _ = line.try_extend_from_slice(&text); let _ = line.try_push(b'\n'); 126 }
                _ => 1,
            };
            (code, KBytes::new_in(budget), line)
        }
    }
}

#[cfg(test)]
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
    fn s7_getline_forms() -> Result<(), String> {
        eq_src("BEGIN { print (getline v < \"b\"), v; print (getline), NR } { print NR, $0 }", &[(b"a", b"one\ntwo\n"), (b"b", b"x\ny")], (0, "1 x\n-1 0\n1 one\n2 two\n3 x\n4 y\n", ""))?;
        eq_src("{ n++; while ((getline) > 0) n++ } END { print n }", &[(b"", b"a\nb\nc\n")], (0, "3\n", ""))?;
        eq_src("BEGIN { while ((getline v < \"b\") > 0) c++; print c, (getline v < \"nope\") }", &[(b"b", b"x\ny")], (0, "2 -1\n", ""))?;
        eq_src("BEGIN { print (getline < \"b\"), $0, NR }", &[(b"b", b"x\ny")], (0, "1 x 0\n", ""))?;
        Ok(())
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
    #[test]
    fn functions_printf_and_redirects() -> Result<(), String> {
        let caps = roomy();
        eq("function f(x) { return x * 3 } BEGIN { print f(2) }", &caps, (0, "6\n", ""))?;
        eq("BEGIN { print f(2) } function f(x) { return x * 3 }", &caps, (0, "6\n", ""))?;
        eq("BEGIN { print g() } function g() { return \"a\" } function g() { return \"b\" }", &caps, (0, "b\n", ""))?;
        eq("function f(a, b) { a = 9; b = a + 1; return b } BEGIN { x = 1; print f(x), x }", &caps, (0, "10 1\n", ""))?;
        eq("function f(x) { if (x) return; return \"t\" } BEGIN { print \"[\" f(1) \"]\", \"[\" f(0) \"]\" }", &caps, (0, "[] [t]\n", ""))?;
        eq("function f(x) { x + 1 } BEGIN { print \"[\" f(5) \"]\" }", &caps, (0, "[]\n", ""))?;
        eq("function f(a) { a[1] = 1 } BEGIN { x = 5; f(x); print x, x[1] }", &caps, (0, "5 1\n", ""))?;
        eq("function f(a) { a[1] = \"n\" } BEGIN { f(z); print z[1], (1 in z) }", &caps, (0, "n 1\n", ""))?;
        eq("function f(a) { return a } BEGIN { n = 0; print \"[\" f(1, n++, n++) \"]\", \"n=\" n }", &caps, (0, "[1] n=0\n", ""))?;
        eq("BEGIN { n = 0; print \"[\" nosuch(n++) \"]\"; print \"n=\" n }", &caps, (0, "[]\nn=0\n", ""))?;
        eq("BEGIN { print close(\"x\"), close() }", &caps, (0, "0 0\n", ""))?;
        eq("BEGIN { n = 0; print close(n++), fflush(n++), n }", &caps, (0, "0 0 0\n", ""))?;
        eq("function length(x) { return 99 } BEGIN { print \"[\" length(\"abc\") \"]\" }", &caps, (0, "[3]\n", ""))?;
        eq("function sprintf(f) { return \"mine\" } BEGIN { print \"[\" sprintf(\"%d\", 42) \"]\" }", &caps, (0, "[42]\n", ""))?;
        eq("function g(a) { f(a) } function f(b) { b[1] = \"X\" } BEGIN { g(z); print z[1] }", &caps, (0, "X\n", ""))?;
        eq("function f(a, b) { a[1] = \"A\"; print \"[\" b[1] \"]\" } BEGIN { f(1, 2) }", &caps, (0, "[]\n", ""))?;
        eq("function f(NR) { return NR } BEGIN { NR = 5; print f(9), NR }", &caps, (0, "5 5\n", ""))?;
        eq_src("function f() { x = 1 } { return 5 } { print \"[\" f() \"]\" }", &[(b"", b"r1\n")], (0, "[]\n", ""))?;
        eq("function f() { exit 3 } function g() { return 7 } BEGIN { print f() + g() } END { print \"END\" }", &caps, (3, "7\nEND\n", ""))?;
        eq("function f() { exit 3 } function g() { print \"G\"; return 7 } BEGIN { print f() + g() } END { print \"END\" }", &caps, (3, "G\n0\nEND\n", ""))?;
        eq_src("function f() { next } function g() { print \"G\"; return 1 } { print f() + g() }", &[(b"", b"r1\n")], (0, "G\n0\n", ""))?;
        eq("BEGIN { print \"b\"; system(\"true\") }", &caps, (2, "b\n", "awk: system() is not supported - shell execution not allowed in sandboxed environment\n"))?;
        eq("BEGIN { print systime() }", &caps, (2, "", "awk: function 'systime()' is not implemented\n"))?;
        eq("function system(x) { return \"mine\" } BEGIN { print system(1) }", &caps, (2, "", "awk: system() is not supported - shell execution not allowed in sandboxed environment\n"))?;
        eq("BEGIN { printf \"%s|%d|%o|%x|%X|%c|%%\\n\", \"s\", 42, 8, 255, 255, \"A\" }", &caps, (0, "s|42|10|ff|FF|A|%\n", ""))?;
        eq("BEGIN { printf \"[%5s][%-5s][%.2f][%*d][%.*f]\\n\", \"ab\", \"ab\", 3.14159, 4, 42, 2, 3.14159 }", &caps, (0, "[   ab][ab   ][3.14][  42][3.14]\n", ""))?;
        eq("BEGIN { printf \"%2$s %1$s\\n\", \"one\", \"two\" }", &caps, (0, "two one\n", ""))?;
        eq("BEGIN { printf \"%s-\\n\", \"a\", \"b\" }", &caps, (0, "a-\n", ""))?;
        eq("BEGIN { printf \"%u|%q|%a|%b|%F|%n|\\n\", 1 }", &caps, (0, "%u|%q|%a|%b|%F|%n|\n", ""))?;
        eq("BEGIN { printf \"[%c]\\n\", 65 }", &caps, (0, "[A]\n", ""))?;
        eq("BEGIN { print \"x\" > \"f\"; print \"y\" }", &caps, (0, "y\n", ""))?;
        eq("function f() { print \"IN\"; return \"x\" } BEGIN { print f() > \"out\" }", &caps, (0, "IN\n", ""))?;
        eq("BEGIN { printf \"%s\", \"a\" > \"f\" }", &caps, (0, "", ""))?;
        eq("BEGIN { print 1 >> \"f\"; print 2 > \"f\" }", &caps, (0, "", ""))?;
        eq("BEGIN { printf }", &caps, (1, "", "awk: Unexpected token: RBRACE at line 1:16\n"))?;
        eq("BEGIN { printf() }", &caps, (1, "", "awk: Unexpected token: RPAREN at line 1:16\n"))?;
        eq("BEGIN { print >> \"f\" }", &caps, (0, "", ""))?;
        Ok(())
    }

    #[test]
    fn string_and_regex_builtins() -> Result<(), String> {
        let caps = roomy();
        check_in(&[
            ("{ print length(), length($0), length, length + 1 }", "hello\n", (0, "5 5  1\n", "")),
            ("BEGIN { a[1]=1; print length(\"\"), length(123), length(a), length(\"café\"), length(\"😀\") }", "", (0, "0 3 0 4 2\n", "")),
            ("BEGIN { print tolower(\"HeLLo!\"), toupper(\"café\"), toupper(\"ß\"), \"[\" tolower() toupper() \"]\" }", "", (0, "hello! CAFÉ SS []\n", "")),
            ("BEGIN { print \"[\" substr(\"abcdef\",2,3) \"]\", \"[\" substr(\"abcdef\",3) \"]\", \"[\" substr(\"abcdef\",0,2) \"]\", \"[\" substr(\"abcdef\",2,0) \"]\", \"[\" substr(\"abcdef\",9,2) \"]\" }", "", (0, "[bcd] [cdef] [ab] [] []\n", "")),
            ("BEGIN { print index(\"hello\",\"ll\"), index(\"hello\",\"z\"), index(\"hello\",\"\"), index(\"😀ab\",\"a\"), index(\"hi\") }", "", (0, "3 0 1 3 0\n", "")),
            ("BEGIN { a[9]=1; n=split(\"a:b\",a,\":\"); print n,(9 in a),a[1],a[2]; print split(\"\",a,\":\"),(1 in a),split(\"\",a,\"\") }", "", (0, "2 0 a b\n1 1 0\n", "")),
            ("BEGIN { n=split(\"  a  b\\tc  \",a); print n,\"[\" a[1] \"]\",\"[\" a[2] \"]\",\"[\" a[5] \"]\"; print split(\"a1b2c\",a,/[0-9]+/),a[2],split(\"a1b\",a,\"[0-9]+\"),split(\"a.b\",a,\".\"),a[2] }", "", (0, "5 [] [a] []\n3 b 1 2 b\n", "")),
            ("BEGIN { split(\"a1b\",a,/z*/) }", "", (2, "", "awk: start index out of bounds: 4\n")),
            ("BEGIN { r=match(\"foo123bar\",/[0-9]+/); print r,RSTART,RLENGTH; r=match(\"😀abc\",/abc/); print r,RSTART,RLENGTH; print match(\"abc\",\"[\"),RSTART,RLENGTH }", "", (0, "4 4 3\n3 3 3\n0 0 -1\n", "")),
            ("BEGIN { s=\"a1b2\"; print sub(/[0-9]/,\"X\",s),s; print gsub(/[0-9]/,\"Y\",s),s; a[1]=\"x\"; print gsub(/x/,\"y\",a[1]),a[1] }", "", (0, "1 aXb2\n1 aXbY\n0 x\n", "")),
            ("{ n=sub(/[0-9]/,\"X\"); print n,$0; OFS=\":\"; n=gsub(/[0-9]/,\"Y\",$2); print n,$0,NF }", "a1 b2 c3\n", (0, "1 aX b2 c3\n1:aX:bY:c3:3\n", "")),
            ("BEGIN { s=\"abc\"; print sub(/b/,\"[&]\",s),s; s=\"abc\"; print sub(/b/,\"\\\\&\",s),s; s=\"abc\"; print sub(/b/,\"\\\\\\\\&\",s),s }", "", (0, "1 a[b]c\n1 a&c\n1 a\\bc\n", "")),
            ("BEGIN { s=\"ab\"; print gsub(/z*/,\"X\",s),s; s=\"ab\"; print gsub(/^/,\"X\",s),s; s=\"ab\"; print gsub(/$/,\"X\",s),s; print sub(\"[\",\"X\",s),s }", "", (0, "3 XaXbX\n1 Xab\n1 abX\n0 abX\n", "")),
            ("BEGIN { s=\"a1b2c3\"; print gensub(/[0-9]/,\"X\",\"g\",s),s,gensub(/[0-9]/,\"X\",2,s),gensub(/[0-9]/,\"X\",0,s),gensub(/[0-9]/,\"X\",-1,s),gensub(/([a-z])([0-9])/,\"\\\\2:\\\\1:\\\\0:&\",\"g\",s) }", "", (0, "aXbXcX a1b2c3 a1bXc3 aXb2c3 a1b2c3 1:a:a1:a12:b:b2:b23:c:c3:c3\n", "")),
            ("function r() { return \"Z\" } { print $1, sub(/a/, r(), $0), $0 }", "ab\n", (0, "ab 1 Zb\n", "")),
            ("BEGIN { n=sub(/^/,\"X\",u); print n,\"[\" u \"]\" }", "", (0, "1 [X]\n", "")),
            ("BEGIN { print int(3.9), int(-3.9), int(\"42.7abc\"), int() }", "", (0, "3 -4 42 0\n", "")),
            ("BEGIN { print sqrt(16), sqrt(0), sqrt(-1), sqrt() }", "", (0, "4 0 0 0\n", "")),
            ("BEGIN { print sprintf(\"%d|%i|%o|%x|%X|%c|%s|%%\",42,-7,8,255,255,65,\"hi\") }", "", (0, "42|-7|10|ff|FF|A|hi|%\n", "")),
            ("BEGIN { print sprintf(\"[%*d][%.*f][%2$s-%1$03d]\",5,7,2,3.14159), sprintf(\"[%s]\",sprintf(\"%04d\",42)) }", "", (0, "[    7][3.14][7-005] [0042]\n", "")),
            ("BEGIN { print sprintf(\"%d,%d,%d,%d,%d,%d,%d\",1,2,3,4,5,6,7), sprintf() }", "", (0, "1,2,3,4,5,6,7 \n", "")),
            ("BEGIN { print exp(0), sprintf(\"%.6f\", exp(1)), exp(-1000), exp(1000), exp() }", "", (0, "1 2.718282 0 Infinity 1\n", "")),
            ("BEGIN { print log(1), sprintf(\"%.6f\", log(exp(1))), log(0), log(-1), log() }", "", (0, "0 1.000000 -Infinity 0 0\n", "")),
            ("BEGIN { print sin(0), cos(0), sprintf(\"%.6f %.6f\", sin(1), cos(1)), sin(), cos() }", "", (0, "0 1 0.841471 0.540302 0 0\n", "")),
            ("BEGIN { print sin(1e9), cos(1e9), sin(8389905), cos(8389905), sin(1e12), cos(1e12), sin(1e15), cos(1e15), sin(2^53), cos(2^53) }", "", (0, "0.545843 0.837887 -0.79847 0.602034 -0.611239 0.791446 0.858273 -0.513194 -0.848926 -0.528512\n", "")),
            ("BEGIN { print sin(1e16), cos(1e16), sin(1e18), cos(1e18), sin(1e22), cos(1e22), sin(1e50), cos(1e50), sin(1e300), cos(1e300), sin(1.7976931348623157e308), cos(1.7976931348623157e308), sin(-1e12), cos(-1e300), (sin(1e18)>=-1 && sin(1e18)<=1) }", "", (0, "0.779688 -0.626168 -0.992969 0.118372 -0.852201 0.523215 -0.4805 0.876995 -0.817882 -0.575386 0.00496195 -0.999988 0.611239 -0.575386 1\n", "")),
            ("BEGIN { m=-1*0; print (atan2(srand(m),-1) < 0) }", "", (0, "1\n", "")),
            ("BEGIN { print sprintf(\"%.6f %.6f %.6f\", atan2(0,1), atan2(1,0), atan2(0,-1)), atan2() }", "", (0, "0.000000 1.570796 3.141593 0\n", "")),
            ("BEGIN { a=srand(42); r1=rand(); r2=rand(); b=srand(42); r3=rand(); r4=rand(); print a,b,(r1==r3),(r2==r4),(r1>=0&&r1<1),(r2!=r1) }", "", (0, "42 42 1 1 1 1\n", "")),
            ("BEGIN { a=srand(1); b=srand(2); c=srand(); print a,b,(c!=b) }", "", (0, "1 2 1\n", "")),
            ("BEGIN { print sprintf(\"%.101f\", 1) }", "", (126, "", "awk: printf floating-point precision limit exceeded (100 digits)\n")),
            // B1: sub/gsub on field >= 1 writes back even on 0 matches when regex is valid.
            ("{ n=sub(/[0-9]/,\"X\",$5); print n,NF,\"[\" $0 \"]\" }", "a1 b2\n", (0, "0 5 [a1 b2   ]\n", "")),
            ("{ n=gsub(/[0-9]/,\"X\",$5); print n,NF,\"[\" $0 \"]\" }", "a1 b2\n", (0, "0 5 [a1 b2   ]\n", "")),
            ("{ OFS=\":\"; n=sub(/z/,\"X\",$5); print n,NF,\"[\" $0 \"]\" }", "a1 b2\n", (0, "0:5:[a1:b2:::]\n", "")),
            ("{ OFS=\":\"; n=sub(/z/,\"X\",$2); print n,NF,\"[\" $0 \"]\" }", "a1   b2\n", (0, "0:2:[a1:b2]\n", "")),
            ("{ OFS=\":\"; n=sub(/z/,\"X\",$0); print n,NF,\"[\" $0 \"]\" }", "a1 b2\n", (0, "0:2:[a1 b2]\n", "")),
            ("{ OFS=\":\"; n=sub(\"[\",\"X\",$5); print n,NF,\"[\" $0 \"]\" }", "a1 b2\n", (0, "0:2:[a1 b2]\n", "")),
            // B2: unary operators directly after $.
            ("{ x=3; print \"[\" $-1 \"]\", \"[\" $+1 \"]\", \"[\" $!0 \"]\", \"[\" $--x \"]\", x, \"[\" $-1+2 \"]\", \"[\" $$-1 \"]\"; $-1=\"z\"; print NF, \"[\" $0 \"]\" }", "a1 b2\n", (0, "[] [a1] [a1] [b2] 2 [2] [a1 b2]\n2 [a1 b2]\n", "")),
            // B3a: astral surrogate-half rendering emits U+FFFD (V131).
            ("BEGIN { n=split(\"a😀b\",a,\"\"); print n, length(a[2]), a[2]==\"\u{fffd}\", a[3]==\"\u{fffd}\", substr(\"a😀b\",2,1)==\"\u{fffd}\" }", "", (0, "4 1 1 1 1\n", "")),
            // Round 2: ^ inside the $ operand, gensub \n and \t, final sigma, negative field write-back.
            ("{ x=2; print $+2^2, $!0^2, $x^2, $(2)^2, $++x^2, $2^3^0, $x++^2, $+2*2, $-1+2, x; $+2^2=\"z\"; $2^2++; print }", "a b c d e\n", (0, "d a d d d b 0 2 2 2\na 1 c 1 e\n", "")),
            ("{ print $2^-1 }", "a\n", (1, "", "awk: Unexpected token in field index: MINUS at line 1:12\n")),
            ("BEGIN { s=\"b\"; sub(/b/,\"\\\\n\\\\t\",s); print s gensub(/b/,\"<\\\\n\\\\t\\\\r>\",\"g\",\"b\"); print tolower(\"ΟΔΟΣ ΣΑΣ ΑΣ.Α ǅΣ Σ\") }", "", (0, "nt<\n\tr>\nοδος σας ασ.α ǆς σ\n", "")),
            ("{ OFS=\"-\"; n=sub(/^/,\"X\",$(-0.5)); print n,$0; $0=\"a   b\"; n=gsub(/q/,\"X\",$-1); print n,NF,$0; $0=\"a   b\"; n=sub(/q/,\"X\",$0.5); print n,$0 }", "a   b\n", (0, "1-a-b\n0-2-a-b\n0-a   b\n", "")),
            ("BEGIN { print index(\"aabaabaac\",\"aabaac\"), split(\"aabaabaacxaabaac\",q,\"aabaac\"), q[1], q[2], split(\"aaa\",q,\"aa\"), q[2] }", "", (0, "4 3 aab x 2 a\n", "")),
        ])?;
        // Pool stays bounded across repeated string builtin calls.
        let budget = Budget::root(crate::mem::LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
        let src = b"BEGIN { s=\"a1b2\"; for(i=0;i<500;i++) { t=tolower(toupper(substr(gensub(/[0-9]/,\"X\",\"g\",s),1,4))); n=split(t,a,\"\"); m=match(t,/x/); } print n,m }";
        let (code, out, err) = run_sources(src, &[], &budget, &caps);
        if (code, out.as_slice(), err.as_slice()) != (0, b"4 2\n", b"") {
            return Err(format!("loop failed: {code} {out:?} {err:?}"));
        }
        Ok(())
    }

}
