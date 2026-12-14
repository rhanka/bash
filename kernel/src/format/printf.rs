//! Complete bash `printf` engine and `awk` `sprintf`/`printf`/`OFMT` formatter.

use super::escape::{
    process_format_escapes, resume_b_escapes, resume_quote, utf16_units_len, BEscapeState, QuoteState,
};
use super::strftime::{parse_tz_spec, resume_strftime, StrftimeState, TzSpec};
use super::FormatLimitKind;
use crate::mem::{Budget, KString, KVec};
use crate::num::{
    decimal_binary64, exact_decimal_exp, f64_floor, f64_to_js_string, f64_trunc, fmt_f64_abs_radix,
    fmt_f64_exp, fmt_f64_fixed, fmt_f64_prec, next_utf8_recovery, parse_f64_strict,
    FloatFmtError, PrintfFloatScan, PrintfIntScan, MAX_SAFE_INT_F64,
};

/// `f64_to_js_string` for the `printf`/`awk` paths, whose errors are limits: a formatting failure
/// has no limit of its own here, and only an input past the fixed capacity can raise one.
fn js_text(val: f64, b: &Budget) -> Result<KString, FormatLimitKind> {
    f64_to_js_string(val, b).map_err(|e| FormatLimitKind::Mem(e.into_mem_error()))
}

pub struct PrintfOpts<'a> {
    /// Value of `$TZ` from the fiber environment (`None` when unset -> UTC).
    pub tz: Option<&'a [u8]>,
    /// Current Unix timestamp in seconds (virtual clock `0` unless `real-clock` granted), used for `%(...)T` on `""` or `"-1"`.
    pub now_sec: i64,
    /// Shell start Unix timestamp in seconds, used for `%(...)T` on `"-2"`.
    pub start_sec: i64,
    /// Effective cap `min(maxStringLength, maxOutputSize)` in bytes.
    pub max_output_bytes: usize,
}

pub struct PrintfOutput {
    pub bytes: KVec<u8>,
    /// `true` when any integer conversion failed or an invalid placeholder occurred (`exit 1`).
    pub had_error: bool,
    /// Diagnostic line to write to stderr when `had_error` is `true` (e.g. `printf: abc: invalid number\n`).
    pub stderr: KString,
    /// `true` when `%b` encountered `\c`.
    pub stopped: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum AwkArg<'a> {
    Num(f64),
    Str(&'a [u8]),
}

fn is_ascii_js_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

#[derive(Default)]
struct LeadingInt {
    offset: usize,
    after_sign: bool,
    negative: bool,
    significant: Option<usize>,
}

impl LeadingInt {
    // Leading zeros do not affect the value. Over 309 significant decimal digits
    // always overflow f64, so the final library parse has a fixed-size input.
    fn step(&mut self, raw: &[u8]) -> Option<f64> {
        if let Some(&byte) = raw.get(self.offset) {
            if !self.after_sign {
                if !is_ascii_js_ws(byte) {
                    self.after_sign = true;
                    if !matches!(byte, b'+' | b'-') {
                        return self.step(raw);
                    }
                    self.negative = byte == b'-';
                }
                self.offset += 1;
                return None;
            }
            if byte.is_ascii_digit() {
                if byte != b'0' && self.significant.is_none() {
                    self.significant = Some(self.offset);
                }
                self.offset += 1;
                if self.significant.is_none_or(|start| self.offset - start <= 309) {
                    return None;
                }
                return Some(if self.negative { f64::NEG_INFINITY } else { f64::INFINITY });
            }
        }

        let Some(start) = self.significant else { return Some(0.0) };
        // A magnitude whose scaling does not fit the parser capacity is a parse failure, which a
        // numeric conversion reports as INF: no decimal integer of 309 digits is beyond f64::MAX.
        let value = decimal_binary64(&raw[start..self.offset], 0, false).unwrap_or(f64::INFINITY);
        Some(if self.negative { -value } else { value })
    }
}

fn to_uint32_f64(val: f64) -> f64 {
    if !val.is_finite() {
        return 0.0;
    }
    let t = f64_trunc(val);
    let m = t - f64_floor(t / 4_294_967_296.0) * 4_294_967_296.0;
    let u = m as u32;
    u as f64
}

fn charge_bytes(work: &mut dyn FnMut(u64) -> Result<(), ()>, len: usize, cap: usize) -> Result<(), FormatLimitKind> {
    work((len as u64).div_ceil(64).max(1)).map_err(|_| FormatLimitKind::OutputSize { limit_bytes: cap })
}

struct PrintfField {
    leading: usize,
    prefix: &'static [u8],
    zeros: usize,
    bytes: KVec<u8>,
    offset: usize,
    trailing: usize,
    limit_bytes: usize,
    text: Option<FieldText>,
}

struct FieldText {
    offset: usize,
    units: usize,
    width: usize,
    precision: Option<usize>,
    left_align: bool,
}

impl PrintfField {
    fn text(bytes: KVec<u8>, width: usize, precision: Option<usize>, left_align: bool, rem: usize) -> Self {
        Self {
            leading: 0, prefix: b"", zeros: 0, bytes, offset: 0, trailing: 0, limit_bytes: rem,
            text: Some(FieldText { offset: 0, units: 0, width, precision, left_align }),
        }
    }

