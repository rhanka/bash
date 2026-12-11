//! The single date grammar of sections 5.8.1 and 5.23 (owner S2; created here by `touch`, the
//! first slice to need it — erratum E3, section 2.4 item 3: later slices rebase onto this file).
//! It contains no command name and prints nothing.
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

const MONTHS: [&[u8]; 12] = [
    b"january", b"february", b"march", b"april", b"may", b"june",
    b"july", b"august", b"september", b"october", b"november", b"december",
];

/// A month word at the head of `t`: at least three letters, case-insensitively a prefix of an
/// English month name (section 5.8.1 row 7). The month number and the rest.
fn month_number(t: &[u8]) -> Option<(i64, &[u8])> {
    let mut c = 0usize;
    while matches!(t.get(c), Some(b) if b.is_ascii_alphabetic()) { c += 1; }
    if c < 3 { return None; }
    let tok = t.get(..c)?;
    for (i, name) in MONTHS.iter().enumerate() {
        if name.len() >= c && name.iter().zip(tok.iter()).all(|(&a, &b)| a == b.to_ascii_lowercase()) {
            return t.get(c..).map(|rest| (i64::try_from(i + 1).unwrap_or(0), rest));
        }
    }
    None
}

/// The tail of a row-7 date after its four-digit year: empty, or one space and a time.
fn finish_named(y: i64, mo: i64, d: i64, r: &[u8]) -> Option<i64> {
    if r.is_empty() { return fields_ms(y, mo, d, 0); }
    let (ms, r2) = parse_time(r.strip_prefix(b" ")?, false)?;
    if !r2.is_empty() { return None; }
    fields_ms(y, mo, d, ms)
}

/// Row 7 of section 5.8.1: `D Mon YYYY` or `Mon D[,] YYYY`, optionally one space and a time.
fn parse_month_name(t: &[u8]) -> Option<i64> {
    if let Some((d, r)) = digits(t, 1, 2) {
        if let Some((mo, r)) = r.strip_prefix(b" ").and_then(month_number) {
            if let Some((y, r)) = r.strip_prefix(b" ").and_then(|r| digits(r, 4, 4)) {
                return finish_named(y, mo, d, r);
            }
        }
    }
    let (mo, r) = month_number(t)?;
    let (d, r) = digits(r.strip_prefix(b" ")?, 1, 2)?;
    let r = r.strip_prefix(b", ").or_else(|| r.strip_prefix(b" "))?;
    let (y, r) = digits(r, 4, 4)?;
    finish_named(y, mo, d, r)
}

/// Parses the date grammar of section 5.8.1 against `now_ms` (for the four relative keywords),
/// as UTC. `Some(ms)` is a Unix epoch millisecond value inside the JS date range; `None` is
/// "invalid date". The first matching row wins.
pub(crate) fn parse_date_ms(text: &[u8], now_ms: i64) -> Option<i64> {
    if let Some(r) = text.strip_prefix(b"@") { return parse_epoch(r); }
    match text {
        b"now" | b"today" => return check_ms(now_ms),
        b"tomorrow" => return check_ms(now_ms.checked_add(DAY_MS)?),
        b"yesterday" => return check_ms(now_ms.checked_sub(DAY_MS)?),
        _ => {}
    }
    parse_year_first(text)
        .or_else(|| parse_month_first(text))
        .or_else(|| parse_month_name(text))
}

/// Parses the POSIX stamp of section 5.23 (`[[CC]YY]MMDDhhmm[.ss]`) as UTC, against `now_ms`
/// for the year. The seconds part is exactly two digits when present. Field overflows roll
/// over like section 5.8.1; the seconds default to 0.
pub(crate) fn parse_stamp_ms(text: &[u8], now_ms: i64) -> Option<i64> {
    let (main, sec) = match text.iter().position(|&b| b == b'.') {
        Some(p) => {
            let (sec, rest) = digits(text.get(p + 1..)?, 2, 2)?;
            if !rest.is_empty() { return None; }
            (text.get(..p)?, sec)
        }
        None => (text, 0),
    };
    if sec > 59 { return None; }
    let (year, f) = match main.len() {
        8 => (civil_from_timestamp(now_ms.div_euclid(1000), 0).year, main),
        10 => {
            let yy = digits(main, 2, 2)?.0;
            (if yy < 69 { 2000 + yy } else { 1900 + yy }, main.get(2..)?)
        }
        12 => (digits(main, 4, 4)?.0, main.get(4..)?),
        _ => return None,
    };
    let (mo, f) = digits(f, 2, 2)?;
    let (d, f) = digits(f, 2, 2)?;
    let (h, f) = digits(f, 2, 2)?;
    let (mi, _) = digits(f, 2, 2)?;
    if mi > 59 || h > 24 || (h == 24 && (mi != 0 || sec != 0)) { return None; }
    fields_ms(year, mo, d, (h * 3600 + mi * 60 + sec) * 1000)
}

#[cfg(test)]
mod tests {
    use super::{days_from_civil, parse_date_ms, parse_stamp_ms};

