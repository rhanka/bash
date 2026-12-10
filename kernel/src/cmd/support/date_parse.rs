//! The single date grammar of spec L9b sections 5.8 and 5.23 (owner S2).
//! It contains no command name and prints nothing.

/// Largest absolute value of the JS date range in milliseconds.
const MAX_MS: i64 = 8_640_000_000_000_000;
const DAY_MS: i64 = 86_400_000;

/// Days from civil (Howard Hinnant's algorithm): days since 1970-01-01 for
/// the proleptic Gregorian date `y`-`m`-`d`, with `d` allowed to roll over
/// into following months (the formula carries the excess).
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn assemble(days: i64, secs: i64, ms_part: i64) -> Option<i64> {
    let ms = (i128::from(days) * 86_400 + i128::from(secs)) * 1_000 + i128::from(ms_part);
    if ms.abs() > i128::from(MAX_MS) { None } else { Some(ms as i64) }
}

/// Reads `min..=max` ASCII digits at `pos`; returns the value and the next position.
fn digits_at(text: &[u8], pos: usize, min: usize, max: usize) -> Option<(i64, usize)> {
    let mut value: i64 = 0;
    let mut count = 0usize;
    let mut p = pos;
    while count < max {
        match text.get(p) {
            Some(&b) if b.is_ascii_digit() => {
                value = value * 10 + i64::from(b - b'0');
                count += 1;
                p += 1;
            }
            _ => break,
        }
    }
    if count < min { None } else { Some((value, p)) }
}

/// Parses `HH:MM` or `HH:MM:SS` (1–2 digits per field) with the field ranges
/// the oracle records (hour ≤ 23, minute ≤ 59, second ≤ 59; a leap second
/// `60` is invalid). Returns seconds of day.
fn parse_hms(text: &[u8], pos: usize) -> Option<(i64, usize)> {
    let (hour, p) = digits_at(text, pos, 1, 2)?;
    if text.get(p) != Some(&b':') { return None; }
    let (minute, p) = digits_at(text, p + 1, 1, 2)?;
    let (second, p) = match text.get(p) {
        Some(&b':') => digits_at(text, p + 1, 1, 2)?,
        _ => (0, p),
    };
    if hour > 23 || minute > 59 || second > 59 { return None; }
    Some((hour * 3600 + minute * 60 + second, p))
}

const MONTH_NAMES: [&[u8]; 12] = [
    b"january", b"february", b"march", b"april", b"may", b"june", b"july",
    b"august", b"september", b"october", b"november", b"december",
];

/// The month of a token that is the first three letters (case-insensitive)
/// of an English month name, optionally followed by more letters of it.
fn month_of(token: &[u8]) -> Option<u32> {
    if token.len() < 3 { return None; }
    MONTH_NAMES.iter().position(|name| {
        name.len() >= token.len()
            && token.iter().zip(name.iter()).all(|(a, b)| a.eq_ignore_ascii_case(b))
    }).map(|i| i as u32 + 1)
}

/// The run of ASCII letters at `pos` and the position after it.
fn letter_run(text: &[u8], pos: usize) -> (&[u8], usize) {
    let mut p = pos;
    while matches!(text.get(p), Some(&b) if b.is_ascii_alphabetic()) { p += 1; }
    (text.get(pos..p).unwrap_or(b""), p)
}

/// Validates month and day fields and converts them to days since the epoch.
fn date_days(year: i64, month: i64, day: i64) -> Option<i64> {
    if !(1..=12).contains(&month) || day < 1 { return None; }
    Some(days_from_civil(year, month as u32, day as u32))
}

/// Parses the numeric rows 4–6 at the head of `text`: a 1–6 digit year, the
/// separator `sep`, then 1–2 digit month and day. Returns the epoch days and
/// the position after the day.
fn numeric_date(text: &[u8], sep: u8) -> Option<(i64, usize)> {
    let (year, p) = digits_at(text, 0, 1, 6)?;
    if text.get(p) != Some(&sep) { return None; }
    let (month, p) = digits_at(text, p + 1, 1, 2)?;
    if text.get(p) != Some(&sep) { return None; }
    let (day, p) = digits_at(text, p + 1, 1, 2)?;
    date_days(year, month, day).map(|days| (days, p))
}

/// Row 7, day first: `D Mon YYYY` with an optional ` HH:MM[:SS]`.
fn month_row_day_first(text: &[u8]) -> Option<i64> {
    let (day, p) = digits_at(text, 0, 1, 2)?;
    if text.get(p) != Some(&b' ') { return None; }
    let (token, p) = letter_run(text, p + 1);
    let month = month_of(token)?;
    if text.get(p) != Some(&b' ') { return None; }
    let (year, p) = digits_at(text, p + 1, 4, 4)?;
    let days = date_days(year, i64::from(month), day)?;
    finish_row7(text, p, days)
}

