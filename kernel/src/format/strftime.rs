//! Civil-calendar `strftime` engine and S11-compliant timezone parser.

use super::FormatLimitKind;
use crate::mem::{Budget, KVec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TzSpec {
    /// Offset east of UTC in seconds (e.g. `-18_000` for `-0500`, `0` for UTC).
    pub offset_east_sec: i32,
    /// Abbreviated zone label (`"UTC"` by default, up to 8 ASCII bytes).
    pub abbr: [u8; 8],
    pub abbr_len: u8,
}

impl TzSpec {
    pub const fn utc() -> Self {
        Self {
            offset_east_sec: 0,
            abbr: *b"UTC\0\0\0\0\0",
            abbr_len: 3,
        }
    }

    pub fn abbr_str(&self) -> &str {
        let len = (self.abbr_len as usize).min(self.abbr.len());
        core::str::from_utf8(&self.abbr[..len]).unwrap_or("UTC")
    }
}

fn make_abbr(bytes: &[u8]) -> ([u8; 8], u8) {
    let mut abbr = [0u8; 8];
    let len = bytes.len().min(8);
    abbr[..len].copy_from_slice(&bytes[..len]);
    (abbr, len as u8)
}

fn parse_u32_exact(s: &[u8]) -> Option<u32> {
    if s.is_empty() || !s.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut v = 0u32;
    for &b in s {
        v = v.checked_mul(10)?.checked_add((b - b'0') as u32)?;
    }
    Some(v)
}

/// Parses `h[:m[:s]]` or `HH[MM]` POSIX/ISO offset components into non-negative seconds.
fn parse_hms_offset(s: &[u8], allow_compact_hhmm: bool) -> Option<i32> {
    if s.is_empty() {
        return None;
    }
    if s.contains(&b':') {
        let mut parts = s.split(|&b| b == b':');
        let h_bytes = parts.next()?;
        let m_bytes = parts.next()?;
        let sec_bytes = parts.next();
        if parts.next().is_some() {
            return None;
        }
        if !(1..=2).contains(&h_bytes.len()) || m_bytes.len() != 2 {
            return None;
        }
        let h = parse_u32_exact(h_bytes)?;
        let m = parse_u32_exact(m_bytes)?;
        let sec = if let Some(sb) = sec_bytes {
            if sb.len() != 2 {
                return None;
            }
            parse_u32_exact(sb)?
        } else {
            0
        };
        if h > 23 || m > 59 || sec > 59 {
            return None;
        }
        return Some((h * 3600 + m * 60 + sec) as i32);
    }
    if allow_compact_hhmm && s.len() == 4 && s.iter().all(|b| b.is_ascii_digit()) {
        let h = parse_u32_exact(&s[..2])?;
        let m = parse_u32_exact(&s[2..4])?;
        if h > 23 || m > 59 {
            return None;
        }
        return Some((h * 3600 + m * 60) as i32);
    }
    if (1..=2).contains(&s.len()) {
        let h = parse_u32_exact(s)?;
        if h > 23 {
            return None;
        }
        return Some((h * 3600) as i32);
    }
    None
}

/// Resolves `$TZ` into a fixed offset and abbreviation without ever consulting the host timezone (EVOL S11).
pub fn parse_tz_spec(tz: Option<&[u8]>) -> TzSpec {
    let Some(raw) = tz else {
        return TzSpec::utc();
    };
    if raw.is_empty()
        || matches!(
            raw,
            b"UTC"
                | b"GMT"
                | b"UCT"
                | b"Universal"
                | b"Zulu"
                | b"Etc/UTC"
                | b"Etc/GMT"
                | b"Etc/GMT+0"
                | b"Etc/GMT-0"
                | b"Etc/GMT0"
                | b"Z"
        )
    {
        return TzSpec::utc();
    }

    // `Etc/GMT+H` or `Etc/GMT-H` (0 <= H <= 14): POSIX-inverted sign.
    if let Some(rest) = raw.strip_prefix(b"Etc/GMT") {
        if rest.len() >= 2 && (rest[0] == b'+' || rest[0] == b'-') {
            if let Some(h) = parse_u32_exact(&rest[1..]) {
                if h <= 14 {
                    if h == 0 {
                        return TzSpec::utc();
                    }
                    // Etc/GMT+5 => -5h east of UTC, abbr "GMT-5"
                    let sign_east = if rest[0] == b'+' { -1 } else { 1 };
                    let mut abbr = [0u8; 8];
                    abbr[..3].copy_from_slice(b"GMT");
                    abbr[3] = if sign_east < 0 { b'-' } else { b'+' };
                    let mut len = 4usize;
                    if h >= 10 {
                        abbr[len] = b'0' + (h / 10) as u8;
                        len += 1;
                    }
                    abbr[len] = b'0' + (h % 10) as u8;
                    len += 1;
                    return TzSpec {
                        offset_east_sec: sign_east * (h as i32) * 3600,
                        abbr,
                        abbr_len: len as u8,
                    };
                }
            }
        }
        return TzSpec::utc();
    }

    // Pure ISO offset `[+-]HH[:MM]` or `[+-]HHMM`
    if raw[0] == b'+' || raw[0] == b'-' {
        let sign_east = if raw[0] == b'+' { 1 } else { -1 };
        if let Some(secs) = parse_hms_offset(&raw[1..], true) {
            if secs == 0 {
                return TzSpec::utc();
            }
            let (abbr, abbr_len) = make_abbr(raw);
            return TzSpec {
                offset_east_sec: sign_east * secs,
                abbr,
                abbr_len,
            };
        }
        return TzSpec::utc();
    }

    // Bracketed POSIX `<ABBR>[+-]h[:m[:s]]`
    if raw[0] == b'<' {
        if let Some(close) = raw[1..].iter().position(|&b| b == b'>') {
            let name = &raw[1..1 + close];
            let rest = &raw[2 + close..];
            if !name.is_empty() && name.len() <= 8 && !rest.is_empty() {
                let (sign_east, digits) = if rest[0] == b'+' {
                    (-1, &rest[1..])
                } else if rest[0] == b'-' {
                    (1, &rest[1..])
                } else {
                    (-1, rest)
                };
                if let Some(secs) = parse_hms_offset(digits, false) {
                    let (abbr, abbr_len) = make_abbr(name);
                    return TzSpec {
                        offset_east_sec: sign_east * secs,
                        abbr,
                        abbr_len,
                    };
                }
            }
        }
        return TzSpec::utc();
    }

    // Unbracketed POSIX `STD[+-]h[:m[:s]]` (`^[A-Za-z]{3,6}[+-]?\d{1,2}(:\d{2}(:\d{2})?)?$`)
    let alpha_len = raw.iter().take_while(|b| b.is_ascii_alphabetic()).count();
    if (3..=6).contains(&alpha_len) && alpha_len < raw.len() {
        let name = &raw[..alpha_len];
        let rest = &raw[alpha_len..];
        let (sign_east, digits) = if rest[0] == b'+' {
            (-1, &rest[1..])
        } else if rest[0] == b'-' {
            (1, &rest[1..])
        } else {
            (-1, rest)
        };
        if let Some(secs) = parse_hms_offset(digits, false) {
            let (abbr, abbr_len) = make_abbr(name);
            return TzSpec {
                offset_east_sec: sign_east * secs,
                abbr,
                abbr_len,
            };
        }
    }

    TzSpec::utc()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CivilDateTime {
    pub year: i64,
    pub month: u8,   // 1..=12
    pub day: u8,     // 1..=31
    pub hour: u8,    // 0..=23
    pub minute: u8,  // 0..=59
    pub second: u8,  // 0..=59
    pub weekday: u8, // 0 = Sunday .. 6 = Saturday
    pub yday: u16,   // 1..=366
}

#[inline]
fn is_leap_year(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

#[inline]
fn days_in_year(y: i64) -> i64 {
    if is_leap_year(y) { 366 } else { 365 }
}

/// Converts Unix epoch seconds and east-of-UTC offset into proleptic Gregorian civil date/time.
pub fn civil_from_timestamp(epoch_sec: i64, offset_east_sec: i32) -> CivilDateTime {
    let local_sec = epoch_sec.saturating_add(offset_east_sec as i64);
    let days = local_sec.div_euclid(86_400);
    let rem = local_sec.rem_euclid(86_400);
    let hour = (rem / 3600) as u8;
    let minute = ((rem % 3600) / 60) as u8;
    let second = (rem % 60) as u8;
    let weekday = (days + 4).rem_euclid(7) as u8;

    // Howard Hinnant's civil_from_days algorithm (proleptic Gregorian, exact for all i64).
    let z = days.saturating_add(719_468);
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u8;
    let year = y + i64::from(month <= 2);

    const CUM_DAYS: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let yday = CUM_DAYS[(month - 1) as usize]
        + (day as u16)
        + u16::from(is_leap_year(year) && month > 2);

    CivilDateTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
        weekday,
        yday,
    }
}

const ABBR_DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const FULL_DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const ABBR_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const FULL_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn iso_week_and_year(dt: &CivilDateTime) -> (i64, u8) {
    let iso_wday = if dt.weekday == 0 { 7 } else { dt.weekday };
    let yday_thu = (dt.yday as i64) + 4 - (iso_wday as i64);
    let (iso_year, iso_yday) = if yday_thu < 1 {
        let prev = dt.year - 1;
        (prev, yday_thu + days_in_year(prev))
    } else {
        let cur_days = days_in_year(dt.year);
        if yday_thu > cur_days {
            (dt.year + 1, yday_thu - cur_days)
        } else {
            (dt.year, yday_thu)
        }
    };
    let week = ((iso_yday - 1) / 7 + 1) as u8;
    (iso_year, week)
}

struct SmallBuf {
    bytes: [u8; 64],
    len: usize,
}

impl SmallBuf {
    const fn new() -> Self {
        Self { bytes: [0; 64], len: 0 }
    }
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
    fn push_bytes(&mut self, b: &[u8]) {
        let end = self.len.saturating_add(b.len());
        if end > self.bytes.len() {
            return;
        }
        if let Some(slot) = self.bytes.get_mut(self.len..end) {
            slot.copy_from_slice(b);
            self.len = end;
        }
    }
    fn push_str(&mut self, s: &str) {
        self.push_bytes(s.as_bytes());
    }
    fn push_byte(&mut self, b: u8) {
        self.push_bytes(&[b]);
    }
    fn push_u64_digits(&mut self, mut v: u64) {
        let mut tmp = [0u8; 20];
        let mut i = tmp.len();
        loop {
            i = i.saturating_sub(1);
            if let Some(slot) = tmp.get_mut(i) {
                *slot = b'0' + (v % 10) as u8;
            }
            v /= 10;
            if v == 0 {
                break;
            }
        }
        if let Some(digits) = tmp.get(i..) {
            self.push_bytes(digits);
        }
    }
    fn push_i64(&mut self, v: i64) {
        if v < 0 {
            self.push_byte(b'-');
            self.push_u64_digits(v.unsigned_abs());
        } else {
            self.push_u64_digits(v as u64);
        }
    }
    fn push_zero_pad_i64(&mut self, v: i64, width: usize) {
        let abs = v.unsigned_abs();
        let mut digits = [0u8; 20];
        let mut i = digits.len();
        let mut t = abs;
        loop {
            i = i.saturating_sub(1);
            if let Some(slot) = digits.get_mut(i) {
                *slot = b'0' + (t % 10) as u8;
            }
            t /= 10;
            if t == 0 {
                break;
            }
        }
        let digits = match digits.get(i..) {
            Some(d) => d,
            None => return,
        };
        let total = digits.len() + usize::from(v < 0);
        if v < 0 {
            self.push_byte(b'-');
        }
        let pads = width.saturating_sub(total);
        for _ in 0..pads {
            self.push_byte(b'0');
        }
        self.push_bytes(digits);
    }
    fn push_zero_pad_u64(&mut self, v: u64, width: usize) {
        let mut digits = [0u8; 20];
        let mut i = digits.len();
        let mut t = v;
        loop {
            i = i.saturating_sub(1);
            if let Some(slot) = digits.get_mut(i) {
                *slot = b'0' + (t % 10) as u8;
            }
            t /= 10;
            if t == 0 {
                break;
            }
        }
        let digits = match digits.get(i..) {
            Some(d) => d,
            None => return,
        };
        let pads = width.saturating_sub(digits.len());
        for _ in 0..pads {
            self.push_byte(b'0');
        }
        self.push_bytes(digits);
    }
    fn push_space_pad_u64(&mut self, v: u64, width: usize) {
        let mut digits = [0u8; 20];
        let mut i = digits.len();
        let mut t = v;
        loop {
            i = i.saturating_sub(1);
            if let Some(slot) = digits.get_mut(i) {
                *slot = b'0' + (t % 10) as u8;
            }
            t /= 10;
            if t == 0 {
                break;
            }
        }
        let digits = match digits.get(i..) {
            Some(d) => d,
            None => return,
        };
        let pads = width.saturating_sub(digits.len());
        for _ in 0..pads {
            self.push_byte(b' ');
        }
        self.push_bytes(digits);
    }
}

fn push_checked(
    out: &mut KVec<u8>,
    bytes: &[u8],
    max_output_bytes: usize,
) -> Result<(), FormatLimitKind> {
    if out.len().saturating_add(bytes.len()) > max_output_bytes {
        return Err(FormatLimitKind::StrftimeOutputSize { limit_bytes: max_output_bytes });
    }
    out.try_extend_from_slice(bytes)?;
    Ok(())
}

pub fn format_strftime(
    format: &[u8],
    epoch_sec: i64,
    tz: Option<&[u8]>,
    max_operations: usize,
    max_output_bytes: usize,
    b: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<KVec<u8>, FormatLimitKind> {
    let mut state = StrftimeState::new(epoch_sec, parse_tz_spec(tz), b);
    match resume_strftime(format, max_operations, max_output_bytes, b, work, &mut state, || true)? {
        Some(v) => Ok(v),
        None => Err(FormatLimitKind::StrftimeIterations { max_ops: max_operations }),
    }
}

pub(super) struct StrftimeState {
    epoch_sec: i64,
    tz_spec: TzSpec,
    out: KVec<u8>,
    ops: usize,
    i: usize,
}

impl StrftimeState {
    pub(super) fn new(epoch_sec: i64, tz_spec: TzSpec, b: &Budget) -> Self {
        Self { epoch_sec, tz_spec, out: KVec::new_in(b), ops: 0, i: 0 }
    }
}

pub(super) fn resume_strftime(
    format: &[u8],
    max_operations: usize,
    max_output_bytes: usize,
    b: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
    state: &mut StrftimeState,
    ready: impl Fn() -> bool,
) -> Result<Option<KVec<u8>>, FormatLimitKind> {
    let StrftimeState { epoch_sec, tz_spec, out, ops, i: saved_i } = state;
    let dt = civil_from_timestamp(*epoch_sec, tz_spec.offset_east_sec);
    let mut i = *saved_i;

    let jan1_wday = ((dt.weekday as i32) + 7 - (((dt.yday as i32) - 1) % 7)).rem_euclid(7);
    let first_sun = (7 - jan1_wday) % 7;
    let jan1_mon = (jan1_wday + 6) % 7;
    let first_mon = (7 - jan1_mon) % 7;

    while i < format.len() {
        if *ops % 64 == 0 && !ready() {
            *saved_i = i;
            return Ok(None);
        }
        *ops += 1;
        if *ops > max_operations {
            return Err(FormatLimitKind::StrftimeIterations { max_ops: max_operations });
        }
        if *ops % 64 == 0 && work(1).is_err() {
            return Err(FormatLimitKind::StrftimeIterations { max_ops: max_operations });
        }

        if format[i] != b'%' {
            push_checked(out, &format[i..i + 1], max_output_bytes)?;
            i += 1;
            continue;
        }
        if i + 1 >= format.len() {
            push_checked(out, b"%", max_output_bytes)?;
            i += 1;
            continue;
        }

        let spec = format[i + 1];
        let mut buf = SmallBuf::new();
        let mut handled = true;

        match spec {
            b'%' => {
                buf.push_str("%");
            }
            b'a' => {
                buf.push_str(ABBR_DAYS[dt.weekday as usize]);
            }
            b'A' => {
                buf.push_str(FULL_DAYS[dt.weekday as usize]);
            }
            b'b' | b'h' => {
                buf.push_str(ABBR_MONTHS[(dt.month - 1) as usize]);
            }
            b'B' => {
                buf.push_str(FULL_MONTHS[(dt.month - 1) as usize]);
            }
            b'c' => {
                buf.push_str(ABBR_DAYS[dt.weekday as usize]);
                buf.push_str(" ");
                buf.push_str(ABBR_MONTHS[(dt.month - 1) as usize]);
                buf.push_str(" ");
                buf.push_space_pad_u64(u64::from(dt.day), 2);
                buf.push_str(" ");
                buf.push_zero_pad_u64(u64::from(dt.hour), 2);
                buf.push_str(":");
                buf.push_zero_pad_u64(u64::from(dt.minute), 2);
                buf.push_str(":");
                buf.push_zero_pad_u64(u64::from(dt.second), 2);
                buf.push_str(" ");
                buf.push_i64(dt.year);
            }
            b'C' => {
                buf.push_zero_pad_i64(dt.year.div_euclid(100), 2);
            }
            b'd' => {
                buf.push_zero_pad_u64(u64::from(dt.day), 2);
            }
            b'D' | b'x' => {
                buf.push_zero_pad_u64(u64::from(dt.month), 2);
                buf.push_str("/");
                buf.push_zero_pad_u64(u64::from(dt.day), 2);
                buf.push_str("/");
                buf.push_zero_pad_i64(dt.year.rem_euclid(100), 2);
            }
            b'e' => {
                buf.push_space_pad_u64(u64::from(dt.day), 2);
            }
            b'F' => {
                buf.push_i64(dt.year);
                buf.push_str("-");
                buf.push_zero_pad_u64(u64::from(dt.month), 2);
                buf.push_str("-");
                buf.push_zero_pad_u64(u64::from(dt.day), 2);
            }
            b'G' => {
                let (iso_y, _) = iso_week_and_year(&dt);
                buf.push_i64(iso_y);
            }
            b'g' => {
                let (iso_y, _) = iso_week_and_year(&dt);
                buf.push_zero_pad_i64(iso_y.rem_euclid(100), 2);
            }
            b'H' => {
                buf.push_zero_pad_u64(u64::from(dt.hour), 2);
            }
            b'I' => {
                let h12 = match dt.hour % 12 {
                    0 => 12,
                    h => h,
                };
                buf.push_zero_pad_u64(u64::from(h12), 2);
            }
            b'j' => {
                buf.push_zero_pad_u64(u64::from(dt.yday), 3);
            }
            b'k' => {
                buf.push_space_pad_u64(u64::from(dt.hour), 2);
            }
            b'l' => {
                let h12 = match dt.hour % 12 {
                    0 => 12,
                    h => h,
                };
                buf.push_space_pad_u64(u64::from(h12), 2);
            }
            b'm' => {
                buf.push_zero_pad_u64(u64::from(dt.month), 2);
            }
            b'M' => {
                buf.push_zero_pad_u64(u64::from(dt.minute), 2);
            }
            b'n' => {
                buf.push_str("\n");
            }
            b'N' => {
                buf.push_str("000000000");
            }
            b'p' => {
                buf.push_str(if dt.hour < 12 { "AM" } else { "PM" });
            }
            b'P' => {
                buf.push_str(if dt.hour < 12 { "am" } else { "pm" });
            }
            b'r' => {
                let h12 = match dt.hour % 12 {
                    0 => 12,
                    h => h,
                };
                let ampm = if dt.hour < 12 { "AM" } else { "PM" };
                buf.push_zero_pad_u64(u64::from(h12), 2);
                buf.push_str(":");
                buf.push_zero_pad_u64(u64::from(dt.minute), 2);
                buf.push_str(":");
                buf.push_zero_pad_u64(u64::from(dt.second), 2);
                buf.push_str(" ");
                buf.push_str(ampm);
            }
            b'R' => {
                buf.push_zero_pad_u64(u64::from(dt.hour), 2);
                buf.push_str(":");
                buf.push_zero_pad_u64(u64::from(dt.minute), 2);
            }
            b's' => {
                buf.push_i64(*epoch_sec);
            }
            b'S' => {
                buf.push_zero_pad_u64(u64::from(dt.second), 2);
            }
            b't' => {
                buf.push_str("\t");
            }
            b'T' | b'X' => {
                buf.push_zero_pad_u64(u64::from(dt.hour), 2);
                buf.push_str(":");
                buf.push_zero_pad_u64(u64::from(dt.minute), 2);
                buf.push_str(":");
                buf.push_zero_pad_u64(u64::from(dt.second), 2);
            }
            b'u' => {
                let iso_w = if dt.weekday == 0 { 7 } else { dt.weekday };
                buf.push_u64_digits(u64::from(iso_w));
            }
            b'U' => {
                let u = if (dt.yday as i32) - 1 < first_sun {
                    0
                } else {
                    1 + ((dt.yday as i32) - 1 - first_sun) / 7
                };
                buf.push_zero_pad_i64(i64::from(u), 2);
            }
            b'V' => {
                let (_, week) = iso_week_and_year(&dt);
                buf.push_zero_pad_u64(u64::from(week), 2);
            }
            b'w' => {
                buf.push_u64_digits(u64::from(dt.weekday));
            }
            b'W' => {
                let w = if (dt.yday as i32) - 1 < first_mon {
                    0
                } else {
                    1 + ((dt.yday as i32) - 1 - first_mon) / 7
                };
                buf.push_zero_pad_i64(i64::from(w), 2);
            }
            b'y' => {
                buf.push_zero_pad_i64(dt.year.rem_euclid(100), 2);
            }
            b'Y' => {
                if dt.year >= 0 && dt.year < 1000 {
                    buf.push_zero_pad_i64(dt.year, 4);
                } else {
                    buf.push_i64(dt.year);
                }
            }
            b'z' => {
                let off = tz_spec.offset_east_sec;
                let sign = if off < 0 { '-' } else { '+' };
                let abs = off.unsigned_abs();
                let hh = abs / 3600;
                let mm = (abs % 3600) / 60;
                buf.push_byte(sign as u8);
                buf.push_zero_pad_u64(u64::from(hh), 2);
                buf.push_zero_pad_u64(u64::from(mm), 2);
            }
            b'Z' => {
                buf.push_str(tz_spec.abbr_str());
            }
            _ => {
                handled = false;
            }
        }

        if handled {
            push_checked(out, buf.as_bytes(), max_output_bytes)?;
            i += 2;
        } else {
            push_checked(out, b"%", max_output_bytes)?;
            i += 1;
        }
    }

    Ok(Some(core::mem::replace(out, KVec::new_in(b))))
}