    #[test]
    fn grammar_rows() -> Result<(), String> {
        let dates: &[(&[u8], i64, Option<i64>)] = &[
            (b"@0", 0, Some(0)), (b"@-1", 0, Some(-1000)), (b"@0.5", 0, None),
            (b"now", 42, Some(42)), (b"today", 42, Some(42)),
            (b"tomorrow", 0, Some(86_400_000)), (b"yesterday", 0, Some(-86_400_000)),
            (b"2024-01-02", 0, Some(1_704_153_600_000)),
            (b"2024-02-30", 0, Some(1_709_251_200_000)),
            (b"2024-13-01", 0, None), (b"2024-01-02 25:00", 0, None),
            (b"2024-01-32", 0, None), (b"2024-01-02 24:00", 0, Some(1_704_240_000_000)),
            (b"2024-01-02 24:01", 0, None), (b"2024-01-02 23:59:60", 0, None),
            (b"2024-01-02 23:59:59", 0, Some(1_704_239_999_000)),
            (b"Wed, 01 Jan 2025 00:00:00 GMT", 0, None),
            (b"Jan 2 2024", 0, Some(1_704_153_600_000)),
            (b"2 Jan 2024", 0, Some(1_704_153_600_000)),
            (b"01/02/2024", 0, Some(1_704_153_600_000)),
            (b"garbage", 0, None), (b"", 0, None),
        ];
        for (text, now, want) in dates {
            let got = parse_date_ms(text, *now);
            if got != *want {
                return Err(format!("{}: got {got:?}, want {want:?}", String::from_utf8_lossy(text)));
            }
        }
        if days_from_civil(1970, 1, 1) != 0 { return Err("days_from_civil epoch".into()); }
        if parse_stamp_ms(b"196503041200.30", 0) != Some(-152_366_370_000) { return Err("stamp".into()); }
        if parse_stamp_ms(b"196503041200.60", 0).is_some() { return Err("stamp second 60".into()); }
        if parse_stamp_ms(b"196503041200.5", 0).is_some() { return Err("stamp one-digit seconds".into()); }
        if parse_stamp_ms(b"196503041200.300", 0).is_some() { return Err("stamp three-digit seconds".into()); }
        if parse_stamp_ms(b"196503041200.", 0).is_some() { return Err("stamp empty seconds".into()); }
        if parse_stamp_ms(b"abc", 0).is_some() { return Err("stamp garbage".into()); }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_rows() -> Result<(), String> {
        // (text, now_ms, expected epoch ms); 2024-01-02T00:00:00Z = 1704153600000.
        let rows: [(&[u8], i64, Option<i64>); 33] = [
            (b"@0", 9_999, Some(0)), (b"@-1", 0, Some(-1_000)), (b"@0.5", 0, None),
            (b"now", 42, Some(42)), (b"today", 42, Some(42)),
            (b"tomorrow", 0, Some(DAY_MS)), (b"yesterday", 0, Some(-DAY_MS)),
            (b"@99999999999999999999", 0, None), (b"", 0, None), (b"1970-01-01", 0, Some(0)),
            (b"2024-01-02", 0, Some(1_704_153_600_000)), (b"2024/01/02", 0, Some(1_704_153_600_000)),
            (b"01/02/2024", 0, Some(1_704_153_600_000)), (b"2024-02-30", 0, Some(1_709_251_200_000)),
            (b"2024-01-02 23:59:60", 0, None), (b"2024-01-02T03:04:05+02:00", 0, Some(1_704_157_445_000)),
            (b"2024-01-02T03:04:05.5Z", 0, Some(1_704_164_645_500)), (b"2024-13-01", 0, None),
            (b"Jan 2 2024", 0, Some(1_704_153_600_000)), (b"2 Jan 2024", 0, Some(1_704_153_600_000)),
            (b"2 January 2024 12:00", 0, Some(1_704_196_800_000)), (b"Janu 2 2024", 0, Some(1_704_153_600_000)),
            (b"Jans 2 2024", 0, None), (b"Sep 30 2024", 0, Some(1_727_654_400_000)),
            (b"2024-01-32", 0, None), (b"2024-04-31", 0, Some(1_714_521_600_000)),
            (b"2024-01-02T24:00:00Z", 0, Some(1_704_240_000_000)), (b"2024-01-02T24:00:01Z", 0, None),
            (b"2024-01-02T03:04:05+99:99", 0, None), (b"2024-01-02T03:04:05+24:00", 0, None),
            (b"2024-01-02T03:04:05+23:60", 0, None), (b"2024-01-02T3:4:5Z", 0, None),
            (b"2024-01-02T03:04:05+23:59", 0, Some(1_704_078_305_000)),
        ];
        for (text, now, expected) in rows {
            let got = parse_date_ms(text, now);
            if got != expected {
                return Err(format!("{}: got {got:?}, want {expected:?}", String::from_utf8_lossy(text)));
            }
        }
        Ok(())
    }
}
