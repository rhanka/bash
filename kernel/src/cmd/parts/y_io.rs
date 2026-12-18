//! L15b-1 S6. The command frame owns one input and publishes staged results only on success.
use super::y_format::{Doc, Options};
use crate::cmd::jq_core::{json, JsonMode, Meter, Next, QueryFail, Reader, Style, Value, Writer};
use crate::cmd::{support, CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits::I_INPUT_BYTES;
use crate::mem::{Budget, KBytes, KChunks};

fn file_error(ctx: &mut CmdCtx<'_>, path: &[u8], code: Code) -> Result<CmdPoll, QueryFail> {
    if code == Code::NoSpace { return Err(QueryFail::Fail(support::fs_err::fail_of(code))); }
    let reason = support::fs_err::reason(code).as_bytes();
    support::write_stderr_parts(ctx, &[b"yq: ", path, b": ", reason, b"\n"]).map_err(QueryFail::Fail)?;
    Ok(CmdPoll::Done(2))
}

// Copy one quantum. The destination length is also the resume offset.
fn copy_step(src: &KChunks, dst: &mut KBytes, meter: &mut Meter) -> Result<(), QueryFail> {
    let pos = dst.len() as u64;
    let want = src.len().saturating_sub(pos).min(BYTE_CHUNK as u64);
    meter.charge(want)?;
    let mut buf = [0; BYTE_CHUNK];
    let n = src.read_at(pos, &mut buf);
    if n == 0 { return Err(QueryFail::Fail(Fail::Input)); }
    dst.try_extend_from_slice(buf.get(..n).ok_or(QueryFail::Fail(Fail::Input))?)?;
    Ok(())
}

// ECMAScript trim includes BOM but excludes NEXT LINE.
fn whitespace(cp: u32) -> bool {
    cp == 0xfeff || (cp != 0x85 && char::from_u32(cp).is_some_and(char::is_whitespace))
}

pub(crate) struct Input {
    read: Option<VfsAccess>,
    chunks: Option<KChunks>,
    bytes: KBytes,
    start: usize,
    cursor: usize,
    first: usize,
}

impl Input {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self { read: None, chunks: None, bytes: KBytes::new_in(budget), start: 0, cursor: 0, first: usize::MAX }
    }

    /// After poll returns None, None here means supply Value::Null directly.
    pub(crate) fn document(&self) -> Option<&[u8]> {
        if self.first >= self.bytes.len() { None } else { self.bytes.get(self.start..) }
    }

    /// Keep four bytes of lookahead for a split LF, three dashes and a final LF.
    fn scan(&mut self, eof: bool, front: bool) -> bool {
        let src = self.bytes.as_slice();
        while let Some(rest) = src.get(self.cursor..).filter(|s| !s.is_empty()) {
            if !eof && rest.len() < 5 { break; }
            if front && self.start != 0 && (rest == b"\n---" || rest.starts_with(b"\n---\n")) {
                self.bytes.truncate(self.cursor);
                return true;
            }
            if self.first == usize::MAX {
                let (cp, len) = crate::num::next_utf8_recovery(rest);
                if whitespace(cp) {
                    self.cursor += len;
                    continue;
                }
                if front && self.start == 0 && rest.starts_with(b"---") {
                    self.cursor += 3;
                    self.start = self.cursor;
                    continue;
                }
                self.first = self.cursor;
            }
            if !front || self.start == 0 { break; }
            self.cursor += 1;
        }
        false
    }

    /// Forward host requests and yields unchanged. Done carries a reported command error.
    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>,
        opt: &Options<'_>, meter: &mut Meter) -> Result<Option<CmdPoll>, QueryFail> {
        if opt.flags.null_input { return Ok(None); }
        let max = ctx.limits().vals.get(I_INPUT_BYTES).copied().unwrap_or(0);
        let limit = |ctx: &CmdCtx<'_>| QueryFail::Fail(support::limit(ctx, "yq",
            "aggregate input size", max, true, "maxInputBytes"));
        if self.chunks.is_none() {
            let path = opt.file.unwrap_or_default();
            self.chunks = Some(if opt.read_stdin {
                if ctx.stdin().len() > max { return Err(limit(ctx)); }
                let empty = KChunks::new_in(ctx.live_budget());
                core::mem::replace(ctx.stdin(), empty)
            } else {
                let access = match self.read.as_mut() {
                    Some(a) => a,
                    None => {
                        if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
                        meter.charge(path.len() as u64)?;
                        self.read.insert(VfsAccess::read_all_metered(ctx, path, max)?)
                    }
                };
                match access.poll(ctx, outcome).map_err(QueryFail::Fail)? {
                    VfsPoll::Pending(p) => return Ok(Some(p)),
                    VfsPoll::Ready(Ok(VfsReply::Bytes(data))) => data,
                    VfsPoll::Ready(Err(Code::TooLarge)) => return Err(limit(ctx)),
                    VfsPoll::Ready(Err(c)) => return file_error(ctx, path, c).map(Some),
                    _ => return file_error(ctx, path, Code::Io).map(Some),
                }
            });
            self.read = None;
        }
        let front = opt.flags.front_matter;
        while let Some(chunks) = self.chunks.as_ref() {
            let from = self.bytes.len();
            let len = chunks.len();
            if from as u64 == len { break; }
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            copy_step(chunks, &mut self.bytes, meter)?;
            meter.charge((self.bytes.len() - from) as u64)?;
            if self.scan(self.bytes.len() as u64 == len, front) {
                self.chunks = None;
                return Ok(None);
            }
        }
        self.chunks = None;
        if front {
            return support::usage_error(ctx, "yq", b"no front-matter found", 1)
                .map(Some).map_err(QueryFail::Fail);
        }
        Ok(None)
    }
}

#[derive(Default)]
pub(crate) struct Output {
    written: u64,
    edit: Option<VfsAccess>,
}