/// Row 7, month first: `Mon D[,] YYYY` with an optional ` HH:MM[:SS]`.
fn month_row_month_first(text: &[u8]) -> Option<i64> {
    let (token, p) = letter_run(text, 0);
    let month = month_of(token)?;
    if text.get(p) != Some(&b' ') { return None; }
    let (day, p) = digits_at(text, p + 1, 1, 2)?;
    let p = match text.get(p) {
        Some(&b',') => {
            if text.get(p + 1) != Some(&b' ') { return None; }
            p + 2
        }
        Some(&b' ') => p + 1,
        _ => return None,
    };
    let (year, p) = digits_at(text, p, 4, 4)?;
    let days = date_days(year, i64::from(month), day)?;
    finish_row7(text, p, days)
}

fn finish_row7(text: &[u8], pos: usize, days: i64) -> Option<i64> {
    if pos == text.len() { return assemble(days, 0, 0); }
    if text.get(pos) != Some(&b' ') { return None; }
    let (secs, p) = parse_hms(text, pos + 1)?;
    if p != text.len() { return None; }
    assemble(days, secs, 0)
}

/// Row 5 tail after the date: `T` or one space, a time, an optional fraction
/// and an optional `Z` or numeric offset. A present offset is subtracted.
fn row5_tail(text: &[u8], pos: usize, days: i64) -> Option<i64> {
    if !matches!(text.get(pos), Some(&b'T') | Some(&b' ')) { return None; }
    let (secs, mut p) = parse_hms(text, pos + 1)?;
    let mut ms_part: i64 = 0;
    if text.get(p) == Some(&b'.') {
        let start = p + 1;
        let (frac, next) = digits_at(text, start, 1, 3)?;
        // Right-pad the 1–3 fraction digits to milliseconds.
        ms_part = frac * match next - start { 1 => 100, 2 => 10, _ => 1 };
        p = next;
    }
    let mut offset: i64 = 0;
    match text.get(p) {
        None => {}
        Some(&b'Z') => {
            p += 1;
            if p != text.len() { return None; }
        }
        Some(&sign @ (b'+' | b'-')) => {
            let (oh, p) = digits_at(text, p + 1, 2, 2)?;
            let (offset_secs, p) = match text.get(p) {
                Some(&b':') => {
                    let (om, p) = digits_at(text, p + 1, 2, 2)?;
                    (oh * 3600 + om * 60, p)
                }
                _ => {
                    let (om, p) = digits_at(text, p, 2, 2)?;
                    (oh * 3600 + om * 60, p)
                }
            };
            if p != text.len() { return None; }
            offset = if sign == b'-' { -offset_secs } else { offset_secs };
        }
        _ => return None,
    }
    assemble(days, secs - offset, ms_part)
}

/// Row 6: `MM/DD/YYYY` with an optional ` HH:MM[:SS]`, without offset.
fn slash_row6(text: &[u8]) -> Option<i64> {
    let (month, p) = digits_at(text, 0, 1, 2)?;
    if text.get(p) != Some(&b'/') { return None; }
    let (day, p) = digits_at(text, p + 1, 1, 2)?;
    if text.get(p) != Some(&b'/') { return None; }
    let (year, p) = digits_at(text, p + 1, 4, 4)?;
    let days = date_days(year, month, day)?;
    if p == text.len() { return assemble(days, 0, 0); }
    if text.get(p) != Some(&b' ') { return None; }
    let (secs, end) = parse_hms(text, p + 1)?;
    if end != text.len() { return None; }
    assemble(days, secs, 0)
}

