//! Date calendar, parsing, and formatting helpers (JQB PR 5).
use super::super::super::json::message;
use super::super::super::value::{ArrayId, Value, Values};
use super::super::{count_units, Eval, Meter, QueryFail};
use crate::cmd::support::date_parse::days_from_civil;
use crate::format::civil_from_timestamp;
use crate::mem::KBytes;
use crate::num::{f64_floor, f64_trunc};

const MAX_SEC: i64 = 8_640_000_000_000;
const DAYS: [&[u8]; 7] = [b"Sunday", b"Monday", b"Tuesday", b"Wednesday", b"Thursday", b"Friday", b"Saturday"];
const MONTHS: [&[u8]; 12] = [b"January", b"February", b"March", b"April", b"May", b"June", b"July", b"August", b"September", b"October", b"November", b"December"];

fn js_utc_year(y: i64) -> i64 { if (0..=99).contains(&y) { y + 1900 } else { y } }

pub(super) fn check_sec(n: f64) -> Option<i64> {
    if n.is_finite() && (-MAX_SEC as f64..=MAX_SEC as f64).contains(&n) { Some(f64_floor(n) as i64) } else { None }
}

fn push_u(buf: &mut KBytes, mut v: u64, width: usize) -> Result<(), QueryFail> {
    let (mut tmp, mut i) = ([0u8; 20], 20usize);
    loop {
        i -= 1;
        if let Some(s) = tmp.get_mut(i) { *s = b'0' + (v % 10) as u8; }
        v /= 10;
        if v == 0 { break; }
    }
    let digits = tmp.get(i..).unwrap_or(&[]);
    for _ in 0..width.saturating_sub(digits.len()) { buf.try_push(b'0')?; }
    buf.try_extend_from_slice(digits)?;
    Ok(())
}

fn push_two(buf: &mut KBytes, sep: Option<u8>, v: u8) -> Result<(), QueryFail> {
    if let Some(b) = sep { buf.try_push(b)?; }
    push_u(buf, u64::from(v), 2)
}

fn parse_digits(s: &[u8], at: usize, len: usize) -> Option<i64> {
    let mut v = 0i64;
    for &b in s.get(at..at.checked_add(len)?)? {
        if !b.is_ascii_digit() { return None; }
        v = v * 10 + i64::from(b - b'0');
    }
    Some(v)
}

/// Strict `YYYY-MM-DDTHH:MM:SSZ` parser matching JS `Date.UTC` round-trip validation.
pub(super) fn parse_iso_utc(s: &[u8]) -> Option<(i64, u8, u8, u8, u8, u8, u8, i64)> {
    if s.len() != 20 || s.get(4) != Some(&b'-') || s.get(7) != Some(&b'-') || s.get(10) != Some(&b'T')
        || s.get(13) != Some(&b':') || s.get(16) != Some(&b':') || s.get(19) != Some(&b'Z') { return None; }
    let (y, mo, d) = (parse_digits(s, 0, 4)?, parse_digits(s, 5, 2)?, parse_digits(s, 8, 2)?);
    let (h, mi, se) = (parse_digits(s, 11, 2)?, parse_digits(s, 14, 2)?, parse_digits(s, 17, 2)?);
    if y < 100 || !(1..=12).contains(&mo) || !(1..=31).contains(&d)
        || !(0..=23).contains(&h) || !(0..=59).contains(&mi) || !(0..=59).contains(&se) { return None; }
    let sec = days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3_600 + mi * 60 + se;
    let dt = civil_from_timestamp(sec, 0);
    if dt.year != y || i64::from(dt.month) != mo || i64::from(dt.day) != d { return None; }
    Some((y, mo as u8, d as u8, h as u8, mi as u8, se as u8, dt.weekday, sec))
}

pub(super) fn gmtime_yday(sec: i64, year: i64) -> f64 {
    let jan1_days = days_from_civil(js_utc_year(year), 1, 1);
    match jan1_days.checked_mul(86_400) {
        Some(s) if (-MAX_SEC..=MAX_SEC).contains(&s) => (sec.div_euclid(86_400) - jan1_days) as f64,
        _ => f64::NAN,
    }
}

pub(super) fn tm_array(values: &mut Values, y: i64, m0: u8, d: u8, h: u8, mi: u8, s: u8, w: u8, yd: f64, meter: &mut Meter) -> Result<Value, QueryFail> {
    let out = values.try_array()?;
    let nums = [y as f64, f64::from(m0), f64::from(d), f64::from(h), f64::from(mi), f64::from(s), f64::from(w), yd];
    for (i, &x) in nums.iter().enumerate() { meter.member(true, i)?; values.try_push(out, Value::Num(x))?; }
    Ok(Value::Array(out))
}