impl Output {
    /// Call only after all results and terminators have been staged successfully.
    /// Keep the VFS operation private until its entire replacement payload is ready.
    pub(crate) fn poll(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>,
        opt: &Options<'_>, meter: &mut Meter, staged: &KChunks) -> Result<CmdPoll, QueryFail> {
        meter.output(staged.len())?;
        if !opt.flags.inplace {
            if self.written == 0 {
                support::check_out_len(ctx, "yq", staged.len()).map_err(QueryFail::Fail)?;
            }
            return support::flush_chunks(ctx, staged, &mut self.written).map_err(QueryFail::Fail);
        }
        // The scanner has already rejected -i with stdin.
        let path = opt.file.ok_or(QueryFail::Fail(Fail::Input))?;
        let edit = match self.edit.as_mut() {
            Some(a) => a,
            None => {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                meter.charge(path.len() as u64)?;
                self.edit.insert(VfsAccess::write_all(ctx, path, b"", false, false, None, None)?)
            }
        };
        while (edit.data.len() as u64) < staged.len() {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            copy_step(staged, &mut edit.data, meter)?;
        }
        if outcome.is_none() && ctx.should_yield() { return Ok(CmdPoll::Yield); }
        match edit.poll(ctx, outcome).map_err(QueryFail::Fail)? {
            VfsPoll::Pending(p) => Ok(p),
            VfsPoll::Ready(Ok(_)) => Ok(CmdPoll::Done(0)),
            VfsPoll::Ready(Err(c)) => file_error(ctx, path, c),
        }
    }
}

/// Prepay the single-root reader's source copy and scan at fuel checkpoints.
/// The shared decoder consumes one complete root per next call.
#[derive(Default)]
pub(crate) struct JsonReader {
    pos: usize,
    start: usize,
    end: usize,
    escaped: bool,
    quoted: bool,
    control: bool,
    diagnostic: Option<Diagnostic>,
}