    fn step(&mut self, out: &mut KVec<u8>, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<bool, FormatLimitKind> {
        let limit = || FormatLimitKind::FormattedValueSize { limit_bytes: self.limit_bytes };
        if let Some(text) = &mut self.text {
            let end = text.offset.saturating_add(64);
            while text.offset < self.bytes.len() {
                if text.precision == Some(text.units) {
                    self.bytes.truncate(text.offset);
                    break;
                }
                if text.precision.is_none() && text.units >= text.width {
                    break;
                }
                let (cp, len) = next_utf8_recovery(&self.bytes[text.offset..]);
                let units = usize::from(cp > 0xffff) + 1;
                if units == 2 && text.precision == Some(text.units + 1) {
                    self.bytes.truncate(text.offset);
                    self.bytes.try_extend_from_slice("\u{FFFD}".as_bytes())?;
                    text.units += 1;
                    break;
                }
                text.offset += len;
                text.units += units;
                if text.offset >= end {
                    work(1).map_err(|_| limit())?;
                    return Ok(false);
                }
            }
            let pad = text.width.saturating_sub(text.units);
            if self.bytes.len().saturating_add(pad) > self.limit_bytes {
                return Err(limit());
            }
            if text.left_align {
                self.trailing = pad;
            } else {
                self.leading = pad;
            }
            self.text = None;
        }

        let (padding, byte) = if self.leading > 0 {
            (&mut self.leading, b' ')
        } else if !self.prefix.is_empty() {
            out.try_extend_from_slice(self.prefix)?;
            self.prefix = b"";
            return Ok(false);
        } else if self.zeros > 0 {
            (&mut self.zeros, b'0')
        } else if self.offset < self.bytes.len() {
            let end = (self.offset + 64).min(self.bytes.len());
            out.try_extend_from_slice(&self.bytes[self.offset..end])?;
            self.offset = end;
            return Ok(false);
        } else {
            (&mut self.trailing, b' ')
        };
        if *padding == 0 {
            return Ok(true);
        }
        work(1).map_err(|_| limit())?;
        let take = (*padding).min(64);
        out.try_extend_from_slice(&[byte; 64][..take])?;
        *padding -= take;
        Ok(false)
    }

    fn finish(mut self, out: &mut KVec<u8>, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<(), FormatLimitKind> {
        while !self.step(out, work)? {}
        Ok(())
    }
}

fn push_padded_utf16(
    bytes: KVec<u8>,
    units: usize,
    width: usize,
    left_align: bool,
    rem: usize,
) -> Result<PrintfField, FormatLimitKind> {
    let pad = width.saturating_sub(units);
    if bytes.len().saturating_add(pad) > rem {
        return Err(FormatLimitKind::FormattedValueSize { limit_bytes: rem });
    }
    let (leading, trailing) = if left_align { (0, pad) } else { (pad, 0) };
    Ok(PrintfField { leading, prefix: b"", zeros: 0, bytes, offset: 0, trailing, limit_bytes: rem, text: None })
}

fn push_padded_numeric(
    prefix: &'static [u8],
    zero_pad_min: usize,
    digits: KVec<u8>,
    width: usize,
    left_align: bool,
    zero_flag: bool,
    rem: usize,
) -> Result<PrintfField, FormatLimitKind> {
    let prec_zeros = zero_pad_min.saturating_sub(digits.len());
    let core_len = prefix.len().saturating_add(prec_zeros).saturating_add(digits.len());
    let width_pad = width.saturating_sub(core_len);
    if core_len.saturating_add(width_pad) > rem {
        return Err(FormatLimitKind::FormattedValueSize { limit_bytes: rem });
    }
    Ok(PrintfField {
        leading: if !left_align && !zero_flag { width_pad } else { 0 },
        prefix,
        zeros: prec_zeros + if zero_flag && !left_align { width_pad } else { 0 },
        bytes: digits,
        offset: 0,
        trailing: if left_align { width_pad } else { 0 },
        limit_bytes: rem,
        text: None,
    })
}

const PLUS: u8 = 1;
const MINUS: u8 = 2;
const ZERO: u8 = 4;
const SPACE: u8 = 8;
const HASH: u8 = 16;

enum DirectivePart { Flags, Width, Dot, Precision, Length, Time(usize), Done }

struct Directive {
    end: usize,
    flags: u8,
    part: DirectivePart,
    width: usize,
    precision: Option<usize>,
    star_width: bool,
    star_precision: bool,
    time_allowed: bool,
    time: Option<core::ops::Range<usize>>,
    operand: LeadingInt,
    tz_offset: usize,
    integer: PrintfIntScan,
    float: PrintfFloatScan,
}

impl Directive {
    fn new(end: usize) -> Self {
        Self { end, flags: 0, part: DirectivePart::Flags, width: 0, precision: None,
            star_width: false, star_precision: false, time_allowed: true, time: None,
            operand: LeadingInt::default(), tz_offset: 8, integer: PrintfIntScan::default(),
            float: PrintfFloatScan::default() }
    }

    fn scan(&mut self, fmt: &[u8], rem: usize) -> Result<bool, FormatLimitKind> {
        use DirectivePart::*;
        let byte = fmt.get(self.end).copied();
        match self.part {
            Flags => {
                if !self.scan_flag(fmt) { self.part = Width; }
            }
            Width => match byte {
                Some(b'*') => {
                    self.star_width = true;
                    self.end += 1;
                    self.part = Dot;
                }
                Some(b) if b.is_ascii_digit() => {
                    self.width = add_digit(self.width, b, rem)
                        .ok_or(FormatLimitKind::Width { limit_bytes: rem })?;
                    self.end += 1;
                }
                _ => self.part = Dot,
            },
            Dot => {
                self.part = Length;
                if byte == Some(b'.') {
                    self.end += 1;
                    if fmt.get(self.end) == Some(&b'*') {
                        self.star_precision = true;
                        self.end += 1;
                    } else {
                        self.precision = Some(0);
                        self.part = Precision;
                    }
                }
            }
            Precision => match byte {
                Some(b) if b.is_ascii_digit() => {
                    let precision = self.precision.unwrap_or(0);
                    self.precision = Some(add_digit(precision, b, rem)
                        .ok_or(FormatLimitKind::Precision { limit_bytes: rem })?);
                    self.end += 1;
                }
                _ => self.part = Length,
            },
            Length if matches!(byte, Some(b'h' | b'l' | b'L')) => {
                self.time_allowed = false;
                self.end += 1;
            }
            Length if byte == Some(b'(') && self.time_allowed && !self.star_width && !self.star_precision => {
                self.end += 1;
                self.part = Time(self.end);
            }
            Length | Done => {
                self.part = Done;
                return Ok(false);
            }
            Time(start) if byte == Some(b')') || byte.is_none() => {
                if byte == Some(b')') && fmt.get(self.end + 1) == Some(&b'T') {
                    self.time = Some(start..self.end);
                    self.end += 2;
                } else {
                    self.end = start - 1;
                }
                self.part = Done;
                return Ok(false);
            }
            Time(_) => self.end += 1,
        }
        Ok(true)
    }

    fn scan_flag(&mut self, fmt: &[u8]) -> bool {
        let flag = match fmt.get(self.end) {
            Some(b'+') => PLUS,
            Some(b'-') => MINUS,
            Some(b'0') => ZERO,
            Some(b' ') => SPACE,
            Some(b'#') => HASH,
            Some(b'\'') => 0,
            _ => return false,
        };
        self.time_allowed &= flag == ZERO || (flag == MINUS && self.flags == 0);
        self.flags |= flag;
        self.end += 1;
        true
    }
}

fn add_digit(value: usize, byte: u8, cap: usize) -> Option<usize> {
    let next = value.checked_mul(10)?.checked_add((byte - b'0') as usize)?;
    (next <= cap).then_some(next)
}

fn printf_zone(raw: Option<&[u8]>, offset: &mut usize) -> Option<TzSpec> {
    let Some(raw) = raw else { return Some(TzSpec::utc()) };
    // The longest fixed-offset form is <12345678>+HH:MM:SS.
    if raw.len() <= 19 {
        return Some(parse_tz_spec(Some(raw)));
    }
    if raw.starts_with(b"Etc/GMT+") || raw.starts_with(b"Etc/GMT-") {
        // Etc/GMT permits arbitrarily many leading zeros before its 0–14 hour value.
        if raw.get(*offset) == Some(&b'0') {
            *offset += 1;
            return None;
        }
        if (1..=2).contains(&(raw.len() - *offset)) {
            let mut short = [0; 10];
            short[..8].copy_from_slice(&raw[..8]);
            short[8..8 + raw.len() - *offset].copy_from_slice(&raw[*offset..]);
            return Some(parse_tz_spec(Some(&short[..8 + raw.len() - *offset])));
        }
    }
    Some(TzSpec::utc())
}

pub(crate) struct PrintfState {
    i: usize,
    arg_pos: usize,
    args_consumed: usize,
    steps: usize,
    output: PrintfOutput,
    string: Option<PrintfString>,
    field: Option<PrintfField>,
    escape: Option<(ArgumentEscape, usize, bool)>,
    directive: Option<Directive>,
    time: Option<PrintfTime>,
    diagnostic: Option<usize>,
}

struct PrintfTime {
    inner: core::ops::Range<usize>,
    width: usize,
    precision: Option<usize>,
    left_align: bool,
    renderer: StrftimeState,
}

enum ArgumentEscape {
    Backslash(BEscapeState),
    Quote(QuoteState),
}

struct PrintfString {
    offset: usize,
    units: usize,
    bytes: KVec<u8>,
    precision: Option<usize>,
    width: usize,
    left_align: bool,
}

pub fn format_printf(
    format: &[u8],
    args: &[&[u8]],
    opts: &PrintfOpts<'_>,
    b: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<PrintfOutput, FormatLimitKind> {
    let esc_fmt = process_format_escapes(format, opts.max_output_bytes, b, work)?;
    // `ready` is always true here, so the resumable scan cannot park on a yield.
    let out = resume_printf(&esc_fmt, args, opts, b, work, &mut None, || true)?;
    out.ok_or(FormatLimitKind::OutputSize { limit_bytes: opts.max_output_bytes })
}

pub(crate) fn resume_printf(
    fmt: &[u8],
    args: &[impl core::ops::Deref<Target = [u8]>],
    opts: &PrintfOpts<'_>,
    b: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
    state: &mut Option<PrintfState>,
    ready: impl Fn() -> bool,
) -> Result<Option<PrintfOutput>, FormatLimitKind> {
    let PrintfState { mut i, mut arg_pos, mut args_consumed, mut steps, output, mut string, mut field, mut escape, mut directive, mut time, mut diagnostic } =
        state.take().unwrap_or_else(|| PrintfState {
            i: 0, arg_pos: 0, args_consumed: 0, steps: 0, string: None, field: None, escape: None, directive: None, time: None, diagnostic: None,
            output: PrintfOutput {
                bytes: KVec::new_in(b), stderr: KString::new_in(b), had_error: false, stopped: false,
            },
        });
    let PrintfOutput { bytes: mut out, mut stderr, mut had_error, mut stopped } = output;
    let arg = |index: usize| args.get(index).map_or(b"".as_slice(), |value| &**value);
    let mut fuel_steps = 0usize;
    macro_rules! suspend {
        () => {{
            *state = Some(PrintfState {
                i, arg_pos, args_consumed, steps, string, field, escape, directive, time, diagnostic,
                output: PrintfOutput { bytes: out, had_error, stderr, stopped },
            });
            return Ok(None);
        }};
    }
    'format: loop {
        while (i < fmt.len() && !stopped) || string.is_some() || field.is_some() || escape.is_some() || time.is_some() || diagnostic.is_some() {
            if escape.is_none() && time.is_none() && fuel_steps % 64 == 0 && !ready() {
                suspend!();
            }
            fuel_steps += 1;
            steps += 1;
            if steps % 64 == 0 && work(1).is_err() {
                return Err(FormatLimitKind::OutputSize { limit_bytes: opts.max_output_bytes });
            }

            if let Some(pending) = &mut time {
                let rem = opts.max_output_bytes.saturating_sub(out.len());
                let Some(bytes) = resume_strftime(
                    &fmt[pending.inner.clone()], rem, rem, b, work, &mut pending.renderer, &ready,
                )? else {
                    suspend!();
                };
                field = Some(PrintfField::text(bytes, pending.width, pending.precision, pending.left_align, rem));
                time = None;
                continue;
            }

            if let Some((decoder, width, left_align)) = &mut escape {
                let rem = opts.max_output_bytes.saturating_sub(out.len());
                let raw = arg(arg_pos - 1);
                let decoded = match decoder {
                    ArgumentEscape::Backslash(state) => {
                        resume_b_escapes(raw, rem, b, work, state, &ready)?.map(|value| {
                            stopped = value.stopped;
                            value.bytes
                        })
                    }
                    ArgumentEscape::Quote(state) => resume_quote(raw, rem, b, work, state, &ready)?,
                };
                let Some(bytes) = decoded else {
                    suspend!();
                };
                field = Some(PrintfField::text(bytes, *width, None, *left_align, rem));
                escape = None;
                continue;
            }

            if let Some(offset) = &mut diagnostic {
                let raw = arg(arg_pos - 1);
                if *offset == raw.len() {
                    stderr.try_push_str(": invalid number\n")?;
                    diagnostic = None;
                } else {
                    let (cp, len) = next_utf8_recovery(&raw[*offset..]);
                    let ch = char::from_u32(cp).unwrap_or('\u{FFFD}');
                    if stderr.len().saturating_add(ch.len_utf8() + ": invalid number\n".len()) > opts.max_output_bytes {
                        return Err(FormatLimitKind::OutputSize { limit_bytes: opts.max_output_bytes });
                    }
                    stderr.try_push(ch)?;
                    *offset += len;
                }
                continue;
            }

            if let Some(pending) = &mut field {
                if pending.step(&mut out, work)? {
                    field = None;
                }
                continue;
            }

            if let Some(value) = &mut string {
                // The conversion already consumed its value and any star operands.
                let raw = arg(arg_pos - 1);
                if value.offset < raw.len() && value.precision != Some(value.units) {
                    let (cp, len) = next_utf8_recovery(&raw[value.offset..]);
                    let mut ch = char::from_u32(cp).unwrap_or('\u{FFFD}');
                    if ch.len_utf16() == 2 && value.precision == Some(value.units + 1) {
                        ch = '\u{FFFD}';
                    }
                    let mut buf = [0; 4];
                    let bytes = ch.encode_utf8(&mut buf).as_bytes();
                    let rem = opts.max_output_bytes.saturating_sub(out.len());
                    if value.bytes.len().saturating_add(bytes.len()) > rem {
                        return Err(FormatLimitKind::FormattedValueSize { limit_bytes: rem });
                    }
                    value.bytes.try_extend_from_slice(bytes)?;
                    value.units += ch.len_utf16();
                    value.offset += len;
                    continue;
                }

                let Some(value) = string.take() else { continue };
                let rem = opts.max_output_bytes.saturating_sub(out.len());
                field = Some(push_padded_utf16(value.bytes, value.units, value.width, value.left_align, rem)?);
                continue;
            }

            if fmt[i] != b'%' {
                let rem = opts.max_output_bytes.saturating_sub(out.len());
                if rem == 0 {
                    return Err(FormatLimitKind::OutputSize { limit_bytes: opts.max_output_bytes });
                }
                let (_, len) = next_utf8_recovery(&fmt[i..]);
                if len > rem {
                    return Err(FormatLimitKind::OutputSize { limit_bytes: opts.max_output_bytes });
                }
                out.try_extend_from_slice(&fmt[i..i + len])?;
                i += len;
                continue;
            }

            if i + 1 >= fmt.len() {
                let rem = opts.max_output_bytes.saturating_sub(out.len());
                if rem == 0 {
                    return Err(FormatLimitKind::OutputSize { limit_bytes: opts.max_output_bytes });
                }
                out.try_push(b'%')?;
                i += 1;
                continue;
            }

            if fmt[i + 1] == b'%' {
                let rem = opts.max_output_bytes.saturating_sub(out.len());
                if rem == 0 {
                    return Err(FormatLimitKind::OutputSize { limit_bytes: opts.max_output_bytes });
                }
                out.try_push(b'%')?;
                i += 2;
                continue;
            }

            let rem = opts.max_output_bytes.saturating_sub(out.len());

            // General specifier: %[+-0 #']*[width|*][.[precision|*]][hlL]<spec>
            let scan = directive.get_or_insert_with(|| Directive::new(i + 1));
            if scan.scan(fmt, rem)? {
                continue;
            }
            if scan.star_width || scan.star_precision {
                let Some(value) = scan.operand.step(arg(arg_pos)) else { continue };
                let absolute = value.abs();
                if absolute > MAX_SAFE_INT_F64 || (absolute > rem as f64 && (scan.star_width || value >= 0.0)) {
                    return Err(if scan.star_width {
                        FormatLimitKind::Width { limit_bytes: rem }
                    } else {
                        FormatLimitKind::Precision { limit_bytes: rem }
                    });
                }
                if scan.star_width {
                    scan.width = absolute as usize;
                    if value < 0.0 {
                        scan.flags |= MINUS;
                    }
                    scan.star_width = false;
                } else {
                    // Negative .* precision is omitted.
                    scan.precision = (value >= 0.0).then_some(value as usize);
                    scan.star_precision = false;
                }
                arg_pos += 1;
                args_consumed += 1;
                scan.operand = LeadingInt::default();
                continue;
            }

            let timestamp = if scan.time.is_some() {
                let Some(zone) = printf_zone(opts.tz, &mut scan.tz_offset) else { continue };
                let raw = arg(arg_pos);
                let timestamp = if raw.is_empty() || raw == b"-1" {
                    opts.now_sec
                } else if raw == b"-2" {
                    opts.start_sec
                } else {
                    let Some(value) = scan.operand.step(raw) else { continue };
                    if value.is_finite() { f64_trunc(value) as i64 } else { 0 }
                };
                arg_pos += 1;
                args_consumed += 1;
                Some((timestamp, zone))
            } else {
                None
            };
            let parsed = if scan.time.is_none() && matches!(fmt.get(scan.end), Some(b'd' | b'i' | b'u' | b'o' | b'x' | b'X')) {
                let Some(value) = scan.integer.step(arg(arg_pos)) else { continue };
                Some(value)
            } else {
                None
            };
            let parsed_float = if scan.time.is_none() && matches!(fmt.get(scan.end), Some(b'f' | b'F' | b'e' | b'E' | b'g' | b'G')) {
                let Some(value) = scan.float.step(arg(arg_pos)) else { continue };
                value.unwrap_or(0.0)
            } else {
                0.0
            };
            let Some(Directive { end: j, flags, width, precision, time: inner_time, .. }) = directive.take()
            else { continue };
            let flag_plus = flags & PLUS != 0;
            let flag_minus = flags & MINUS != 0;
            let flag_zero = flags & ZERO != 0;
            let flag_space = flags & SPACE != 0;
            let flag_hash = flags & HASH != 0;

            if let (Some(inner), Some((ts, zone))) = (inner_time, timestamp) {
                time = Some(PrintfTime {
                    inner, width, precision, left_align: flag_minus,
                    renderer: StrftimeState::new(ts, zone, b),
                });
                i = j;
                continue;
            }

            if j >= fmt.len() {
                had_error = true;
                stderr.clear();
                stderr.try_push_str("printf: [sprintf] unexpected placeholder\n")?;
                out.clear();
                break 'format;
            }

            let spec = fmt[j];
            i = j + 1;

            if !matches!(
                spec,
                b'd' | b'i' | b'u' | b'o' | b'x' | b'X' | b'f' | b'F' | b'e' | b'E' | b'g'
                    | b'G' | b'c' | b's' | b'q' | b'b'
            ) || (spec == b'q' && precision.is_some())
            {
                had_error = true;
                stderr.clear();
                stderr.try_push_str("printf: [sprintf] unexpected placeholder\n")?;
                out.clear();
                break 'format;
            }

            let arg = arg(arg_pos);
            arg_pos += 1;
            args_consumed += 1;

            let zero_eff = flag_zero && !flag_minus && precision.is_none();

            if parsed.is_some_and(|number| number.invalid) {
                had_error = true;
                let min_size = stderr.len().saturating_add(arg.len()).saturating_add("printf: : invalid number\n".len());
                if min_size > opts.max_output_bytes {
                    return Err(FormatLimitKind::OutputSize { limit_bytes: opts.max_output_bytes });
                }
                stderr.try_push_str("printf: ")?;
                diagnostic = Some(0);
            }
            match spec {
                b'd' | b'i' => {
                    let Some(parsed) = parsed else { continue };
                    let val = if parsed.value == 0.0 { 0.0 } else { parsed.value };
                    let prefix: &[u8] = if val < 0.0 {
                        b"-"
                    } else if flag_plus {
                        b"+"
                    } else if flag_space {
                        b" "
                    } else {
                        b""
                    };
                    let abs_str = js_text(val.abs(), b)?;
                    field = Some(push_padded_numeric(
                        prefix,
                        precision.unwrap_or(0),
                        abs_str.into_bytes(),
                        width,
                        flag_minus,
                        zero_eff,
                        rem,
                    )?);
                }
                b'u' => {
                    let Some(parsed) = parsed else { continue };
                    let val = if parsed.value < 0.0 {
                        to_uint32_f64(parsed.value)
                    } else if parsed.value == 0.0 {
                        0.0
                    } else {
                        parsed.value
                    };
                    let prefix: &[u8] = if flag_plus {
                        b"+"
                    } else if flag_space {
                        b" "
                    } else {
                        b""
                    };
                    let abs_str = js_text(val, b)?;
                    field = Some(push_padded_numeric(
                        prefix,
                        precision.unwrap_or(0),
                        abs_str.into_bytes(),
                        width,
                        flag_minus,
                        zero_eff,
                        rem,
                    )?);
                }
                b'o' | b'x' | b'X' => {
                    let Some(parsed) = parsed else { continue };
                    let mut digits = KString::new_in(b);
                    let radix = if spec == b'o' { 8 } else { 16 };
                    fmt_f64_abs_radix(parsed.value, radix, spec == b'X', &mut digits)?;
                    let prec = precision.unwrap_or(0);
                    if spec == b'o' {
                        let need_hash_zero = flag_hash
                            && !digits.as_bytes().starts_with(b"0")
                            && prec <= digits.len();
                        let prefix: &[u8] = if need_hash_zero { b"0" } else { b"" };
                        field = Some(push_padded_numeric(
                            prefix,
                            prec,
                            digits.into_bytes(),
                            width,
                            flag_minus,
                            zero_eff,
                            rem,
                        )?);
                    } else {
                        let val_is_zero = parsed.value == 0.0;
                        let prefix: &[u8] = if flag_hash && !val_is_zero {
                            if spec == b'X' { b"0X" } else { b"0x" }
                        } else {
                            b""
                        };
                        field = Some(push_padded_numeric(
                            prefix,
                            prec,
                            digits.into_bytes(),
                            width,
                            flag_minus,
                            zero_eff,
                            rem,
                        )?);
                    }
                }
                b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
                    let raw_val = parsed_float;
                    let val = if raw_val.is_nan() || raw_val == 0.0 {
                        0.0
                    } else {
                        raw_val
                    };
                    let prec = precision.unwrap_or(6);
                    let body = match spec {
                        b'f' | b'F' => fmt_f64_fixed(val.abs(), prec, b),
                        b'e' | b'E' => fmt_f64_exp(val.abs(), prec, spec == b'E', true, b),
                        _ => fmt_f64_prec(
                            val.abs(),
                            prec.max(1),
                            spec == b'G',
                            flag_hash,
                            true,
                            b,
                        ),
                    };
                    if let Err(FloatFmtError::PrecisionRange) = body {
                        had_error = true;
                        stderr.clear();
                        let msg = match spec {
                            b'f' | b'F' => "printf: toFixed() digits argument must be between 0 and 100\n",
                            b'e' | b'E' => "printf: toExponential() argument must be between 0 and 100\n",
                            _ => "printf: toPrecision() argument must be between 1 and 100\n",
                        };
                        stderr.try_push_str(msg)?;
                        out.clear();
                        break 'format;
                    }
                    let mut body = match body {
                        Ok(s) => s,
                        Err(FloatFmtError::Mem(e)) => return Err(FormatLimitKind::Mem(e)),
                        Err(FloatFmtError::PrecisionRange) => unreachable!(),
                        Err(e @ FloatFmtError::Capacity) => {
                            return Err(FormatLimitKind::Mem(e.into_mem_error()))
                        }
                    };
                    if matches!(spec, b'f' | b'F') && flag_hash && prec == 0 && val.is_finite() {
                        body.try_push('.')?;
                    }
                    let prefix: &[u8] = if val < 0.0 {
                        b"-"
                    } else if flag_plus {
                        b"+"
                    } else if flag_space {
                        b" "
                    } else {
                        b""
                    };
                    let zero_pad = flag_zero && !flag_minus && val.is_finite();
                    field = Some(push_padded_numeric(
                        prefix,
                        0,
                        body.into_bytes(),
                        width,
                        flag_minus,
                        zero_pad,
                        rem,
                    )?);
                }
                b'c' => {
                    let mut bytes = KVec::new_in(b);
                    if let Some(&first) = arg.first() {
                        let mut buf = [0; 4];
                        bytes.try_extend_from_slice(char::from(first).encode_utf8(&mut buf).as_bytes())?;
                    }
                    field = Some(push_padded_utf16(bytes, usize::from(!arg.is_empty()), width, flag_minus, rem)?);
                }
                b's' => {
                    string = Some(PrintfString {
                        offset: 0, units: 0,
                        bytes: KVec::with_capacity_in(arg.len().min(rem).min(64), b)?,
                        precision, width,
                        left_align: flag_minus,
                    });
                }
                b'q' => {
                    escape = Some((ArgumentEscape::Quote(QuoteState::new(b)), width, flag_minus));
                }
                b'b' => {
                    escape = Some((ArgumentEscape::Backslash(BEscapeState::new(b)), width, flag_minus));
                }
                _ => {}
            }
        }

        if stopped || arg_pos >= args.len() || args_consumed == 0 {
            break;
        }
        i = 0;
        args_consumed = 0;
    }

    Ok(Some(PrintfOutput {
        bytes: out,
        had_error,
        stderr,
        stopped,
    }))
}

fn awk_num(arg: Option<&AwkArg<'_>>, work: &mut dyn FnMut(u64) -> Result<(), ()>, cap: usize) -> Result<f64, FormatLimitKind> {
    Ok(match arg {
        Some(AwkArg::Num(n)) => {
            if n.is_nan() || *n == 0.0 {
                0.0
            } else {
                *n
            }
        }
        Some(AwkArg::Str(s)) => {
            charge_bytes(work, s.len(), cap)?;
            let v = parse_f64_strict(s).unwrap_or(0.0);
            if v.is_nan() || v == 0.0 { 0.0 } else { v }
        }
        None => 0.0,
    })
}

fn awk_str(
    arg: Option<&AwkArg<'_>>,
    precision: Option<usize>,
    rem: usize,
    max_bytes: usize,
    b: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<(KVec<u8>, usize), FormatLimitKind> {
    let number;
    let mut raw = match arg {
        Some(AwkArg::Str(raw)) => *raw,
        Some(AwkArg::Num(n)) => {
            number = js_text(*n, b)?;
            number.as_bytes()
        }
        None => b"",
    };
    let mut out = KVec::new_in(b);
    let mut units = 0;
    let mut steps = 0;
    while !raw.is_empty() && precision != Some(units) {
        awk_step(&mut steps, work, max_bytes)?;
        let (cp, len) = next_utf8_recovery(raw);
        let mut ch = char::from_u32(cp).unwrap_or('\u{FFFD}');
        if ch.len_utf16() == 2 && precision == Some(units + 1) {
            ch = '\u{FFFD}';
        }
        let mut buf = [0; 4];
        let bytes = ch.encode_utf8(&mut buf).as_bytes();
        if out.len().saturating_add(bytes.len()) > rem {
            return Err(FormatLimitKind::FormattedValueSize { limit_bytes: max_bytes });
        }
        out.try_extend_from_slice(bytes)?;
        raw = &raw[len..];
        units += ch.len_utf16();
    }
    Ok((out, units))
}

fn strip_awk_g_zeros(s: &str, b: &Budget) -> Result<KString, FormatLimitKind> {
    let bytes = s.as_bytes();
    let e_pos = bytes.iter().position(|&c| c == b'e' || c == b'E');
    let mant = match e_pos {
        Some(p) => &bytes[..p],
        None => bytes,
    };
    let exp_part = match e_pos {
        Some(p) => &bytes[p..],
        None => b"",
    };
    let kept_mant = if mant.contains(&b'.') {
        let mut end = mant.len();
        while end > 0 && mant[end - 1] == b'0' {
            end -= 1;
        }
        if end > 0 && mant[end - 1] == b'.' {
            end -= 1;
        }
        &mant[..end]
    } else {
        mant
    };
    let mut out = KString::new_in(b);
    out.try_push_str(core::str::from_utf8(kept_mant).unwrap_or(""))?;
    out.try_push_str(core::str::from_utf8(exp_part).unwrap_or(""))?;
    Ok(out)
}

fn awk_step(steps: &mut usize, work: &mut dyn FnMut(u64) -> Result<(), ()>, max_bytes: usize) -> Result<(), FormatLimitKind> {
    if *steps % 64 == 0 && work(1).is_err() {
        return Err(FormatLimitKind::FormattedValueSize { limit_bytes: max_bytes });
    }
    *steps += 1;
    Ok(())
}

pub fn format_awk_printf(
    format: &[u8],
    args: &[AwkArg<'_>],
    max_bytes: usize,
    b: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<KVec<u8>, FormatLimitKind> {
    let cap = 10_000usize.min(max_bytes);
    let fmt = format;
    let mut out = KVec::new_in(b);
    let mut value_idx = 0usize;
    let mut i = 0usize;
    let mut steps = 0usize;

    let push_bytes = |out: &mut KVec<u8>, mut slice: &[u8], steps: &mut usize, work: &mut dyn FnMut(u64) -> Result<(), ()>| -> Result<(), FormatLimitKind> {
        if out.len().saturating_add(slice.len()) > max_bytes {
            return Err(FormatLimitKind::FormattedValueSize { limit_bytes: max_bytes });
        }
        while !slice.is_empty() {
            awk_step(steps, work, max_bytes)?;
            let (cp, len) = next_utf8_recovery(slice);
            let mut buf = [0; 4];
            let bytes = char::from_u32(cp).unwrap_or('\u{FFFD}').encode_utf8(&mut buf).as_bytes();
            if out.len().saturating_add(bytes.len()) > max_bytes {
                return Err(FormatLimitKind::FormattedValueSize { limit_bytes: max_bytes });
            }
            out.try_extend_from_slice(bytes)?;
            slice = &slice[len..];
        }
        Ok(())
    };

    while i < fmt.len() {
        awk_step(&mut steps, work, max_bytes)?;

        if fmt[i] == b'\\' {
            if i + 1 < fmt.len() {
                let ch = match fmt[i + 1] {
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    b'\\' => b'\\',
                    other => other,
                };
                if fmt[i + 1].is_ascii() {
                    push_bytes(&mut out, &[ch], &mut steps, work)?;
                    i += 2;
                } else {
                    let (_, len) = next_utf8_recovery(&fmt[i + 1..]);
                    push_bytes(&mut out, &fmt[i + 1..i + 1 + len], &mut steps, work)?;
                    i += 1 + len;
                }
            } else {
                push_bytes(&mut out, b"\\", &mut steps, work)?;
                i += 1;
            }
            continue;
        }

        if fmt[i] != b'%' {
            let (_, len) = next_utf8_recovery(&fmt[i..]);
            push_bytes(&mut out, &fmt[i..i + len], &mut steps, work)?;
            i += len;
            continue;
        }

        if i + 1 >= fmt.len() {
            push_bytes(&mut out, b"%", &mut steps, work)?;
            i += 1;
            continue;
        }
        if fmt[i + 1] == b'%' {
            push_bytes(&mut out, b"%", &mut steps, work)?;
            i += 2;
            continue;
        }

        let dir_start = i;
        let mut j = i + 1;

        // Optional `%n$` 1-based positional index
        let mut explicit_idx: Option<usize> = None;
        let d_start = j;
        let mut pos_num = 0usize;
        while j < fmt.len() && fmt[j].is_ascii_digit() {
            awk_step(&mut steps, work, max_bytes)?;
            pos_num = pos_num.saturating_mul(10).saturating_add((fmt[j] - b'0') as usize);
            j += 1;
        }
        if j > d_start && j < fmt.len() && fmt[j] == b'$' {
            explicit_idx = Some(pos_num.saturating_sub(1));
            j += 1;
        } else {
            j = d_start;
        }

        let mut flag_plus = false;
        let mut flag_minus = false;
        let mut flag_zero = false;
        let mut flag_space = false;
        while j < fmt.len() {
            awk_step(&mut steps, work, max_bytes)?;
            match fmt[j] {
                b'+' => flag_plus = true,
                b'-' => flag_minus = true,
                b'0' => flag_zero = true,
                b' ' => flag_space = true,
                b'#' => {}
                _ => break,
            }
            j += 1;
        }

        let mut width = 0usize;
        if j < fmt.len() && fmt[j] == b'*' {
            j += 1;
            let w_val = f64_floor(awk_num(args.get(value_idx), work, max_bytes)?);
            value_idx += 1;
            let abs_w = w_val.abs();
            if abs_w > (cap as f64) {
                return Err(FormatLimitKind::Width { limit_bytes: cap });
            }
            if w_val < 0.0 {
                flag_minus = true;
            }
            width = abs_w as usize;
        } else {
            while j < fmt.len() && fmt[j].is_ascii_digit() {
                awk_step(&mut steps, work, max_bytes)?;
                width = width
                    .checked_mul(10)
                    .and_then(|v| v.checked_add((fmt[j] - b'0') as usize))
                    .ok_or(FormatLimitKind::Width { limit_bytes: cap })?;
                if width > cap {
                    return Err(FormatLimitKind::Width { limit_bytes: cap });
                }
                j += 1;
            }
        }

        let mut precision: Option<usize> = None;
        if j < fmt.len() && fmt[j] == b'.' {
            j += 1;
            if j < fmt.len() && fmt[j] == b'*' {
                j += 1;
                let p_val = f64_floor(awk_num(args.get(value_idx), work, max_bytes)?);
                value_idx += 1;
                if p_val >= 0.0 {
                    if p_val > (cap as f64) {
                        return Err(FormatLimitKind::Precision { limit_bytes: cap });
                    }
                    precision = Some(p_val as usize);
                }
            } else {
                let p_start = j;
                let mut p = 0usize;
                while j < fmt.len() && fmt[j].is_ascii_digit() {
                    awk_step(&mut steps, work, max_bytes)?;
                    p = p
                        .checked_mul(10)
                        .and_then(|v| v.checked_add((fmt[j] - b'0') as usize))
                        .ok_or(FormatLimitKind::Precision { limit_bytes: cap })?;
                    if p > cap {
                        return Err(FormatLimitKind::Precision { limit_bytes: cap });
                    }
                    j += 1;
                }
                if j > p_start {
                    precision = Some(p);
                }
            }
        }

        // Length modifiers: hh, ll, l, z, j, h
        while j < fmt.len() && matches!(fmt[j], b'h' | b'l' | b'z' | b'j') {
            awk_step(&mut steps, work, max_bytes)?;
            j += 1;
        }

        if j >= fmt.len() {
            push_bytes(&mut out, &fmt[dir_start..], &mut steps, work)?;
            break;
        }

        let spec = fmt[j];
        let (_, spec_len) = next_utf8_recovery(&fmt[j..]);
        let dir_end = j + spec_len;

        if !matches!(
            spec,
            b's' | b'd' | b'i' | b'o' | b'x' | b'X' | b'f' | b'e' | b'E' | b'g' | b'G' | b'c'
        ) {
            push_bytes(&mut out, &fmt[dir_start..dir_end], &mut steps, work)?;
            i = dir_end;
            continue;
        }

        i = dir_end;
        let arg = if let Some(idx) = explicit_idx {
            args.get(idx)
        } else {
            let a = args.get(value_idx);
            value_idx += 1;
            a
        };

        let rem = max_bytes.saturating_sub(out.len());
        let zero_eff = flag_zero && !flag_minus && precision.is_none();

        match spec {
            b's' => {
                let (truncated, units) = awk_str(arg, precision, rem, max_bytes, b, work)?;
                if truncated.len().saturating_add(width.saturating_sub(units)) > rem {
                    return Err(FormatLimitKind::FormattedValueSize { limit_bytes: max_bytes });
                }
                push_padded_utf16(truncated, units, width, flag_minus, rem)?.finish(&mut out, work)?;
            }
            b'c' => {
                let mut tmp = KVec::new_in(b);
                match arg {
                    Some(AwkArg::Num(n)) => {
                        let unit = ((f64_trunc(*n) as i64 as u32) & 0xffff) as u32;
                        let ch = char::from_u32(unit).unwrap_or('\u{FFFD}');
                        let mut buf = [0u8; 4];
                        tmp.try_extend_from_slice(ch.encode_utf8(&mut buf).as_bytes())?;
                    }
                    Some(AwkArg::Str(s)) => {
                        if !s.is_empty() {
                            let (cp, _) = next_utf8_recovery(s);
                            let ch = char::from_u32(cp).unwrap_or('\u{FFFD}');
                            let mut buf = [0u8; 4];
                            tmp.try_extend_from_slice(ch.encode_utf8(&mut buf).as_bytes())?;
                        }
                    }
                    None => {}
                }
                let units = utf16_units_len(&tmp);
                push_padded_utf16(tmp, units, width, flag_minus, rem)?.finish(&mut out, work)?;
            }
            b'd' | b'i' => {
                let num = f64_floor(awk_num(arg, work, max_bytes)?);
                let val = if num == 0.0 { 0.0 } else { num };
                let prefix: &[u8] = if val < 0.0 {
                    b"-"
                } else if flag_plus {
                    b"+"
                } else if flag_space {
                    b" "
                } else {
                    b""
                };
                let abs_str = js_text(val.abs(), b)?;
                push_padded_numeric(
                    prefix,
                    precision.unwrap_or(0),
                    abs_str.into_bytes(),
                    width,
                    flag_minus,
                    zero_eff,
                    rem,
                ).map_err(|e| match e {
                    FormatLimitKind::FormattedValueSize { .. } => {
                        FormatLimitKind::FormattedValueSize { limit_bytes: max_bytes }
                    }
                    other => other,
                })?.finish(&mut out, work)?;
            }
            b'o' | b'x' | b'X' => {
                let num = f64_floor(awk_num(arg, work, max_bytes)?);
                let val = if num == 0.0 { 0.0 } else { num };
                let prefix: &[u8] = if val < 0.0 { b"-" } else { b"" };
                let mut digits = KString::new_in(b);
                let radix = if spec == b'o' { 8 } else { 16 };
                fmt_f64_abs_radix(val, radix, spec == b'X', &mut digits)?;
                push_padded_numeric(
                    prefix,
                    precision.unwrap_or(0),
                    digits.into_bytes(),
                    width,
                    flag_minus,
                    zero_eff,
                    rem,
                ).map_err(|e| match e {
                    FormatLimitKind::FormattedValueSize { .. } => {
                        FormatLimitKind::FormattedValueSize { limit_bytes: max_bytes }
                    }
                    other => other,
                })?.finish(&mut out, work)?;
            }
            b'f' | b'e' | b'E' | b'g' | b'G' => {
                let prec = precision.unwrap_or(6);
                if prec > 100 {
                    return Err(FormatLimitKind::AwkFloatPrecision);
                }
                let raw_val = awk_num(arg, work, max_bytes)?;
                let val = if raw_val.is_nan() || raw_val == 0.0 {
                    0.0
                } else {
                    raw_val
                };
                let prefix: &[u8] = if val < 0.0 { b"-" } else { b"" };
                let body = match spec {
                    b'f' => fmt_f64_fixed(val.abs(), prec, b).map_err(|e| match e {
                        FloatFmtError::PrecisionRange => FormatLimitKind::AwkFloatPrecision,
                        FloatFmtError::Mem(m) => FormatLimitKind::Mem(m),
                        FloatFmtError::Capacity => FormatLimitKind::Mem(e.into_mem_error()),
                    })?,
                    b'e' | b'E' => fmt_f64_exp(val.abs(), prec, spec == b'E', false, b).map_err(|e| match e {
                        FloatFmtError::PrecisionRange => FormatLimitKind::AwkFloatPrecision,
                        FloatFmtError::Mem(m) => FormatLimitKind::Mem(m),
                        FloatFmtError::Capacity => FormatLimitKind::Mem(e.into_mem_error()),
                    })?,
                    _ => {
                        if val == 0.0 {
                            KString::try_from_str_in("0", b)?
                        } else {
                            let p = prec.max(1);
                            let exp = exact_decimal_exp(val.abs());
                            let raw_s = if exp < -4 || exp >= p as i32 {
                                fmt_f64_exp(val.abs(), p - 1, spec == b'G', false, b)
                            } else {
                                fmt_f64_prec(val.abs(), p, spec == b'G', true, false, b)
                            }
                            .map_err(|e| match e {
                                FloatFmtError::PrecisionRange => FormatLimitKind::AwkFloatPrecision,
                                FloatFmtError::Mem(m) => FormatLimitKind::Mem(m),
                                FloatFmtError::Capacity => FormatLimitKind::Mem(e.into_mem_error()),
                            })?;
                            strip_awk_g_zeros(raw_s.as_str(), b)?
                        }
                    }
                };
                push_padded_numeric(
                    prefix,
                    0,
                    body.into_bytes(),
                    width,
                    flag_minus,
                    false,
                    rem,
                ).map_err(|e| match e {
                    FormatLimitKind::FormattedValueSize { .. } => {
                        FormatLimitKind::FormattedValueSize { limit_bytes: max_bytes }
                    }
                    other => other,
                })?.finish(&mut out, work)?;
            }
            _ => {}
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::LeadingInt;

    fn parse_leading(raw: &[u8]) -> f64 {
        let mut s = LeadingInt::default();
        loop {
            if let Some(v) = s.step(raw) {
                return v;
            }
        }
    }

    #[test]
    fn leading_int_parity_309_310_digits_and_signs() {
        fn exp(s: &str) -> f64 { s.trim().parse::<f64>().unwrap() }
        let cases = [
            "1".to_owned() + &"0".repeat(308),
            "1".to_owned() + &"0".repeat(309),
            "-".to_owned() + &"1" + &"0".repeat(308),
            "-".to_owned() + &"1" + &"0".repeat(309),
            "9".repeat(309),
            "9".repeat(310),
            "-".to_owned() + &"9".repeat(309),
            "-".to_owned() + &"9".repeat(310),
            "+42".to_owned(),
            "-42".to_owned(),
            "   -12345".to_owned(),
            "00042".to_owned(),
        ];
        for raw in cases {
            assert_eq!(
                parse_leading(raw.as_bytes()).to_bits(),
                exp(&raw).to_bits(),
                "LeadingInt raw={raw}"
            );
        }
        assert_eq!(parse_leading(b"-42"), -42.0);
        assert_eq!(parse_leading(b"   42"), 42.0);
        assert_eq!(parse_leading(("9".repeat(310)).as_bytes()), f64::INFINITY);
        assert_eq!(parse_leading(("9".repeat(1540)).as_bytes()), f64::INFINITY);
        assert_eq!(
            parse_leading(("-".to_owned() + &"9".repeat(1540)).as_bytes()),
            f64::NEG_INFINITY
        );
        assert_eq!(
            parse_leading(("-".to_owned() + &"9".repeat(310)).as_bytes()),
            f64::NEG_INFINITY
        );
    }
}
