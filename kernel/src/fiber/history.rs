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
fn scan_value(bytes: &[u8], pos: usize, depth: usize) -> Option<usize> {
    if depth > MAX_JSON_DEPTH {
        return None;
    }
    match bytes.get(pos) {
        Some(b'"') => scan_string(bytes, pos),
        Some(b't') => scan_literal(bytes, pos, b"true"),
        Some(b'f') => scan_literal(bytes, pos, b"false"),
        Some(b'n') => scan_literal(bytes, pos, b"null"),
        Some(b'-') | Some(b'0'..=b'9') => scan_number(bytes, pos),
        Some(b'[') => {
            let mut p = skip_ws(bytes, pos + 1);
            if bytes.get(p) == Some(&b']') {
                return Some(p + 1);
            }
            loop {
                p = scan_value(bytes, p, depth + 1)?;
                p = skip_ws(bytes, p);
                match bytes.get(p) {
                    Some(b',') => p = skip_ws(bytes, p + 1),
                    Some(b']') => return Some(p + 1),
                    _ => return None,
                }
            }
        }
        Some(b'{') => {
            let mut p = skip_ws(bytes, pos + 1);
            if bytes.get(p) == Some(&b'}') {
                return Some(p + 1);
            }
            loop {
                if bytes.get(p) != Some(&b'"') {
                    return None;
                }
                p = skip_ws(bytes, scan_string(bytes, p)?);
                if bytes.get(p) != Some(&b':') {
                    return None;
                }
                p = skip_ws(bytes, scan_value(bytes, skip_ws(bytes, p + 1), depth + 1)?);
                match bytes.get(p) {
                    Some(b',') => p = skip_ws(bytes, p + 1),
                    Some(b'}') => return Some(p + 1),
                    _ => return None,
                }
            }
        }
        _ => None,
    }
}

fn push_codepoint(out: &mut KBytes, cp: u32) -> Result<(), Fail> {
    if cp < 0x80 {
        out.try_push(cp as u8)?;
    } else if cp < 0x800 {
        out.try_push(0xc0 | (cp >> 6) as u8)?;
        out.try_push(0x80 | (cp & 0x3f) as u8)?;
    } else if cp < 0x1_0000 {
        out.try_push(0xe0 | (cp >> 12) as u8)?;
        out.try_push(0x80 | ((cp >> 6) & 0x3f) as u8)?;
        out.try_push(0x80 | (cp & 0x3f) as u8)?;
    } else {
        out.try_push(0xf0 | (cp >> 18) as u8)?;
        out.try_push(0x80 | ((cp >> 12) & 0x3f) as u8)?;
        out.try_push(0x80 | ((cp >> 6) & 0x3f) as u8)?;
        out.try_push(0x80 | (cp & 0x3f) as u8)?;
    }
    Ok(())
}

/// Decodes a validated JSON string span (quotes included) into `out`.
#[inline(never)]
fn decode_string(span: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    let mut p = 1usize;
    let mut run = 1usize;
    while let Some(&c) = span.get(p) {
        if c == b'"' {
            out.try_extend_from_slice(&span[run..p])?;
            return Ok(());
        }
        if c != b'\\' {
            p += 1;
            continue;
        }
        out.try_extend_from_slice(&span[run..p])?;
        let Some(&escaped) = span.get(p + 1) else { return Ok(()) };
        p += 2;
        match escaped {
            b'"' | b'\\' | b'/' => out.try_push(escaped)?,
            b'b' => out.try_push(8)?,
            b'f' => out.try_push(12)?,
            b'n' => out.try_push(b'\n')?,
            b'r' => out.try_push(b'\r')?,
            b't' => out.try_push(b'\t')?,
            b'u' => {
                let Some(cp) = hex4(span, p) else { return Ok(()) };
                p += 4;
                if (0xd800..0xdc00).contains(&cp) {
                    let paired = if span.get(p) == Some(&b'\\') && span.get(p + 1) == Some(&b'u') {
                        hex4(span, p + 2).filter(|low| (0xdc00..0xe000).contains(low))
                    } else {
                        None
                    };
                    match paired {
                        Some(low) => {
                            push_codepoint(out, 0x10000 + ((cp - 0xd800) << 10) + (low - 0xdc00))?;
                            p += 6;
                        }
                        None => push_codepoint(out, 0xfffd)?,
                    }
                } else if (0xdc00..0xe000).contains(&cp) {
                    push_codepoint(out, 0xfffd)?;
                } else {
                    push_codepoint(out, cp)?;
                }
            }
            _ => out.try_push(escaped)?,
        }
        run = p;
    }
    Ok(())
}