// Only syntax errors and raw controls need the JSON location scan.
fn json_item(next: Result<Next<Value>, QueryFail>, control: bool) -> Result<Option<Value>, QueryFail> {
    match next {
        Ok(Next::Item(value)) if !control => Ok(Some(value)),
        Ok(Next::End) => Ok(Some(Value::Null)),
        Err(QueryFail::Parse(_)) | Ok(Next::Item(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

impl JsonReader {
    pub(crate) fn poll(&mut self, input: &[u8], doc: &mut Doc<'_>,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<Value>, QueryFail> {
        // The oracle trims the document before JSON.parse. Track both ends and
        // unescaped controls during the existing metered scan, even across yields.
        while self.pos < input.len() {
            if should_yield() { return Ok(None); }
            let stop = self.pos.saturating_add(BYTE_CHUNK).min(input.len());
            doc.meter.charge(((stop - self.pos) * 2) as u64)?;
            while self.pos < stop {
                let Some(rest) = input.get(self.pos..) else { break };
                let (cp, n) = crate::num::next_utf8_recovery(rest);
                if !whitespace(cp) {
                    if self.end == 0 { self.start = self.pos; }
                    self.end = self.pos + n;
                }
                if self.escaped { self.escaped = false; }
                else if cp == u32::from(b'"') { self.quoted = !self.quoted; }
                else if self.quoted {
                    self.escaped = cp == u32::from(b'\\');
                    self.control |= cp < 32;
                }
                self.pos += n;
            }
        }
        let src = input.get(self.start..self.end).unwrap_or_default();
        if self.diagnostic.is_none() {
            if should_yield() { return Ok(None); }
            let mut reader = Reader::new(src, JsonMode::Single, doc.values.budget())?;
            if let Some(value) = json_item(reader.next(doc.values, doc.meter), self.control)? {
                return Ok(Some(value));
            }
            self.diagnostic = Some(Diagnostic { close: KBytes::new_in(doc.values.budget()),
                want: Want::Item, loc: Location::default() });
        }
        let Some(d) = &mut self.diagnostic else { return Ok(None) };
        loop {
            if should_yield() { return Ok(None); }
            doc.meter.charge(BYTE_CHUNK as u64)?;
            let stop = d.loc.at.saturating_add(BYTE_CHUNK);
            while d.loc.at < stop { d.step(src, doc)?; }
        }
    }
}

#[derive(Default)]
struct Location {
    at: usize,
    units: u64,
    line: u64,
    line_start: u64,
}

impl Location {
    fn advance(&mut self, src: &[u8], count: usize) {
        for &b in src.get(self.at..self.at + count).unwrap_or_default() {
            self.units += match b { 0x80..=0xbf => 0, 0xf0..=0xf7 => 2, _ => 1 };
            if matches!(b, b'\r' | b'\n') {
                if b != b'\n' || self.at == 0 || src.get(self.at - 1) != Some(&b'\r') { self.line += 1; }
                self.line_start = self.units;
            }
            self.at += 1;
        }
    }

    fn error(&self, doc: &Doc<'_>, message: &[u8]) -> QueryFail {
        let column = self.units - self.line_start + 1;
        json::message_at(doc.values.budget(), message, (self.units, self.line + 1, column))
    }
}

// Reader's stream scanner can reject the entire candidate before parsing
// any members. On failure only, locate the first broken token or separator.
// Keep just the expected closers, without rebuilding values or charging them twice.
#[derive(Clone, Copy, PartialEq)]
enum Want { FirstKey, Key, Colon, FirstItem, Item, After, String(bool), Integer, Fraction, Exponent }

struct Diagnostic {
    close: KBytes,
    want: Want,
    loc: Location,
}

impl Diagnostic {
    fn step(&mut self, src: &[u8], doc: &Doc<'_>) -> Result<(), QueryFail> {
        use Want::*;
        let loc = &mut self.loc;
        let rest = src.get(loc.at..).unwrap_or_default();
        let byte = rest.first().copied();
        let eof = || json::message(doc.values.budget(), &[b"Unexpected end of JSON input"]);
        if let String(key) = self.want {
            match byte {
                None => return Err(loc.error(doc, b"Unterminated string")),
                Some(0..=31) => return Err(loc.error(doc, b"Bad control character in string literal")),
                Some(b'"') => self.want = if key { Colon } else { After },
                Some(b'\\') => {
                    loc.advance(src, 1);
                    match rest.get(1) {
                        Some(b'u') => {
                            for i in 2..6 {
                                loc.advance(src, 1);
                                if !rest.get(i).is_some_and(u8::is_ascii_hexdigit) {
                                    return Err(loc.error(doc, b"Bad Unicode escape"));
                                }
                            }
                        }
                        Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => {}
                        None => return Err(eof()),
                        _ => return Err(loc.error(doc, b"Bad escaped character")),
                    }
                }
                _ => {}
            }
            loc.advance(src, 1);
            return Ok(());
        }
        if matches!(self.want, Integer | Fraction | Exponent) {
            match byte {
                Some(b'0'..=b'9') => { loc.advance(src, 1); return Ok(()); }
                Some(b'.') if self.want == Integer => {
                    loc.advance(src, 1);
                    if !rest.get(1).is_some_and(u8::is_ascii_digit) {
                        return Err(loc.error(doc, b"Unterminated fractional number"));
                    }
                    self.want = Fraction;
                    return Ok(());
                }
                Some(b'e' | b'E') if self.want != Exponent => {
                    let n = if matches!(rest.get(1), Some(b'+' | b'-')) { 2 } else { 1 };
                    loc.advance(src, n);
                    if !rest.get(n).is_some_and(u8::is_ascii_digit) {
                        return Err(loc.error(doc, b"Exponent part is missing a number"));
                    }
                    self.want = Exponent;
                    return Ok(());
                }
                _ => self.want = After,
            }
        }
        if matches!(byte, Some(b' ' | b'\n' | b'\t' | b'\r')) { loc.advance(src, 1); return Ok(()); }
        let closer = self.close.last().copied();
        match self.want {
            FirstKey if byte == Some(b'}') => { self.close.pop(); self.want = After; }
            FirstItem if byte == Some(b']') => { self.close.pop(); self.want = After; }
            FirstKey | Key if byte == Some(b'"') => self.want = String(true),
            FirstKey => return Err(loc.error(doc, b"Expected property name or '}'")),
            Key => return Err(loc.error(doc, b"Expected double-quoted property name")),
            Colon if byte == Some(b':') => self.want = Item,
            Colon => return Err(loc.error(doc, b"Expected ':' after property name")),
            After if closer.is_none() => return Err(loc.error(doc, b"Unexpected non-whitespace character after JSON")),
            After if byte == closer => { self.close.pop(); }
            After if byte == Some(b',') => self.want = if closer == Some(b'}') { Key } else { Item },
            After if closer == Some(b'}') => return Err(loc.error(doc, b"Expected ',' or '}' after property value")),
            After => return Err(loc.error(doc, b"Expected ',' or ']' after array element")),
            _ => match byte {
                Some(b'[' | b'{') => {
                    doc.meter.depth(self.close.len() as u64 + 1)?;
                    let object = byte == Some(b'{');
                    self.close.try_push(if object { b'}' } else { b']' })?;
                    self.want = if object { FirstKey } else { FirstItem };
                }
                Some(b'"') => self.want = String(false),
                Some(b'-' | b'0'..=b'9') => {
                    if byte == Some(b'-') { loc.advance(src, 1); }
                    match src.get(loc.at) {
                        Some(b'0') if src.get(loc.at + 1).is_some_and(u8::is_ascii_digit) => {
                            loc.advance(src, 1);
                            return Err(loc.error(doc, b"Unexpected number"));
                        }
                        Some(b'0'..=b'9') => self.want = Integer,
                        _ => return Err(loc.error(doc, b"No number after minus sign")),
                    }
                }
                Some(b't' | b'f' | b'n') => {
                    let word: &[u8] = match byte { Some(b't') => b"true", Some(b'f') => b"false", _ => b"null" };
                    for &b in word {
                        match src.get(loc.at) {
                            Some(&found) if found == b => loc.advance(src, 1),
                            Some(b'0'..=b'9' | b'-') => return Err(loc.error(doc, b"Unexpected number")),
                            Some(b'"') => return Err(loc.error(doc, b"Unexpected string")),
                            None => return Err(eof()),
                            _ => return Err(invalid_token(src, loc.at, doc)),
                        }
                    }
                    self.want = After;
                    return Ok(());
                }
                None => return Err(eof()),
                _ => return Err(invalid_token(src, loc.at, doc)),
            }
        }
        loc.advance(src, 1);
        Ok(())
    }
}

// V8 quotes short inputs whole. Long inputs show ten UTF-16 units on either
// side of the failure. A cut through an astral scalar leaves one surrogate.
fn invalid_token(src: &[u8], at: usize, doc: &Doc<'_>) -> QueryFail {
    let budget = doc.values.budget();
    let suffix = b" is not valid JSON";
    if matches!(src, b"NaN" | b"Infinity" | b"undefined" | b"[object Object]") {
        return json::message(budget, &[b"\"", src, b"\"", suffix]);
    }
    let (cp, n) = crate::cmd::jq_core::value::scalar(src, at);
    let unit;
    let token = if cp >= 0x10000 {
        unit = json::surrogate(0xd800 + ((cp - 0x10000) >> 10));
        unit.as_slice()
    } else { src.get(at..at + n).unwrap_or_default() };
    if src.len() <= 60 && support::utf8::utf16_len(src) <= 20 {
        return json::message(budget, &[b"Unexpected token '", token, b"', ", b"\"", src, b"\"", suffix]);
    }
    let (mut start, mut left, mut low) = (at, 10, None);
    while start > 0 && left > 0 {
        let end = start;
        start -= 1;
        while start > 0 && end - start < 4 && matches!(src.get(start), Some(0x80..=0xbf)) { start -= 1; }
        if end - start == 4 && left == 1 {
            let (cp, _) = crate::cmd::jq_core::value::scalar(src, start);
            low = Some(0xdc00 + (cp & 1023));
            start = end;
        }
        left -= if end - start == 4 { 2 } else { 1 };
    }
    let mut end = at;
    let mut right = 10;
    let mut high = None;
    while right > 0 && end < src.len() {
        let (cp, n) = crate::cmd::jq_core::value::scalar(src, end);
        if n == 4 && right == 1 {
            high = Some(0xd800 + (cp.saturating_sub(0x10000) >> 10));
            break;
        }
        end += n;
        right -= if n == 4 { 2 } else { 1 };
    }
    json::message(budget, &[
        b"Unexpected token '", token, b"', ", if left == 0 { b"..." } else { b"" }, b"\"",
        low.map(json::surrogate).as_slice().as_flattened(),
        src.get(start..end).unwrap_or_default(),
        high.map(json::surrogate).as_slice().as_flattened(),
        b"\"", if end < src.len() { b"..." } else { b"" }, suffix,
    ])
}

pub(crate) fn read(input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> {
    let mut reader = JsonReader::default();
    loop {
        if let Some(value) = reader.poll(input, doc, || false)? { return Ok(value); }
    }
}

/// Reuse jq's normal writer directly. For custom indent widths, insert whitespace
/// into compact pieces so even -I 0 cannot hit a cap on discarded padding.
pub(crate) struct JsonWriter {
    writer: Writer,
    custom: bool,
    piece: KChunks,
    pos: u64,
    done: bool,
    quoted: bool,
    escaped: bool,
    last: u8,
    padded: bool,
    depth: usize,
    spaces: usize,
}

impl JsonWriter {
    pub(crate) fn new(root: Value, doc: &Doc<'_>) -> Self {
        let flags = doc.options.flags;
        let custom = !flags.compact && doc.options.indent != 2
            && matches!(root, Value::Array(_) | Value::Object(_));
        let style = Style { compact: flags.compact || custom, raw: flags.raw,
            join: flags.join, ..Style::default() };
        let b = doc.values.budget();
        Self { writer: Writer::new(style, b), custom, piece: KChunks::new_in(b),
            pos: 0, done: false, quoted: false, escaped: false, last: 0, padded: false, depth: 0, spaces: 0 }
    }

    pub(crate) fn poll(&mut self, root: Value, doc: &mut Doc<'_>, out: &mut KChunks,
        mut should_yield: impl FnMut() -> bool) -> Result<bool, QueryFail> {
        use crate::cmd::jq_core::emit::put;
        while !should_yield() {
            if !self.custom {
                if let Next::End = self.writer.poll(root, doc.values, doc.meter, out)? { return Ok(true); }
                continue;
            }
            if self.spaces != 0 {
                let n = self.spaces.min(BYTE_CHUNK);
                put(out, doc.meter, [b' '; BYTE_CHUNK].get(..n).unwrap_or_default())?;
                self.spaces -= n;
                continue;
            }
            if self.pos == self.piece.len() {
                if self.done { return Ok(true); }
                self.pos = 0;
                self.piece.clear();
                self.done = matches!(self.writer.poll(root, doc.values, doc.meter, &mut self.piece)?, Next::End);
                continue;
            }
            doc.meter.charge(BYTE_CHUNK as u64)?;
            let mut buf = [0; BYTE_CHUNK];
            let len = self.piece.read_at(self.pos, &mut buf);
            let bytes = buf.get(..len).unwrap_or_default();
            let mut start = 0;
            for (i, &b) in bytes.iter().enumerate() {
                if !self.quoted {
                    let close = matches!(b, b'}' | b']');
                    let open = matches!(self.last, b'{' | b'[');
                    let newline = !self.padded && (self.last == b',' || close != open);
                    if newline || self.last == b':' {
                        put(out, doc.meter, bytes.get(start..i).unwrap_or_default())?;
                        put(out, doc.meter, if newline { b"\n" } else { b" " })?;
                        start = i;
                        if newline {
                            let depth = self.depth.saturating_sub(usize::from(close));
                            self.spaces = depth.saturating_mul(doc.options.indent as usize);
                            self.padded = true;
                            self.pos += i as u64;
                            break;
                        }
                    }
                    self.padded = false;
                    if close { self.depth = self.depth.saturating_sub(1); }
                    if matches!(b, b'{' | b'[') { self.depth += 1; }
                }
                if !self.escaped && b == b'"' { self.quoted = !self.quoted; }
                self.escaped = !self.escaped && b == b'\\';
                self.last = b;
                if i + 1 == len {
                    put(out, doc.meter, bytes.get(start..).unwrap_or_default())?;
                    self.pos += len as u64;
                }
            }
        }
        Ok(false)
    }
}

pub(crate) fn write(root: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    JsonWriter::new(root, doc).poll(root, doc, out, || false).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::y_format::{Csv, Format, Scan, Scanner};
    use crate::cmd::diff::input::tests::{chk, fiber_with, TRes};
    use crate::cmd::jq_core::{Caps, Values};
    use crate::limits::Resolved;
    use crate::util::bytes_in;

    fn args(words: &[&[u8]], b: &Budget) -> Result<Vec<KBytes>, String> {
        words.iter().map(|s| bytes_in(s, b).map_err(|_| "argument".into())).collect()
    }

    #[test]
    fn json_single_root_and_flags() -> TRes {
        let f = fiber_with(0, &[], |_| Ok(()))?;
        let b = f.live_budget();
        let limits = Resolved::of_profile(1);
        let mut meter = Meter::new(Caps::of_limits(&limits), b);
        let mut values = Values::new_in(b);
        let mut csv = Csv::new(&limits);
        let argv = args(&[b"-p", b"json", b"-o", b"json", b"-c", b"."], b)?;
        let Ok(Scan::Ready(mut opt)) = Scanner::default().poll(&argv, &mut meter, || false)
            else { return Err("JSON options".into()) };
        chk(opt.input == Format::Json && opt.output == Format::Json, "formats")?;
        let mut doc = Doc { options: &opt, values: &mut values, meter: &mut meter, csv: &mut csv };
        let decode: super::super::y_format::Read = read;
        let encode: super::super::y_format::Write = write;
        for (src, expected) in [(br#"{"n":3}"#.as_slice(), "{\"n\":3}\n"),
            (b"[1,2]", "[1,2]\n"), (b" ", "null\n"), (b"\"\xff\"", "\"ÿ\"\n")] {
            let root = decode(src, &mut doc).map_err(|_| "decode")?;
            let mut out = KChunks::new_in(b);
            encode(root, &mut doc, &mut out).map_err(|_| "encode")?;
            chk(out.chunks().flatten().eq(expected.as_bytes()), "compact JSON")?;
        }
        for (src, detail) in [(b"bad".as_slice(), "Unexpected token 'b', \"bad\" is not valid JSON"),
            (b"\"\x01\"", "Bad control character in string literal in JSON at position 1 (line 1 column 2)"),
            (b"[\"a\nb\"]", "Bad control character in string literal in JSON at position 3 (line 1 column 4)"),
            (b" 1\rx ", "Unexpected non-whitespace character after JSON at position 2 (line 2 column 1)"),
            (b"{", "Expected property name or '}' in JSON at position 1 (line 1 column 2)"),
            (b"{a:1}", "Expected property name or '}' in JSON at position 1 (line 1 column 2)"),
            (b"{'a':1}", "Expected property name or '}' in JSON at position 1 (line 1 column 2)"),
            (b"{\"a\":1,}", "Expected double-quoted property name in JSON at position 7 (line 1 column 8)"),
            (b"[1,2", "Expected ',' or ']' after array element in JSON at position 4 (line 1 column 5)"),
            (b"[[[[", "Unexpected end of JSON input"),
            (b"tru", "Unexpected end of JSON input"),
            (b"nul", "Unexpected end of JSON input"),
            (b"[}", "Unexpected token '}', \"[}\" is not valid JSON"),
            (b"[1111111111111111111111111111, bad]", "Unexpected token 'b', ...\"11111111, bad]\" is not valid JSON"),
            (b"[1,2,3,4,5,6,7,8,9,10,bad]", "Unexpected token 'b', ...\",7,8,9,10,bad]\" is not valid JSON"),
            ("1\u{2028}x".as_bytes(), "Unexpected non-whitespace character after JSON at position 1 (line 1 column 2)"),
            (b"NaN", "\"NaN\" is not valid JSON"),
            (b"aaaaaaaaaaaaaaaaaaaaa", "Unexpected token 'a', \"aaaaaaaaaa\"... is not valid JSON"),
            ("ééééééééééééééééééééééé".as_bytes(), "Unexpected token 'é', \"éééééééééé\"... is not valid JSON"),
            (b"{\"a\":1}\n{\"a\":2}", "Unexpected non-whitespace character after JSON at position 8 (line 2 column 1)")] {
            let Err(QueryFail::Parse(msg)) = read(src, &mut doc) else { return Err("invalid JSON".into()) };
            if msg.as_slice() != detail.as_bytes() { return Err(String::from_utf8_lossy(&msg).into_owned()); }
        }
        // UTF-16 diagnostic boundaries can split either end of an astral scalar.
        for (src, detail) in [
            ("😀", b"Unexpected token '\xed\xa0\xbd', \"\xf0\x9f\x98\x80\" is not valid JSON".as_slice()),
            ("x12345678😀abcdefghij", b"Unexpected token 'x', \"x12345678\xed\xa0\xbd\"... is not valid JSON"),
            ("[\"😀1234567\",xabcdefghij]", b"Unexpected token 'x', ...\"\xed\xb8\x801234567\",xabcdefghi\"... is not valid JSON"),
        ] {
            let Err(QueryFail::Parse(msg)) = read(src.as_bytes(), &mut doc) else { return Err("invalid token".into()) };
            chk(msg.as_slice() == detail, "split surrogate")?;
        }
        let Value::Object(id) = read(br#"{"x":"ok"}"#, &mut doc).map_err(|_| "object")?
            else { return Err("object root".into()) };
        let key = values.try_text(b"x", 1).map_err(|_| "key")?;
        let x = values.object_get(id, key).ok_or("field")?;
        opt.flags.raw = true;
        let mut out = KChunks::new_in(b);
        for join in [false, true] {
            opt.flags.join = join;
            let mut doc = Doc { options: &opt, values: &mut values, meter: &mut meter, csv: &mut csv };
            write(x, &mut doc, &mut out).map_err(|_| "raw")?;
        }
        chk(out.chunks().flatten().eq(b"ok\nok"), "raw and joined string")?;
        let argv = args(&[b"--input-format=json", b"--output-format=yaml", b"."], b)?;
        let Ok(Scan::Ready(opt)) = Scanner::default().poll(&argv, &mut meter, || false)
            else { return Err("long options".into()) };
        let mut doc = Doc { options: &opt, values: &mut values, meter: &mut meter, csv: &mut csv };
        let Ok(Value::Array(id)) = read(b"[1,2]", &mut doc) else { return Err("array".into()) };
        chk(opt.output == Format::Yaml && values.array(id) == [Value::Num(1.), Value::Num(2.)], "YAML handoff")?;
        let words = b"-p -o -i -r -c -e -s -n -j -f -P -I --front-matter --compact --inplace --help";
        let argv = args(&words.split(|&b| b == b' ').collect::<Vec<_>>(), b)?;
        chk(matches!(Scanner::default().poll(&argv, &mut meter, || false), Ok(Scan::Help)), "help wins")
    }

    #[test]
    fn json_controls_across_yields() -> TRes {
        let f = fiber_with(0, &[], |_| Ok(()))?;
        let b = f.live_budget();
        let limits = Resolved::of_profile(1);
        let mut meter = Meter::new(Caps::of_limits(&limits), b);
        let mut values = Values::new_in(b);
        let mut csv = Csv::new(&limits);
        let Ok(Scan::Ready(opt)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("options".into()) };
        let mut doc = Doc { options: &opt, values: &mut values, meter: &mut meter, csv: &mut csv };
        // Split an escaped quote between chunks, then encounter a raw control in the key.
        let mut prefix = b"{\"".to_vec();
        prefix.resize(BYTE_CHUNK - 1, b'x');
        prefix.extend_from_slice(b"\\\"");
        for c in 0..32 {
            let src = [prefix.as_slice(), &[c], b"\":1}"].concat();
            let mut reader = JsonReader::default();
            let mut rejected = false;
            for _ in 0..8 {
                let mut spent = false;
                match reader.poll(&src, &mut doc, || core::mem::replace(&mut spent, true)) {
                    Ok(None) => continue,
                    Err(QueryFail::Parse(msg)) => rejected = msg.starts_with(b"Bad control character in string literal"),
                    _ => return Err("raw control".into()),
                }
                break;
            }
            chk(rejected, "control diagnostic")?;
        }
        chk(matches!(read(br#"["\n","\u0001"]"#, &mut doc), Ok(Value::Array(_))), "escaped controls")
    }

    #[test]
    fn json_resume_and_caps() -> TRes {
        let f = fiber_with(0, &[], |_| Ok(()))?;
        let b = f.live_budget();
        let limits = Resolved::of_profile(1);
        let mut caps = Caps::of_limits(&limits);
        let mut meter = Meter::new(caps, b);
        let mut values = Values::new_in(b);
        let mut csv = Csv::new(&limits);
        let Ok(Scan::Ready(mut opt)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("options".into()) };
        let src = br#"{"n":[1,{},"]:,"]}"#;
        for indent in [0, 2, 32] {
            opt.indent = indent;
            let pad = " ".repeat(indent as usize);
            let expected = "{\n{pad}\"n\": [\n{pad}{pad}1,\n{pad}{pad}{},\n{pad}{pad}\"]:,\"\n{pad}]\n}\n".replace("{pad}", &pad);
            for extra in [0, 1] {
                caps.output = expected.len() as u64 - extra;
                let mut meter = Meter::new(caps, b);
                let mut doc = Doc { options: &opt, values: &mut values, meter: &mut meter, csv: &mut csv };
                let mut reader = JsonReader::default();
                let mut spent = false;
                let first = reader.poll(src, &mut doc, || core::mem::replace(&mut spent, true));
                chk(matches!(first, Ok(None)), "reader checkpoint")?;
                let Ok(Some(root)) = reader.poll(src, &mut doc, || false) else { return Err("resume".into()) };
                let mut out = KChunks::new_in(b);
                let mut writer = JsonWriter::new(root, &doc);
                let mut complete = false;
                for _ in 0..100 {
                    let mut spent = false;
                    match writer.poll(root, &mut doc, &mut out, || core::mem::replace(&mut spent, true)) {
                        Ok(false) => continue,
                        Ok(true) => chk(extra == 0 && out.chunks().flatten().eq(expected.as_bytes()), "indent")?,
                        Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxOutputSize", .. })) if extra == 1 => {}
                        _ => return Err("output cap".into()),
                    }
                    complete = true;
                    break;
                }
                chk(complete && out.len() <= caps.output, "bounded resume")?;
            }
        }
        Ok(())
    }

    use crate::cmd::diff::input::tests::{run_frame, wf};
    use crate::cmd::CmdFrame;
    use crate::fiber::Fiber;
    use crate::fs::{Ok_, Op};

    // Y7 supplies transformed results. Exercise the staging boundary with their exact bytes.
    struct Probe {
        args: Vec<KBytes>,
        scan: Scanner,
        input: Option<Input>,
        expected: Option<Vec<u8>>,
        output: Output,
        staged: KChunks,
        meter: Meter,
    }

    impl Probe {
        fn new(f: &Fiber, words: &[&[u8]], expected: Option<&[u8]>, result: &[u8]) -> Result<Self, String> {
            let b = f.live_budget();
            let mut staged = KChunks::new_in(b);
            staged.try_append(result).map_err(|_| "stage")?;
            Ok(Self { args: args(words, b)?, scan: Scanner::default(), input: Some(Input::new(b)),
                expected: expected.map(<[u8]>::to_vec), output: Output::default(), staged,
                meter: Meter::new(Caps::of_limits(&f.shell.lim), b) })
        }

        fn poll(&mut self, ctx: &mut CmdCtx<'_>, mut reply: Option<Outcome<'_>>) -> Result<CmdPoll, QueryFail> {
            let opt = match self.scan.poll(&self.args, &mut self.meter, || ctx.should_yield())? {
                Scan::Ready(opt) => opt,
                Scan::Error(code, parts) => {
                    support::write_stderr_parts(ctx, &parts).map_err(QueryFail::Fail)?;
                    return Ok(CmdPoll::Done(code));
                }
                Scan::Yield => return Ok(CmdPoll::Yield),
                Scan::Help => return Ok(CmdPoll::Done(9)),
            };
            if let Some(input) = &mut self.input {
                if let Some(p) = input.poll(ctx, reply.take(), &opt, &mut self.meter)? { return Ok(p); }
                if input.document() != self.expected.as_deref() { return Ok(CmdPoll::Done(8)); }
                if opt.input == Format::Json {
                    let mut values = Values::new_in(ctx.live_budget());
                    let mut csv = Csv::new(ctx.limits());
                    let mut doc = Doc { options: &opt, values: &mut values, meter: &mut self.meter, csv: &mut csv };
                    let root = read(input.document().unwrap_or_default(), &mut doc)?;
                    let program = crate::cmd::jq_core::parse(opt.filter, doc.values, doc.meter)?;
                    let results = crate::cmd::jq_core::Eval::new(ctx.live_budget())
                        .run(&program, program.root, root, doc.values, doc.meter)?;
                    let write: super::super::y_format::Write = match opt.output {
                        Format::Csv => super::super::y_csv_out::write,
                        Format::Yaml => super::super::y_emit::write,
                        Format::Toml => super::super::y_toml_out::write,
                        _ => return Err(QueryFail::Fail(Fail::Input)),
                    };
                    for &value in results.as_slice() { write(value, &mut doc, &mut self.staged)?; }
                }
                if opt.filter == b".bad[" {
                    crate::cmd::jq_core::parse(opt.filter, &mut Values::new_in(ctx.live_budget()), &mut self.meter)?;
                }
                self.input = None;
            }
            self.output.poll(ctx, reply, &opt, &mut self.meter, &self.staged)
        }
    }

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, reply: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            match self.poll(ctx, reply) {
                Err(QueryFail::Fail(fail)) => Err(fail),
                Err(QueryFail::Parse(detail) | QueryFail::Raise(detail, _)) => {
                    support::write_stderr_parts(ctx, &[b"yq: parse error: ", &detail, b"\n"])?;
                    Ok(CmdPoll::Done(5))
                }
                Ok(p) => Ok(p),
            }
        }
    }

    fn content(f: &Fiber, path: &[u8], expected: &[u8]) -> TRes {
        let Ok(Ok_::Data(data)) = f.shell.root.op(Op::ReadFile { path, offset: 0, len: 65536 })
            else { return Err("file".into()) };
        chk(data.as_slice() == expected, "file contents")
    }

    fn drain(f: &mut Fiber, stderr: bool) -> Vec<u8> {
        let mut data = Vec::new();
        f.drain_output(stderr, 65536, |s| data.extend_from_slice(s));
        data
    }

    #[test]
    fn raised_reader_error_bypasses_json_diagnostics() -> TRes {
        let f = fiber_with(0, &[], |_| Ok(()))?;
        let detail = bytes_in(b"boom", f.live_budget()).map_err(|_| "detail")?;
        let raised = QueryFail::Raise(detail, Value::Bool(false));
        chk(matches!(json_item(Err(raised), true), Err(QueryFail::Raise(msg, Value::Bool(false)))
            if msg.as_slice() == b"boom"), "raised payload and diagnostic")
    }

    #[test]
    fn absent_results_and_raised_diagnostics() -> TRes {
        use super::super::y_emit::tests::{field, steps, text};
        let mut cases = Vec::new();
        {
            let f = fiber_with(0, &[], |_| Ok(()))?;
            let mut v = Values::new_in(f.live_budget());
            let mut m = Meter::new(Caps::of_limits(&f.shell.lim), f.live_budget());
            let inputs = steps(include_bytes!("../../../../test/cases/fix-297b/adapters.case.json"), &mut v, &mut m)?;
            let snaps = steps(include_bytes!("../../../../test/cases/fix-297b/adapters.snap.json"), &mut v, &mut m)?;
            chk(!inputs.is_empty() && inputs.len() == snaps.len(), "steps")?;
            for (input, snap) in inputs.into_iter().zip(snaps) {
                cases.push((text(input, b"script", &mut v)?, text(input, b"stdin", &mut v)?,
                    text(snap, b"stdout", &mut v)?, text(snap, b"stderr", &mut v)?,
                    field(snap, b"exitCode", &mut v)?));
            }
        }
        for (script, stdin, stdout, stderr, code) in cases {
            let line = std::str::from_utf8(&script).map_err(|_| "script")?;
            let (flags, quoted) = line.split_once('\'').ok_or("filter")?;
            let mut words: Vec<_> = flags.split_whitespace().skip(1).map(str::as_bytes).collect();
            words.push(quoted.strip_suffix('\'').ok_or("quote")?.as_bytes());
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            f.stdin.try_append(&stdin).map_err(|_| "stdin")?;
            let frame = Probe::new(&f, &words, Some(&stdin), b"")?;
            let exit = run_frame(&mut f, frame, 1)?.0;
            chk(code == Value::Num(exit as f64) && drain(&mut f, false) == stdout
                && drain(&mut f, true) == stderr, line)?;
        }
        Ok(())
    }

    #[test]
    fn edit_and_parse_failure() -> TRes {
        for (path, src, filter, expected, staged, status) in [
            ("a.yml", "v: 1\n", ".v = 2", "v: 1\n", "v: 2\n", 0),
            ("md", "---\ntitle: hi\n---\nbody\n", ".title = \"new\"", "\ntitle: hi", "title: new\n", 0),
            ("a.yml", "v: 2\n", ".v += 1", "v: 2\n", "{\n  \"v\": 3\n}\n", 0),
            ("bad.json", "{\"x\":\"a\nb\"}", ".", "{\"x\":\"a\nb\"}", "discard", 5),
            ("b.yml", "v: x", ".bad[", "v: x", "discard", 5),
        ] {
            let absolute = [b"/", path.as_bytes()].concat();
            let mut f = fiber_with(0, &[], |v| wf(v, &absolute, src.as_bytes()))?;
            let mut words = vec![b"-i".as_slice()];
            if path == "md" { words.push(b"-f"); }
            if path == "bad.json" { words.extend([b"-p".as_slice(), b"json"]); }
            if staged.starts_with('{') { words.extend([b"-o".as_slice(), b"json"]); }
            words.extend([filter.as_bytes(), path.as_bytes()]);
            let frame = Probe::new(&f, &words, Some(expected.as_bytes()), staged.as_bytes())?;
            chk(run_frame(&mut f, frame, 1)?.0 == status && drain(&mut f, false).is_empty(), "edit status")?;
            content(&f, &absolute, (if status == 0 { staged } else { src }).as_bytes())?;
        }
        Ok(())
    }

    #[test]
    fn front_matter_boundaries() -> TRes {
        for (src, doc) in [
            (" \t \n\u{feff}--- \nx: 1\n---\nbody", Some(" \nx: 1")),
            ("\n\n\t---\t\nx: 1\n---", Some("\t\nx: 1")),
            ("---x\nx: 1\n---\nbody", Some("x\nx: 1")),
            ("--- x\n---", Some(" x")),
            ("---\nx: 1\n---\r\nbody", None),
            ("---\r\nx: 1\r\n---\r\nbody", None),
            ("text\n---\nx: 1\n---", None),
        ] {
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            f.stdin.try_append(src.as_bytes()).map_err(|_| "stdin")?;
            let frame = Probe::new(&f, &[b"-f", b"."], doc.map(str::as_bytes), b"ok")?;
            let exit = run_frame(&mut f, frame, 1)?.0;
            chk(exit == i32::from(doc.is_none()), "front matter")?;
        }
        Ok(())
    }

    #[test]
    fn missing_operands_and_fences() -> TRes {
        for (command, exit, text) in [
            ("-i .", 1, "yq: -i/--inplace requires a file argument\n"),
            (". nope", 2, "yq: nope: No such file or directory\n"),
            ("-f . -", 1, "yq: no front-matter found\n"),
        ] {
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            f.stdin.try_append(b"---\nx: 1\n---trailing\n").map_err(|_| "stdin")?;
            let words: Vec<_> = command.split(' ').map(str::as_bytes).collect();
            let frame = Probe::new(&f, &words, None, b"")?;
            chk(run_frame(&mut f, frame, 1)?.0 == exit && drain(&mut f, true) == text.as_bytes(), "error")?;
        }
        Ok(())
    }

    use crate::fiber::{CancelReason, HostReq, Status, Step};

    fn install(f: &mut Fiber, probe: Probe) -> TRes {
        let frame = crate::mem::KBox::try_new_in(probe, f.live_budget()).map_err(|_| "frame")?;
        f.active = Some(crate::cmd::dyn_frame(frame));
        Ok(())
    }

    #[test]
    fn suspended_read_and_cancelled_publication() -> TRes {
        let mut f = fiber_with(0, &[], |v| v.op(Op::WriteLazy {
            path: b"/doc", mode: 0o644, mtime_ms: None,
        }).map(|_| ()))?;
        let probe = Probe::new(&f, &[b".", b"doc"], Some(b"x"), b"ok\n")?;
        install(&mut f, probe)?;
        let Step::Host { epoch, req: HostReq::LazyFile(_) } = f.run(100)
            else { return Err("expected lazy read".into()) };
        f.body.try_append(b"x").map_err(|_| "lazy body")?;
        let mut step = f.resume(epoch, Outcome::Completed).map_err(|_| "resume")?;
        while matches!(step, Step::OutOfFuel) { step = f.run(10); }
        chk(matches!(step, Step::Done(r) if r.exit == 0) && drain(&mut f, false) == b"ok\n", "lazy result")?;
        drop(f);
        let mut f = fiber_with(0, &[], |v| wf(v, b"/doc", b"old"))?;
        let probe = Probe::new(&f, &[b"-i", b".", b"doc"], Some(b"old"), &[b'a'; 16384])?;
        install(&mut f, probe)?;
        chk(matches!(f.run(1), Step::OutOfFuel), "yield before publication")?;
        chk(f.cancel(CancelReason::Aborted).status == Status::Aborted, "cancel")?;
        content(&f, b"/doc", b"old")
    }

    #[test]
    fn byte_limits_blank_and_split_fence() -> TRes {
        let payload = vec![b'x'; BYTE_CHUNK * 20 - 9];
        let src = [b"---\r\n".as_slice(), &payload, b"\r\n---\nbody"].concat();
        let expected = [b"\r\n".as_slice(), &payload, b"\r"].concat();
        for extra in [0, 1] {
            let mut f = fiber_with(0, &[("maxInputBytes", src.len() as u64 - extra)], |_| Ok(()))?;
            f.stdin.try_append(&src).map_err(|_| "stdin")?;
            let probe = Probe::new(&f, &[b"-f", b".", b"-"], Some(&expected), b"ok")?;
            let (exit, _, limit, yields) = run_frame(&mut f, probe, 1)?;
            if extra == 0 {
                chk(exit == 0 && yields > 0 && drain(&mut f, false) == b"ok", "exact input cap")?;
            } else {
                chk(exit == 126 && limit.as_deref() == Some("maxInputBytes"), "over input cap")?;
            }
        }
        for (words, src) in [("-n . missing", "ignored"), (". -", "  \n"), (". -", "\u{feff}"), ("-f .", "---\n \n---")] {
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            f.stdin.try_append(src.as_bytes()).map_err(|_| "stdin")?;
            let words: Vec<_> = words.split(' ').map(str::as_bytes).collect();
            let probe = Probe::new(&f, &words, None, b"null\n")?;
            chk(run_frame(&mut f, probe, 1)?.0 == 0 && drain(&mut f, false) == b"null\n", "null input")?;
        }
        Ok(())
    }
}
