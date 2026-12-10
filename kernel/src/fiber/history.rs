//! `history` builtin (L6b-1 S4, spec section 5.5): the list is the `BASH_HISTORY`
//! env var holding one JSON text, re-parsed on every call and never appended to.
//! Oracle snapshot rulings that depart from the section 5.5 text: only a first
//! argument of exactly `-c` clears (`-awrnpdsc`, `-clean`, `-cc` list), compound
//! entries print by JavaScript `String()` rules, a top-level JSON string lists
//! its scalars, and a top-level `null` fails with the reference diagnostic.
use super::*;

const MAX_JSON_DEPTH: usize = 256;

fn skip_ws(bytes: &[u8], mut pos: usize) -> usize {
    while matches!(bytes.get(pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        pos += 1;
    }
    pos
}

fn hex4(bytes: &[u8], pos: usize) -> Option<u32> {
    let mut value: u32 = 0;
    for i in 0..4 {
        let digit = match bytes.get(pos + i) {
            Some(c @ b'0'..=b'9') => u32::from(c - b'0'),
            Some(c @ b'a'..=b'f') => u32::from(c - b'a') + 10,
            Some(c @ b'A'..=b'F') => u32::from(c - b'A') + 10,
            _ => return None,
        };
        value = value * 16 + digit;
    }
    Some(value)
}

fn scan_string(bytes: &[u8], pos: usize) -> Option<usize> {
    let mut p = pos + 1;
    loop {
        match bytes.get(p) {
            None => return None,
            Some(b'"') => return Some(p + 1),
            Some(b'\\') => match bytes.get(p + 1) {
                Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => p += 2,
                Some(b'u') => {
                    hex4(bytes, p + 2)?;
                    p += 6;
                }
                _ => return None,
            },
            Some(c) if *c < 0x20 => return None,
            Some(_) => p += 1,
        }
    }
}

fn scan_number(bytes: &[u8], pos: usize) -> Option<usize> {
    let mut p = pos;
    if bytes.get(p) == Some(&b'-') {
        p += 1;
    }
    match bytes.get(p) {
        Some(b'0') => p += 1,
        Some(c) if c.is_ascii_digit() => {
            while bytes.get(p).is_some_and(u8::is_ascii_digit) {
                p += 1;
            }
        }
        _ => return None,
    }
    if bytes.get(p) == Some(&b'.') {
        p += 1;
        let digits = p;
        while bytes.get(p).is_some_and(u8::is_ascii_digit) {
            p += 1;
        }
        if p == digits {
            return None;
        }
    }
    if matches!(bytes.get(p), Some(b'e' | b'E')) {
        p += 1;
        if matches!(bytes.get(p), Some(b'+' | b'-')) {
            p += 1;
        }
        let digits = p;
        while bytes.get(p).is_some_and(u8::is_ascii_digit) {
            p += 1;
        }
        if p == digits {
            return None;
        }
    }
    Some(p)
}

fn scan_literal(bytes: &[u8], pos: usize, literal: &[u8]) -> Option<usize> {
    bytes.get(pos..pos + literal.len())?;
    if bytes.get(pos..pos + literal.len()) == Some(literal) {
        Some(pos + literal.len())
    } else {
        None
    }
}

/// End of the JSON value at `pos` (first byte, no leading whitespace), validated.
