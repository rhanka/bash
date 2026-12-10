use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};
use crate::fiber::BYTE_CHUNK;
use crate::limits::I_WORK_UNITS;
use crate::mem::{Budget, MemError};
use crate::regex::{
    decode_scalar, BreDialect, CompileLimits, CompiledRegex, MatchError, RegexError, RegexFlags,
    RegexMode, Span,
};
use crate::util::bytes_in;
use core::cmp::Ordering;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "expr",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

const CMP_OPS: &[&[u8]] = &[b"=", b"!=", b"<", b"<=", b">", b">="];
const ADD_OPS: &[&[u8]] = &[b"+", b"-"];
const MUL_OPS: &[&[u8]] = &[b"*", b"/", b"%"];

/// A kernel failure, or one `expr: <text>` diagnostic line with status 2 (spec 5.5.5).
enum XErr {
    Fail(Fail),
    Diag(&'static [u8]),
}

type XResult<T> = Result<T, XErr>;

impl From<Fail> for XErr {
    fn from(f: Fail) -> Self { Self::Fail(f) }
}

impl From<MemError> for XErr {
    fn from(e: MemError) -> Self { Self::Fail(Fail::Mem(e)) }
}

fn diag(text: &'static [u8]) -> XErr { XErr::Diag(text) }

fn syntax() -> XErr { diag(b"syntax error") }

/// `(negative, digits)` when `s` is an integer: an optional `-`, then ASCII digits only.
fn digits_of(s: &[u8]) -> Option<(bool, &[u8])> {
    let (neg, d) = if s.first() == Some(&b'-') {
        (true, s.get(1..).unwrap_or(b""))
    } else {
        (false, s)
    };
    if d.is_empty() || !d.iter().all(|b| b.is_ascii_digit()) { None } else { Some((neg, d)) }
}

/// Null: the empty string, or an integer whose digits are all `0` (`0`, `00`, `-0`).
fn is_null(s: &[u8]) -> bool {
    s.is_empty() || matches!(digits_of(s), Some((_, d)) if d.iter().all(|&b| b == b'0'))
}

fn parse_i64(s: &[u8]) -> XResult<i64> {
    let Some((neg, d)) = digits_of(s) else { return Err(diag(b"non-integer argument")) };
    let mut mag: u64 = 0;
    for &b in d {
        mag = mag
            .checked_mul(10)
            .and_then(|m| m.checked_add(u64::from(b - b'0')))
            .ok_or_else(|| diag(b"integer result out of range"))?;
    }
    if mag > (i64::MAX as u64) + u64::from(neg) {
        return Err(diag(b"integer result out of range"));
    }
    Ok(match i64::try_from(mag) {
        Ok(m) if neg => -m,
        Ok(m) => m,
        Err(_) => i64::MIN,
    })
}

fn strip_zeros(d: &[u8]) -> &[u8] {
    let mut i = 0usize;
    while d.get(i) == Some(&b'0') { i += 1; }
    d.get(i..).unwrap_or(b"")
}

/// Two integers compare as numbers, exactly, whatever their length; else as byte strings.
fn cmp_values(a: &[u8], b: &[u8]) -> Ordering {
    let (Some((na, da)), Some((nb, db))) = (digits_of(a), digits_of(b)) else { return a.cmp(b) };
    let (da, db) = (strip_zeros(da), strip_zeros(db));
    let (na, nb) = (na && !da.is_empty(), nb && !db.is_empty());
    if na != nb { return if na { Ordering::Less } else { Ordering::Greater }; }
    let ord = da.len().cmp(&db.len()).then_with(|| da.cmp(db));
    if na { ord.reverse() } else { ord }
}

fn num_value(budget: &Budget, n: u64) -> XResult<KBytes> {
    let mut buf = [0u8; 20];
    Ok(bytes_in(support::fmt_u64(n, &mut buf), budget)?)
}

fn int_value(budget: &Budget, n: i64) -> XResult<KBytes> {
    if n >= 0 { return num_value(budget, n as u64); }
    let mut buf = [0u8; 20];
    let digits = support::fmt_u64(n.unsigned_abs(), &mut buf);
    let mut out = KBytes::with_capacity_in(digits.len().saturating_add(1), budget)?;
    out.try_push(b'-')?;
    out.try_extend_from_slice(digits)?;
    Ok(out)
}

/// Characters are UTF-8 scalars; an invalid byte is one character (section 4.5 rule 7).
fn count_chars(s: &[u8]) -> u64 {
    let (mut at, mut n) = (0usize, 0u64);
    while at < s.len() {
        at = at.saturating_add(decode_scalar(s, at).1);
        n = n.saturating_add(1);
    }
    n
}

fn substr_value(budget: &Budget, s: &[u8], pos: i64, len: i64) -> XResult<KBytes> {
    if pos <= 0 || len <= 0 { return Ok(KBytes::new_in(budget)); }
    let skip = (pos - 1) as u64;
    let stop = skip.saturating_add(len as u64);
    let (mut at, mut idx, mut start) = (0usize, 0u64, None);
    while at < s.len() {
        if idx == skip { start = Some(at); }
        if idx == stop { break; }
        at = at.saturating_add(decode_scalar(s, at).1);
        idx = idx.saturating_add(1);
    }
    match start {
        Some(b) => Ok(bytes_in(s.get(b..at).unwrap_or(b""), budget)?),
        None => Ok(KBytes::new_in(budget)),
    }
}

fn index_value(budget: &Budget, s: &[u8], chars: &[u8]) -> XResult<KBytes> {
    // Decode CHARS once into budgeted spans, then test each scalar of `s`.
    let mut units = KVec::new_in(budget);
    let mut c = 0usize;
    while c < chars.len() {
        let cs = decode_scalar(chars, c).1;
        units.try_push(Span { start: c, end: c.saturating_add(cs) })?;
        c = c.saturating_add(cs);
    }
    let (mut at, mut idx) = (0usize, 0u64);
    while at < s.len() {
        let step = decode_scalar(s, at).1;
        idx = idx.saturating_add(1);
        if let Some(unit) = s.get(at..at.saturating_add(step)) {
            for sp in units.as_slice() {
                if chars.get(sp.start..sp.end) == Some(unit) { return num_value(budget, idx); }
            }
        }
        at = at.saturating_add(step);
    }
    num_value(budget, 0)
}

/// Recursive descent over the argument tokens, evaluating as it parses (spec 5.5.1).
/// With `live` false the operand is only parsed: the short-circuited right side of
/// `|` or `&` reports syntax errors but applies no operator (spec 5.5.3).
struct Parser<'a, 'b> {
    ctx: &'a mut CmdCtx<'b>,
    args: &'a [KBytes],
    pos: usize,
    depth: u32,
}

impl Parser<'_, '_> {
    fn budget(&self) -> Budget { self.ctx.live_budget().clone() }

    fn peek(&self) -> Option<&[u8]> { self.args.get(self.pos).map(KBytes::as_slice) }

    fn at(&self, tok: &[u8]) -> bool { self.peek() == Some(tok) }

    fn const_value(&self, text: &[u8]) -> XResult<KBytes> { Ok(bytes_in(text, &self.budget())?) }

    fn parse_or(&mut self, live: bool) -> XResult<KBytes> {
        let mut left = self.parse_and(live)?;
        while self.at(b"|") {
            self.pos = self.pos.saturating_add(1);
            let right = self.parse_and(live && is_null(left.as_slice()))?;
            if live && is_null(left.as_slice()) {
                left = if is_null(right.as_slice()) { self.const_value(b"0")? } else { right };
            }
        }
        Ok(left)
    }

    fn parse_and(&mut self, live: bool) -> XResult<KBytes> {
        let mut left = self.parse_cmp(live)?;
        while self.at(b"&") {
            self.pos = self.pos.saturating_add(1);
            let right = self.parse_cmp(live && !is_null(left.as_slice()))?;
            if live && (is_null(left.as_slice()) || is_null(right.as_slice())) {
                left = self.const_value(b"0")?;
            }
        }
        Ok(left)
    }

    /// One left-associative binary level: `sub (op sub)*` over `ops`.
    fn parse_bin(
        &mut self,
        live: bool,
        sub: fn(&mut Self, bool) -> XResult<KBytes>,
        ops: &[&[u8]],
        apply: fn(&Self, &[u8], &[u8], &[u8]) -> XResult<KBytes>,
    ) -> XResult<KBytes> {
        let args = self.args;
        let mut left = sub(self, live)?;
        loop {
            let Some(op) = args.get(self.pos).map(KBytes::as_slice) else { break };
            if !ops.contains(&op) { break; }
            self.pos = self.pos.saturating_add(1);
            let right = sub(self, live)?;
            if live { left = apply(self, left.as_slice(), right.as_slice(), op)?; }
        }
        Ok(left)
    }

    fn apply_cmp(&self, left: &[u8], right: &[u8], op: &[u8]) -> XResult<KBytes> {
        let (want, strict) = match op {
            b"=" | b"!=" => (Ordering::Equal, true),
            b"<" => (Ordering::Less, true),
            b"<=" => (Ordering::Less, false),
            b">" => (Ordering::Greater, true),
            _ => (Ordering::Greater, false),
        };
        let ord = cmp_values(left, right);
        let hit = ord == want || (!strict && ord == Ordering::Equal);
        self.const_value(if hit != (op == b"!=") { b"1" } else { b"0" })
    }

    fn apply_arith(&self, left: &[u8], right: &[u8], op: &[u8]) -> XResult<KBytes> {
        self.arith(left, right, op.first().copied().unwrap_or(b'*'))
    }

    fn parse_cmp(&mut self, live: bool) -> XResult<KBytes> {
        self.parse_bin(live, Self::parse_add, CMP_OPS, Self::apply_cmp)
    }

    fn parse_add(&mut self, live: bool) -> XResult<KBytes> {
        self.parse_bin(live, Self::parse_mul, ADD_OPS, Self::apply_arith)
    }

    fn parse_mul(&mut self, live: bool) -> XResult<KBytes> {
        self.parse_bin(live, Self::parse_colon, MUL_OPS, Self::apply_arith)
    }

    /// Checked signed 64-bit arithmetic; `/` truncates toward zero, `%` takes the
    /// sign of its left operand (the semantics of the Rust operators).
    fn arith(&self, a: &[u8], b: &[u8], op: u8) -> XResult<KBytes> {
        let (x, y) = (parse_i64(a)?, parse_i64(b)?);
        let r = match op {
            b'+' => x.checked_add(y),
            b'-' => x.checked_sub(y),
            b'*' => x.checked_mul(y),
            b'/' if y == 0 => return Err(diag(b"division by zero")),
            b'/' => x.checked_div(y),
            _ if y == 0 => return Err(diag(b"division by zero")),
            _ if y == -1 => Some(0),
            _ => x.checked_rem(y),
        };
        match r {
            Some(v) => int_value(&self.budget(), v),
            None => Err(diag(b"integer result out of range")),
        }
    }

    fn parse_colon(&mut self, live: bool) -> XResult<KBytes> {
        let mut left = self.parse_primary(live)?;
        while self.at(b":") {
            self.pos = self.pos.saturating_add(1);
            let right = self.parse_primary(live)?;
            if live { left = self.match_op(left.as_slice(), right.as_slice())?; }
        }
        Ok(left)
    }

    /// `STRING : REGEX`: anchored at offset 0 in the `Expr` dialect. Without a
    /// capture group the result is the matched character count or `0`; with a
    /// group it is the group text, or the empty string (spec 5.5.4).
    fn match_op(&mut self, string: &[u8], pattern: &[u8]) -> XResult<KBytes> {
        let budget = self.budget();
        let mut re = match CompiledRegex::compile(
            pattern,
            RegexMode::Basic(BreDialect::Expr),
            RegexFlags::default(),
            CompileLimits::default(),
            &budget,
        ) {
            Ok(re) => re,
            Err(RegexError::Mem(e)) => return Err(e.into()),
            Err(_) => return Err(diag(b"Invalid regular expression")),
        };
        let grouped = re.capture_count() > 0;
        let caps = {
            let mut work = |u: u64| self.ctx.charge_work(u).map_err(|_| ());
            match re.captures_at(string, 0, &budget, &mut work) {
                Ok(c) => c,
                Err(MatchError::Mem(e)) => return Err(e.into()),
                Err(_) => return Err(Fail::Work.into()),
            }
        };
        // Reduce the captures to `Copy` spans at once; holding the owned capture
        // value across the allocations below would add a drop glue function.
        let (full_end, group1) = match caps {
            Some(c) if c.full().start == 0 => (Some(c.full().end), c.group(1)),
            _ => (None, None),
        };
        match (grouped, full_end) {
            (true, Some(_)) => match group1 {
                Some(sp) => Ok(bytes_in(string.get(sp.start..sp.end).unwrap_or(b""), &budget)?),
                None => Ok(KBytes::new_in(&budget)),
            },
            (true, None) => Ok(KBytes::new_in(&budget)),
            (false, Some(end)) => num_value(&budget, count_chars(string.get(..end).unwrap_or(b""))),
            (false, None) => num_value(&budget, 0),
        }
    }

    /// One keyword argument, itself a level 7 operand; the depth bound keeps the
    /// native stack finite on adversarial nesting.
    fn nested_primary(&mut self, live: bool) -> XResult<KBytes> {
        self.depth = self.depth.saturating_add(1);
        if self.depth > 100 { return Err(syntax()); }
        let v = self.parse_primary(live);
        self.depth = self.depth.saturating_sub(1);
        v
    }

    fn parse_primary(&mut self, live: bool) -> XResult<KBytes> {
        let args = self.args;
        let Some(arg) = args.get(self.pos) else { return Err(syntax()) };
        match arg.as_slice() {
            b"(" => {
                self.pos = self.pos.saturating_add(1);
                self.depth = self.depth.saturating_add(1);
                if self.depth > 100 { return Err(syntax()); }
                let v = self.parse_or(live);
                self.depth = self.depth.saturating_sub(1);
                let v = v?;
                if !self.at(b")") { return Err(syntax()); }
                self.pos = self.pos.saturating_add(1);
                Ok(v)
            }
            b"match" => {
                self.pos = self.pos.saturating_add(1);
                let s = self.nested_primary(live)?;
                let r = self.nested_primary(live)?;
                if live { self.match_op(s.as_slice(), r.as_slice()) } else { Ok(s) }
            }
            b"substr" => {
                self.pos = self.pos.saturating_add(1);
                let s = self.nested_primary(live)?;
                let p = self.nested_primary(live)?;
                let l = self.nested_primary(live)?;
                if live {
                    substr_value(&self.budget(), s.as_slice(), parse_i64(p.as_slice())?, parse_i64(l.as_slice())?)
                } else {
                    Ok(s)
                }
            }
            b"index" => {
                self.pos = self.pos.saturating_add(1);
                let s = self.nested_primary(live)?;
                let c = self.nested_primary(live)?;
                if !live { return Ok(s); }
                let units = (s.len() as u64).saturating_add(c.len() as u64);
                if self.ctx.charge_work(units).is_err() {
                    let max = self.ctx.limits().vals.get(I_WORK_UNITS).copied().unwrap_or(u64::MAX);
                    return Err(support::limit(self.ctx, "expr index", "work work", max, false, "maxWorkUnits").into());
                }
                index_value(&self.budget(), s.as_slice(), c.as_slice())
            }
            b"length" => {
                self.pos = self.pos.saturating_add(1);
                let s = self.nested_primary(live)?;
                if live { num_value(&self.budget(), count_chars(s.as_slice())) } else { Ok(s) }
            }
            tok => {
                self.pos = self.pos.saturating_add(1);
                Ok(bytes_in(tok, &self.budget())?)
            }
        }
    }
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if args.is_empty() { return support::usage_error(ctx, "expr", b"missing operand", 2); }
    let budget = ctx.live_budget().clone();
    let value = if args.len() == 1 {
        // Exactly one argument: it is the value, whatever its text.
        match args.get(0) {
            Some(a) => bytes_in(a.as_slice(), &budget)?,
            None => KBytes::new_in(&budget),
        }
    } else {
        let parsed = {
            let mut parser = Parser { ctx: &mut *ctx, args: &args, pos: 0, depth: 0 };
            match parser.parse_or(true) {
                Ok(_) if parser.pos != parser.args.len() => Err(syntax()),
                other => other,
            }
        };
        match parsed {
            Ok(v) => v,
            Err(XErr::Diag(text)) => return support::usage_error(ctx, "expr", text, 2),
            Err(XErr::Fail(f)) => return Err(f),
        }
    };
    let total = (value.len() as u64).saturating_add(1);
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }
    ctx.stdout(value.as_slice())?;
    ctx.stdout(b"\n")?;
    Ok(CmdPoll::Done(if is_null(value.as_slice()) { 1 } else { 0 }))
}