/// Parses the date grammar of section 5.8.1 against `now_ms` (for the four
/// relative keywords), as UTC. `Some(ms)` is a Unix epoch millisecond value
/// inside the JS date range; `None` is "invalid date".
pub(crate) fn parse_date_ms(text: &[u8], now_ms: i64) -> Option<i64> {
    if let Some(rest) = text.strip_prefix(b"@") {
        // Row 1: `@` then an optional `-` then one or more ASCII digits.
        let (negative, digits) = match rest.strip_prefix(b"-") {
            Some(d) => (true, d),
            None => (false, rest),
        };
        if digits.is_empty() || !digits.iter().all(|b| b.is_ascii_digit()) { return None; }
        let mut seconds: i128 = 0;
        for &b in digits {
            seconds = (seconds * 10 + i128::from(b - b'0')).min(i128::from(MAX_MS) / 1_000 + 1);
        }
        let ms = if negative { -seconds } else { seconds } * 1_000;
        return if ms.abs() > i128::from(MAX_MS) { None } else { Some(ms as i64) };
    }
    match text {
        b"now" | b"today" => return Some(now_ms),
        b"tomorrow" => return now_ms.checked_add(DAY_MS).and_then(|ms| {
            if ms.abs() <= MAX_MS { Some(ms) } else { None }
        }),
        b"yesterday" => return now_ms.checked_sub(DAY_MS).and_then(|ms| {
            if ms.abs() <= MAX_MS { Some(ms) } else { None }
        }),
        _ => {}
    }
    // Rows 4–6 need a digit first; row 7 month-first needs a letter.
    if matches!(text.first(), Some(&b) if b.is_ascii_digit()) {
        if let Some((days, p)) = numeric_date(text, b'-') {
            if p == text.len() { return assemble(days, 0, 0); }
            if let Some(ms) = row5_tail(text, p, days) { return Some(ms); }
        }
        // Row 4 with slashes is date-only; row 6 is month first.
        if let Some((days, p)) = numeric_date(text, b'/') {
            if p == text.len() { return assemble(days, 0, 0); }
        }
        if let Some(ms) = slash_row6(text) { return Some(ms); }
        return month_row_day_first(text);
    }
    if matches!(text.first(), Some(&b) if b.is_ascii_alphabetic()) {
        return month_row_month_first(text);
    }
    None
}

/// Parses the POSIX stamp of section 5.23 (`[[CC]YY]MMDDhhmm[.ss]`) as UTC,
/// against `now_ms` for the year of the 8-digit form. Field overflows roll
/// over; only the digit shape is validated. Its consumer is `touch` (S5).
#[allow(dead_code)]
pub(crate) fn parse_stamp_ms(text: &[u8], now_ms: i64) -> Option<i64> {
    let (digits, extra_secs) = match text.iter().position(|&b| b == b'.') {
        Some(dot) => {
            let frac = text.get(dot + 1..)?;
            if frac.is_empty() || frac.len() > 2 || !frac.iter().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let mut value: i64 = 0;
            for &b in frac { value = value * 10 + i64::from(b - b'0'); }
            (text.get(..dot)?, value)
        }
        None => (text, 0),
    };
    if !digits.iter().all(|b| b.is_ascii_digit()) { return None; }
    let group = |at: usize| -> Option<i64> {
        let hi = i64::from(*digits.get(at)? - b'0');
        let lo = i64::from(*digits.get(at + 1)? - b'0');
        Some(hi * 10 + lo)
    };
    let (year, at) = match digits.len() {
        8 => (crate::format::civil_from_timestamp(now_ms.div_euclid(1_000), 0).year, 0),
        10 => {
            let yy = group(0)?;
            (if yy >= 69 { 1900 + yy } else { 2000 + yy }, 2)
        }
        12 => {
            let cc = group(0)?;
            let yy = group(2)?;
            (cc * 100 + yy, 4)
        }
        _ => return None,
    };
    let month = group(at)?;
    let day = group(at + 2)?;
    let hour = group(at + 4)?;
    let minute = group(at + 6)?;
    // Rollover: normalize the month into the year, the day and the time
    // through the day count and the second total.
    let total_months = year * 12 + (month - 1);
    let y2 = total_months.div_euclid(12);
    let m2 = total_months.rem_euclid(12) as u32 + 1;
    let days = days_from_civil(y2, m2, day as u32);
    assemble(days, hour * 3600 + minute * 60 + extra_secs, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_rows() {
        // (text, now_ms, expected epoch ms); 2024-01-02T00:00:00Z = 1704153600000.
        let rows: [(&[u8], i64, Option<i64>); 24] = [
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
        ];
        for (text, now, expected) in rows {
            assert_eq!(parse_date_ms(text, now), expected, "{}", String::from_utf8_lossy(text));
        }
    }

    #[test]
    fn stamp_rows() {
        let rows: [(&[u8], Option<i64>); 5] = [
            (b"0102030405.06", Some(981_173_106_000)), (b"02300400", Some(5_198_400_000)),
            (b"196503041200.30", Some(-152_366_370_000)), (b"abc", None), (b"010203040", None),
        ];
        for (text, expected) in rows {
            assert_eq!(parse_stamp_ms(text, 0), expected, "{}", String::from_utf8_lossy(text));
        }
    }
}
