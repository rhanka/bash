//! The single date grammar of sections 5.8.1 and 5.23 (owner S2; created here under the
//! identical-file rule for S5 `touch`). It contains no command name and prints nothing.
use crate::format::civil_from_timestamp;

/// The JavaScript date bound: a result must satisfy |ms| <= MAX_MS or it is invalid.
const MAX_MS: i64 = 8_640_000_000_000_000;
const DAY_MS: i64 = 86_400_000;

/// Days from civil (Howard Hinnant's algorithm, as `kernel::format` uses inverse): the shared
/// civil->epoch conversion both parsers and only they use.
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = i64::from(if m > 2 { m - 3 } else { m + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn check_ms(ms: i64) -> Option<i64> {
    if (-MAX_MS..=MAX_MS).contains(&ms) { Some(ms) } else { None }
}

/// Between `min` and `max` ASCII digits at the head of `t`: the value and the rest.
fn digits(t: &[u8], min: usize, max: usize) -> Option<(i64, &[u8])> {
    let (mut n, mut c) = (0i64, 0usize);
    while c < max {
        match t.get(c) {
            Some(&b) if b.is_ascii_digit() => { n = n * 10 + i64::from(b - b'0'); c += 1; }
            _ => break,
        }
    }
    if c < min { return None; }
    t.get(c..).map(|rest| (n, rest))
}

/// HH:MM[:SS[.fff]] at the head of `t` (the field rules of section 5.8.1): ms of day and the
/// rest. With `frac` false a `.fff` part is not consumed (rows 6 and 7 have none).
fn parse_time(t: &[u8], frac: bool) -> Option<(i64, &[u8])> {
    let (h, r) = digits(t, 1, 2)?;
    if h > 24 { return None; }
    let (m, r) = digits(r.strip_prefix(b":")?, 2, 2)?;
    if m > 59 { return None; }
    let (s, r) = match r.strip_prefix(b":") {
        Some(r2) => {
            let (s, r3) = digits(r2, 2, 2)?;
            if s > 59 { return None; }
            (s, r3)
        }
        None => (0, r),
    };
    let (fms, has_frac, r) = match (frac, r.strip_prefix(b".")) {
        (true, Some(r2)) => {
            let (f, r3) = digits(r2, 1, 3)?;
            let n = r2.len() - r3.len();
            (f * match 3 - n { 1 => 10, 2 => 100, _ => 1 }, true, r3)
        }
        _ => (0, false, r),
    };
    // Round-2 field bounds: hour 24 only as the single instant 24:00[:00].
    if h == 24 && (m != 0 || s != 0 || has_frac) { return None; }
    Some(((h * 3600 + m * 60 + s) * 1000 + fms, r))
}

/// An offset `Z` or `+HH:MM`, `-HH:MM`, `+HHMM`, `-HHMM` at the head of `t`: the east ms to
/// subtract from the naive reading, and the rest.
fn parse_offset(t: &[u8]) -> Option<(i64, &[u8])> {
    if let Some(r) = t.strip_prefix(b"Z") { return Some((0, r)); }
    let (sign, r) = match t.first() {
        Some(b'+') => (1i64, t.get(1..)?),
        Some(b'-') => (-1i64, t.get(1..)?),
        _ => return None,
    };
    let (h, r) = digits(r, 1, 2)?;
    let (m, r) = match r.strip_prefix(b":") {
        Some(r2) => digits(r2, 2, 2)?,
        None => digits(r, 2, 2)?,
    };
    if m > 59 { return None; }
    Some((sign * (h * 3600 + m * 60) * 1000, r))
}

/// The epoch ms of a civil date at `ms_of_day` past its midnight (the day rolls over through
/// `days_from_civil`, section 5.8.1).
fn fields_ms(y: i64, mo: i64, d: i64, ms_of_day: i64) -> Option<i64> {
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) { return None; }
    let days = days_from_civil(y, u32::try_from(mo).ok()?, u32::try_from(d).ok()?);
    check_ms(days.checked_mul(DAY_MS)?.checked_add(ms_of_day)?)
}

/// Row 1 of section 5.8.1: `@`, an optional `-`, ASCII digits, and nothing else.
fn parse_epoch(r: &[u8]) -> Option<i64> {
    let (neg, r) = match r.first() {
        Some(b'-') => (true, r.get(1..)?),
        _ => (false, r),
    };
    let (mut acc, mut any) = (0i64, false);
    for &b in r {
        if !b.is_ascii_digit() { return None; }
        any = true;
        acc = acc * 10 + i64::from(b - b'0');
        if acc > MAX_MS / 1000 { return None; }
    }
    if !any { return None; }
    check_ms((if neg { -acc } else { acc }).checked_mul(1000)?)
}

/// Rows 4 and 5 of section 5.8.1: `YYYY-MM-DD` or `YYYY/MM/DD` (the year is 1 to 6 digits),
/// the `-` form optionally followed by `T` or one space, a time, and an offset.
fn parse_year_first(t: &[u8]) -> Option<i64> {
    let (y, r) = digits(t, 1, 6)?;
    let sep = *r.first()?;
    if sep != b'-' && sep != b'/' { return None; }
    let (mo, r) = digits(r.get(1..)?, 1, 2)?;
    if r.first() != Some(&sep) { return None; }
    let (d, r) = digits(r.get(1..)?, 1, 2)?;
    if r.is_empty() { return fields_ms(y, mo, d, 0); }
    if sep != b'-' { return None; }
    let r = match r.first() {
        Some(b'T') | Some(b' ') => r.get(1..)?,
        _ => return None,
    };
    let (ms, r) = parse_time(r, true)?;
    let (off, r) = if r.is_empty() { (0, r) } else { parse_offset(r)? };
    if !r.is_empty() { return None; }
    fields_ms(y, mo, d, ms - off)
}

/// Row 6 of section 5.8.1: `MM/DD/YYYY`, optionally one space and `HH:MM` or `HH:MM:SS`.
fn parse_month_first(t: &[u8]) -> Option<i64> {
    let (mo, r) = digits(t, 1, 2)?;
    if r.first() != Some(&b'/') { return None; }
    let (d, r) = digits(r.get(1..)?, 1, 2)?;
    if r.first() != Some(&b'/') { return None; }
    let (y, r) = digits(r.get(1..)?, 4, 4)?;
    let ms = if r.is_empty() {
        0
    } else {
        let (ms, r2) = parse_time(r.strip_prefix(b" ")?, false)?;
        if !r2.is_empty() { return None; }
        ms
    };
    fields_ms(y, mo, d, ms)
}

