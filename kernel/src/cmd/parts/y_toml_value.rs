//! L15b-2 X3. One TOML right-hand side in the shared jq arena.
use super::y_format::Doc;
use crate::cmd::jq_core::{ArrayId, Meter, ObjectId, QueryFail, TextId, Value};
use crate::cmd::support;
use crate::mem::{Budget, KBytes, KMap, KVec, MemError};
use crate::num::PrintfFloatScan;

fn boundary(byte: Option<&u8>) -> bool {
    matches!(byte, None | Some(b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}' | b'#'))
}

// A TOML digit separator must sit between digits of the same component.
// Validate as we scan, then feed the compact decimal to the kernel converter.
#[derive(Default)]
struct Number {
    radix: u32,
    integer: f64,
    zero: bool,
    fraction: bool,
    exponent: bool,
    digit: bool,
    convert: PrintfFloatScan,
}

impl Number {
    fn start(src: &[u8]) -> (Self, usize) {
        let radix = match src {
            [b'0', b'x', ..] => 16,
            [b'0', b'b', ..] => 2,
            [b'0', b'o', ..] => 8,
            _ => 10,
        };
        (Self { radix, ..Self::default() }, if radix == 10 { 0 } else { 2 })
    }

    fn take(&mut self, b: u8, next: Option<&u8>, buf: &mut KBytes) -> Result<bool, MemError> {
        if b == b'_' && self.digit {
            self.digit = false;
            return Ok(next.is_some_and(|&c| char::from(c).is_digit(self.radix)));
        }
        if self.radix != 10 {
            let Some(n) = char::from(b).to_digit(self.radix) else { return Ok(false) };
            self.integer = self.integer * f64::from(self.radix) + f64::from(n);
            self.digit = true;
            return Ok(true);
        }
        match b {
            b'+' | b'-' if buf.is_empty() || matches!(buf.as_slice().last(), Some(b'e' | b'E')) => {}
            b'.' if self.digit && !self.fraction && !self.exponent => self.fraction = true,
            b'e' | b'E' if self.digit && !self.exponent => self.exponent = true,
            b'0'..=b'9' if !self.fraction && !self.exponent => {
                if self.zero { return Ok(false); }
                self.zero = b == b'0' && matches!(buf.as_slice(), [] | [b'+' | b'-']);
            }
            b'0'..=b'9' => {}
            _ => return Ok(false),
        }
        buf.try_push(b)?;
        self.digit = b.is_ascii_digit();
        Ok(true)
    }

    fn step(&mut self, decimal: &[u8]) -> Option<Option<f64>> {
        if !self.digit { return Some(None); }
        if self.radix != 10 { return Some(Some(self.integer)); }
        self.convert.step(decimal)
    }
}

fn literal(src: &[u8]) -> Option<(Value, usize)> {
    let (value, n) = if src.starts_with(b"true") {
        (Value::Bool(true), 4)
    } else if src.starts_with(b"false") {
        (Value::Bool(false), 5)
    } else {
        let sign = usize::from(matches!(src.first(), Some(b'+' | b'-')));
        let num = match src.get(sign..sign + 3)? {
            b"inf" if src.first() == Some(&b'-') => f64::NEG_INFINITY,
            b"inf" => f64::INFINITY,
            b"nan" => f64::NAN,
            _ => return None,
        };
        (Value::Num(num), sign + 3)
    };
    boundary(src.get(n)).then_some((value, n))
}

fn local_date(src: &[u8]) -> bool {
    let Some(day) = src.get(..10) else { return false };
    day.get(4) == Some(&b'-') && day.get(7) == Some(&b'-') && boundary(src.get(10))
        && support::date_parse::parse_date_ms(day, 0).is_some()
}

#[derive(Clone, Copy)]
struct Quoted {
    quote: u8,
    triple: bool,
    // A line-ending backslash trims whitespace through at least one newline.
    folding: bool,
    newline: bool,
}

enum Piece {
    More(usize),
    Char(char, usize),
    End(usize),
}

impl Quoted {
    fn start(src: &[u8], quote: u8) -> (Self, usize) {
        let triple = src.starts_with(&[quote; 3]);
        let n = if !triple { 1 } else {
            match src.get(3..) {
                Some([b'\r', b'\n', ..]) => 5,
                Some([b'\n', ..]) => 4,
                _ => 3,
            }
        };
        (Self { quote, triple, folding: false, newline: false }, n)
    }

    fn piece(&mut self, src: &[u8]) -> Option<Piece> {
        use Piece::*;
        let &b = src.first()?;
        let newline = match src {
            [b'\r', b'\n', ..] => 2,
            [b'\n', ..] => 1,
            _ => 0,
        };
        if self.folding {
            if newline > 0 {
                self.newline = true;
                return Some(More(newline));
            }
            if matches!(b, b' ' | b'\t') { return Some(More(1)); }
            if !self.newline { return None; }
            self.folding = false;
        }
        if b == self.quote {
            if !self.triple { return Some(End(1)); }
            // Four or five closing quotes contribute one or two literal quotes.
            let run = src.iter().take(6).take_while(|&&c| c == b).count();
            return match run {
                3 => Some(End(3)),
                6 => None,
                _ => Some(Char(char::from(b), 1)),
            };
        }
        if newline > 0 { return self.triple.then_some(Char('\n', newline)); }
        if b == b'\\' && self.quote == b'"' {
            let c = match src.get(1)? {
                b' ' | b'\t' | b'\n' | b'\r' if self.triple => {
                    self.folding = true;
                    self.newline = false;
                    return Some(More(1));
                }
                b'b' => '\u{8}',
                b't' => '\t',
                b'n' => '\n',
                b'f' => '\u{c}',
                b'r' => '\r',
                b'"' => '"',
                b'\\' => '\\',
                code @ (b'u' | b'U') => {
                    let end = if *code == b'u' { 6 } else { 10 };
                    let mut cp = 0;
                    for &digit in src.get(2..end)? {
                        cp = (cp << 4) | char::from(digit).to_digit(16)?;
                    }
                    return Some(Char(char::from_u32(cp)?, end));
                }
                _ => return None,
            };
            return Some(Char(c, 2));
        }
        if (b < 32 && b != b'\t') || b == 127 { return None; }
        let n = support::utf8::next_char_len(src);
        let ch = core::str::from_utf8(src.get(..n)?).ok()?.chars().next()?;
        Some(Char(ch, n))
    }
}

fn append(buf: &mut KBytes, units: &mut u32, ch: char, meter: &Meter) -> Result<(), QueryFail> {
    let next = units.checked_add(ch.len_utf16() as u32).ok_or(MemError::Overflow)?;
    meter.string(u64::from(next))?;
    support::push_cp_utf8(buf, u32::from(ch))?;
    *units = next;
    Ok(())
}