impl Eval {
    pub(super) fn array_to_sec(&mut self, values: &Values, aid: ArrayId, meter: &mut Meter, msg: &[u8]) -> Result<Option<i64>, QueryFail> {
        let arr = values.array(aid);
        if arr.len() < 2 { return Err(message(values.budget(), &[msg])); }
        let (mut f, mut nonfinite) = ([0i64, 0, 1, 0, 0, 0], false);
        for i in 0..arr.len().min(6) {
            let Some(slot) = f.get_mut(i) else { break };
            let v = arr.get(i).copied().unwrap_or(Value::Null);
            if i < 2 {
                match v {
                    Value::Num(n) if n.is_finite() => *slot = f64_trunc(n) as i64,
                    Value::Num(_) => nonfinite = true,
                    _ => return Err(message(values.budget(), &[msg])),
                }
            } else if i == 2 && v == Value::Null {
                *slot = 1;
            } else {
                let n = self.to_num(values, v, meter)?;
                if n.is_finite() { *slot = f64_trunc(n) as i64; } else { nonfinite = true; }
            }
        }
        if nonfinite { return Ok(None); }
        let [yr, mo, dy, hr, mi, sc] = f;
        if yr.unsigned_abs() > 300_000 || mo.unsigned_abs() > 3_600_000
            || hr.unsigned_abs() > 1_000_000_000_000_000 || mi.unsigned_abs() > 1_000_000_000_000_000 {
            return Ok(None);
        }
        let Some(tm) = js_utc_year(yr).checked_mul(12).and_then(|t| t.checked_add(mo)) else { return Ok(None) };
        let Some(delta) = dy.checked_sub(1) else { return Ok(None) };
        let Some(days) = days_from_civil(tm.div_euclid(12), (tm.rem_euclid(12) + 1) as u32, 1).checked_add(delta) else { return Ok(None) };
        let Some(hsec) = hr.checked_mul(3_600) else { return Ok(None) };
        let Some(msec) = mi.checked_mul(60) else { return Ok(None) };
        let Some(tod) = hsec.checked_add(msec).and_then(|t| t.checked_add(sc)) else { return Ok(None) };
        Ok(days.checked_mul(86_400).and_then(|d| d.checked_add(tod)).filter(|s| (-MAX_SEC..=MAX_SEC).contains(s)))
    }
}

pub(super) fn todate_val(values: &mut Values, input: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
    let Value::Num(n) = input else { return Err(message(values.budget(), &[b"todate requires a number input"])); };
    let Some(sec) = check_sec(n) else { return Err(message(values.budget(), &[b"todate timestamp is outside the supported range"])); };
    let dt = civil_from_timestamp(sec, 0);
    let mut buf = KBytes::new_in(values.budget());
    if dt.year < 0 { buf.try_push(b'-')?; push_u(&mut buf, dt.year.unsigned_abs(), 6)?; }
    else if dt.year > 9999 { buf.try_push(b'+')?; push_u(&mut buf, dt.year as u64, 6)?; }
    else { push_u(&mut buf, dt.year as u64, 4)?; }
    push_two(&mut buf, Some(b'-'), dt.month)?;
    push_two(&mut buf, Some(b'-'), dt.day)?;
    push_two(&mut buf, Some(b'T'), dt.hour)?;
    push_two(&mut buf, Some(b':'), dt.minute)?;
    push_two(&mut buf, Some(b':'), dt.second)?;
    buf.try_push(b'Z')?;
    meter.charge(buf.len() as u64)?;
    Ok(Value::Text(values.try_text(buf.as_slice(), buf.len() as u32)?))
}

pub(super) fn format_dt(values: &mut Values, fmt: &[u8], sec: Option<i64>, meter: &mut Meter) -> Result<Value, QueryFail> {
    let dt = sec.map(|s| civil_from_timestamp(s, 0));
    let (mut out, mut i) = (KBytes::new_in(values.budget()), 0usize);
    meter.charge(fmt.len() as u64)?;
    while let Some(&b) = fmt.get(i) {
        if b != b'%' { out.try_push(b)?; i += 1; continue; }
        let Some(&spec) = fmt.get(i + 1) else { out.try_push(b'%')?; break; };
        if spec == b'%' { out.try_push(b'%')?; i += 1; meter.string(out.len() as u64)?; continue; }
        match (spec, dt) {
            (b'Z', _) => out.try_extend_from_slice(b"UTC")?,
            (b'Y', Some(d)) if d.year < 0 => { out.try_push(b'-')?; push_u(&mut out, d.year.unsigned_abs(), 1)?; }
            (b'Y', Some(d)) => push_u(&mut out, d.year as u64, 1)?,
            (b'm', Some(d)) => push_two(&mut out, None, d.month)?,
            (b'd', Some(d)) => push_two(&mut out, None, d.day)?,
            (b'H', Some(d)) => push_two(&mut out, None, d.hour)?,
            (b'M', Some(d)) => push_two(&mut out, None, d.minute)?,
            (b'S', Some(d)) => push_two(&mut out, None, d.second)?,
            (b'A', Some(d)) => out.try_extend_from_slice(DAYS.get(d.weekday as usize).copied().unwrap_or(b"undefined"))?,
            (b'B', Some(d)) => out.try_extend_from_slice(MONTHS.get(d.month.saturating_sub(1) as usize).copied().unwrap_or(b"undefined"))?,
            (b'Y' | b'm' | b'd' | b'H' | b'M' | b'S', None) => out.try_extend_from_slice(b"NaN")?,
            (b'A' | b'B', None) => out.try_extend_from_slice(b"undefined")?,
            _ => { out.try_push(b'%')?; out.try_push(spec)?; }
        }
        i += 2;
        meter.string(out.len() as u64)?;
    }
    let (mut w, mut r) = (0usize, 0usize);
    while let Some(&c) = out.get(r) {
        if c == b'%' && out.get(r + 1) == Some(&b'%') { r += 1; }
        if let Some(slot) = out.as_mut_slice().get_mut(w) { *slot = c; }
        w += 1;
        r += 1;
    }
    out.truncate(w);
    let units = count_units(out.as_slice()) as u32;
    Ok(Value::Text(values.try_text(out.as_slice(), units)?))
}
