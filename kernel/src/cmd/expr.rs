use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, MemError};
use crate::util::bytes_in;
use core::cmp::Ordering;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "expr",
    kind: CommandKind::Standard,
    flags: &[],
    start,
}];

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
        return support::usage_error(ctx, "expr", b"syntax error", 2);
    };
    let total = (value.len() as u64).saturating_add(1);
    ctx.charge_work(total.div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(total) { return Err(Fail::Output); }
    ctx.stdout(value.as_slice())?;
    ctx.stdout(b"\n")?;
    Ok(CmdPoll::Done(if is_null(value.as_slice()) { 1 } else { 0 }))
}