fn push_number(token: &[u8], out: &mut KBytes, budget: &Budget) -> Result<(), Fail> {
    let value = crate::num::parse_f64_strict(token).unwrap_or(0.0);
    let text = crate::num::f64_to_js_text(value, budget)?;
    out.try_extend_from_slice(text.as_bytes())?;
    Ok(())
}

/// Appends one validated entry by JavaScript `String()` rules; inside an array
/// join (`join`), `null` renders empty.
fn render_entry(span: &[u8], out: &mut KBytes, budget: &Budget, join: bool) -> Result<(), Fail> {
    match span.first() {
        Some(b'"') => decode_string(span, out),
        Some(b't') => out.try_extend_from_slice(b"true").map_err(Fail::from),
        Some(b'f') => out.try_extend_from_slice(b"false").map_err(Fail::from),
        Some(b'n') => {
            if join {
                Ok(())
            } else {
                out.try_extend_from_slice(b"null").map_err(Fail::from)
            }
        }
        Some(b'-') | Some(b'0'..=b'9') => push_number(span, out, budget),
        Some(b'{') => out.try_extend_from_slice(b"[object Object]").map_err(Fail::from),
        Some(b'[') => {
            let mut p = skip_ws(span, 1);
            let mut first = true;
            if span.get(p) == Some(&b']') {
                return Ok(());
            }
            loop {
                let Some(end) = scan_value(span, p, 0) else { return Ok(()) };
                if first {
                    first = false;
                } else {
                    out.try_push(b',')?;
                }
                render_entry(&span[p..end], out, budget, true)?;
                p = skip_ws(span, end);
                if span.get(p) == Some(&b',') {
                    p = skip_ws(span, p + 1);
                } else {
                    return Ok(());
                }
            }
        }
        _ => Ok(()),
    }
}

/// Calls `visit(index, start, end)` per array entry of the top-level JSON array
/// in `raw`; `Ok(None)` when the text is not exactly one valid JSON array.
fn array_pass<F: FnMut(usize, usize, usize) -> Result<(), Fail>>(
    raw: &[u8],
    visit: &mut F,
) -> Result<Option<usize>, Fail> {
    let mut p = skip_ws(raw, 0);
    if raw.get(p) != Some(&b'[') {
        return Ok(None);
    }
    p = skip_ws(raw, p + 1);
    if raw.get(p) == Some(&b']') {
        return Ok(if skip_ws(raw, p + 1) == raw.len() { Some(0) } else { None });
    }
    let mut index = 0usize;
    loop {
        let start = p;
        let Some(end) = scan_value(raw, start, 0) else { return Ok(None) };
        visit(index, start, end)?;
        index += 1;
        p = skip_ws(raw, end);
        match raw.get(p) {
            Some(b',') => p = skip_ws(raw, p + 1),
            Some(b']') => {
                return Ok(if skip_ws(raw, p + 1) == raw.len() { Some(index) } else { None });
            }
            _ => return Ok(None),
        }
    }
}

/// The `<n>` count form: a first argument of ASCII digits only.
fn digit_count(arg: Option<&[u8]>) -> Option<usize> {
    let bytes = arg?;
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut value: usize = 0;
    for &digit in bytes {
        value = value.saturating_mul(10).saturating_add((digit - b'0') as usize);
    }
    Some(value)
}

