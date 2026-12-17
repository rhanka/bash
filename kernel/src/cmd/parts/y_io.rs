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

pub(crate) struct Input {
    read: Option<VfsAccess>,
    chunks: Option<KChunks>,
    bytes: KBytes,
    start: usize,
    line: usize,
    first: usize,
}

impl Input {
    pub(crate) fn new(budget: &Budget) -> Self {
        Self { read: None, chunks: None, bytes: KBytes::new_in(budget), start: 0, line: 0, first: usize::MAX }
    }

    /// After poll returns None, None here means supply Value::Null directly.
    pub(crate) fn document(&self) -> Option<&[u8]> {
        if self.first >= self.bytes.len() { None } else { self.bytes.get(self.start..) }
    }

    /// Save line offsets across chunks. A partial fence or a longer line is never a delimiter.
    fn scan(&mut self, from: usize, eof: bool, front: bool) -> bool {
        let src = self.bytes.as_slice();
        for (i, &byte) in src.iter().enumerate().skip(from) {
            if front && byte == b'\n' {
                let line = src.get(self.line..i).unwrap_or_default();
                if line.strip_suffix(b"\r").unwrap_or(line) == b"---" {
                    if self.line == 0 {
                        self.start = i + 1;
                        self.first = usize::MAX;
                    } else if self.start != 0 {
                        self.bytes.truncate(self.line);
                        return true;
                    }
                }
                self.line = i + 1;
            } else if !byte.is_ascii_whitespace() {
                self.first = self.first.min(i);
            }
        }
        if front && eof && self.start != 0 && src.get(self.line..) == Some(b"---") {
            self.bytes.truncate(self.line);
            return true;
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
            if self.scan(from, self.bytes.len() as u64 == len, front) {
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
    location: Option<(KBytes, u64, u64, u64)>,
}

impl JsonReader {
    pub(crate) fn poll(&mut self, input: &[u8], doc: &mut Doc<'_>,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<Value>, QueryFail> {
        let src = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
        if self.location.is_none() {
            while self.pos < src.len() {
                if should_yield() { return Ok(None); }
                let n = BYTE_CHUNK.min(src.len() - self.pos);
                doc.meter.charge((n * 2) as u64)?;
                self.pos += n;
            }
            if should_yield() { return Ok(None); }
            let mut reader = Reader::new(input, JsonMode::Single, doc.values.budget())?;
            let detail = match reader.next(doc.values, doc.meter) {
                Ok(Next::Item(value)) => return Ok(Some(value)),
                Ok(Next::End) => return Ok(Some(Value::Null)),
                Err(QueryFail::Parse(detail)) => detail,
                Err(e) => return Err(e),
            };
            if detail.starts_with(b"Invalid JSON at position ") {
                doc.meter.charge(BYTE_CHUNK as u64)?;
                return Err(invalid_token(src, &detail, doc));
            }
            let trailing = b"Unexpected non-whitespace character after JSON at position ";
            let Some(units) = detail.strip_prefix(trailing).and_then(crate::util::parse_u64) else {
                return Err(QueryFail::Parse(detail));
            };
            self.pos = 0;
            self.location = Some((detail, units, 1, 1));
        }
        // The jq diagnostic already contains the UTF-16 offset. Add yq's line and column.
        let Some((detail, left, line, col)) = &mut self.location else { return Ok(None) };
        while *left != 0 && self.pos < src.len() {
            if should_yield() { return Ok(None); }
            doc.meter.charge(BYTE_CHUNK as u64)?;
            let stop = self.pos.saturating_add(BYTE_CHUNK);
            while self.pos < stop && *left != 0 {
                let Some(&b) = src.get(self.pos) else { break };
                self.pos += 1;
                let n = match b { 0x80..=0xbf => continue, 0xf0..=0xf7 => 2, _ => 1 };
                *left = left.saturating_sub(n);
                if b == b'\n' { *line += 1; *col = 1; } else { *col += n; }
            }
        }
        Err(json::build(doc.values.budget(), |p| {
            p.bytes(detail)?;
            p.bytes(b" (line ")?;
            p.number(*line)?;
            p.bytes(b" column ")?;
            p.number(*col)?;
            p.bytes(b")")
        }))
    }
}

fn invalid_token(input: &[u8], detail: &[u8], doc: &Doc<'_>) -> QueryFail {
    // The reader quotes the offending word. Keep a bounded excerpt for long sources.
    let word = detail.splitn(2, |&b| b == b'\'').nth(1).unwrap_or_default();
    let token = word.get(..support::utf8::next_char_len(word)).unwrap_or_default();
    let mut end = 0;
    for _ in 0..20 {
        let Some(rest) = input.get(end..).filter(|s| !s.is_empty()) else { break };
        end += support::utf8::next_char_len(rest.get(..4).unwrap_or(rest));
    }
    json::build(doc.values.budget(), |p| {
        p.bytes(b"Unexpected token '")?;
        p.bytes(token)?;
        p.bytes(b"', \"")?;
        p.bytes(input.get(..end).unwrap_or_default())?;
        if end < input.len() { p.bytes(b"\"...")?; } else { p.bytes(b"\"")?; }
        p.bytes(b" is not valid JSON")
    })
}

pub(crate) fn read(input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> {
    let mut reader = JsonReader::default();
    loop {
        if let Some(value) = reader.poll(input, doc, || false)? { return Ok(value); }
    }
}

/// Y7 can retain this writer across yields. Each poll stages one bounded piece.
pub(crate) fn writer(doc: &Doc<'_>) -> Writer {
    let flags = doc.options.flags;
    Writer::new(Style {
        compact: flags.compact, raw: flags.raw, join: flags.join, ..Style::default()
    }, doc.values.budget())
}

pub(crate) fn write(root: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    let mut w = writer(doc);
    while let Next::Item(()) = w.poll(root, doc.values, doc.meter, out)? {}
    Ok(())
}
