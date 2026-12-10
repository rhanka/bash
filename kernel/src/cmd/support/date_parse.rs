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

pub(crate) fn parse_date_ms(_text: &[u8], _now_ms: i64) -> Option<i64> {
    None
}

#[cfg(test)]
mod tests {
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_rows() {
        let rows: [(&[u8], i64, Option<i64>); 2] = [
            (b"@0", 9_999, Some(0)), (b"2024-01-02", 0, Some(1_704_153_600_000)),
        ];
        for (text, now, expected) in rows {
            assert_eq!(parse_date_ms(text, now), expected, "{}", String::from_utf8_lossy(text));
        }
    }
}