impl Fiber {
    fn write_history_line(&mut self, index: usize, entry: &[u8]) -> Result<(), Fail> {
        let mut line = Diagnostic::new();
        let mut digits = 1usize;
        let mut rest = index;
        while rest >= 10 {
            rest /= 10;
            digits += 1;
        }
        for _ in digits..5 {
            line.push(b" ");
        }
        line.push_u64(index as u64);
        self.write_out(Chan::Stdout, line.bytes())?;
        self.write_out(Chan::Stdout, b"  ")?;
        self.write_out(Chan::Stdout, entry)?;
        self.write_out(Chan::Stdout, b"\n")
    }

    #[inline(never)]
    fn list_history_array(&mut self, raw: &[u8], keep_arg: Option<usize>) -> Result<(), Fail> {
        let total = match array_pass(raw, &mut |_, _, _| Ok(()))? {
            Some(count) => count,
            None => return Ok(()),
        };
        let skip = total.saturating_sub(keep_arg.unwrap_or(total));
        let mut buf = KBytes::new_in(&self.scratch);
        array_pass(raw, &mut |index, s, e| {
            if index >= skip {
                buf.clear();
                render_entry(&raw[s..e], &mut buf, &self.scratch, false)?;
                self.write_history_line(index + 1, &buf)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    #[inline(never)]
    fn list_history_string(
        &mut self,
        raw: &[u8],
        start: usize,
        keep_arg: Option<usize>,
    ) -> Result<(), Fail> {
        let Some(end) = scan_string(raw, start) else { return Ok(()) };
        if skip_ws(raw, end) != raw.len() {
            return Ok(());
        }
        let mut decoded = KBytes::new_in(&self.scratch);
        decode_string(&raw[start..end], &mut decoded)?;
        let mut total = 0usize;
        let mut q = 0usize;
        while q < decoded.len() {
            let (_, len) = crate::num::next_utf8_recovery(&decoded[q..]);
            total += 1;
            q += len.max(1);
        }
        let skip = total.saturating_sub(keep_arg.unwrap_or(total));
        let mut index = 0usize;
        let mut p = 0usize;
        while p < decoded.len() {
            let (_, len) = crate::num::next_utf8_recovery(&decoded[p..]);
            let len = len.max(1);
            if index >= skip {
                let entry = bytes_in(&decoded[p..p + len], &self.scratch)?;
                self.write_history_line(index + 1, &entry)?;
            }
            index += 1;
            p += len;
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn exec_history_builtin(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        self.last_exit = 0;
        if args.first().is_some_and(|a| a.as_slice() == b"-c") {
            let exported = self.env.get(b"BASH_HISTORY").is_some_and(|e| e.exported);
            self.env.set(b"BASH_HISTORY", b"[]", exported)?;
            return Ok(());
        }
        let Some(raw_entry) = self.env.get(b"BASH_HISTORY") else { return Ok(()) };
        let raw = bytes_in(&raw_entry.value, &self.scratch)?;
        self.charge_work(1 + raw.len() as u64 / BYTE_CHUNK as u64)?;
        let keep_arg = digit_count(args.first().map(KBytes::as_slice));
        let start = skip_ws(&raw, 0);
        match raw.get(start) {
            Some(b'[') => self.list_history_array(&raw, keep_arg)?,
            Some(b'"') => self.list_history_string(&raw, start, keep_arg)?,
            Some(b'n') => {
                let valid_null = scan_literal(&raw, start, b"null")
                    .is_some_and(|end| skip_ws(&raw, end) == raw.len());
                if valid_null {
                    self.write_out(
                        Chan::Stderr,
                        b"history: Cannot read properties of null (reading 'length')\n",
                    )?;
                    self.last_exit = 1;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
