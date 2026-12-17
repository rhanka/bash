//! L16b S8. Own the borrowed fetch result before yielding to the VFS or VM.
use super::curl_args::{Options, Output, Value};
use crate::cmd::{support::{fmt_u64, fs_err}, CmdCtx, CmdFrame, CmdPoll, VfsAccess, VfsPoll};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{BatchList, Code};
use crate::limits::{I_ARRAY_ELEMENTS, I_STRING_LENGTH};
use crate::mem::{KBytes, KChunks, KVec};
use crate::util::bytes_in;

/// N9 passes the final response head or the wire error code and public detail.
/// Request headers, including policy overrides, never enter this frame.
pub enum Reply<'a> {
    Http {
        status: u16,
        text: &'a str,
        url: &'a str,
        headers: &'a dyn BatchList<'a, (&'a str, &'a [u8])>,
    },
    Failed(&'static str, &'a [u8]),
}

struct Head {
    bytes: KBytes,
    // Start, name end and line end. Entry zero is the status line.
    lines: KVec<(usize, usize, usize)>,
    url: KBytes,
    status: u16,
    exit: i32,
}

// A lifted list lives for one resume only. Enforce the ABI's half-headroom
// bound including list strides, and debit the copy before retaining each field.
fn account(ctx: &mut CmdCtx<'_>, left: &mut u64, n: usize) -> Result<(), Fail> {
    if n as u64 > ctx.limits().vals[I_STRING_LENGTH] { return Err(Fail::StringLength); }
    *left = left.checked_sub(n as u64).ok_or(Fail::StringLength)?;
    let work = 1 + n as u64 / BYTE_CHUNK as u64;
    ctx.charge_work(work)?;
    ctx.fiber.burn_ticks(work);
    Ok(())
}

impl Head {
    fn capture(ctx: &mut CmdCtx<'_>, opts: &Options, reply: Reply<'_>) -> Result<Self, Fail> {
        let mut left = ctx.limits().headroom() / 2;
        let b = ctx.live_budget().clone();
        let mut h = Self {
            bytes: KBytes::new_in(&b), lines: KVec::new_in(&b), url: KBytes::new_in(&b),
            status: 0, exit: 0,
        };
        let mut digits = [0; 20];
        let detail = match reply {
            Reply::Http { status, .. } if opts.fail && status >= 400 => {
                h.exit = 22;
                h.status = status;
                b"The requested URL returned error: ".as_slice()
            }
            Reply::Failed(code, detail) => {
                h.exit = match code {
                    "access-denied" => 7,
                    "method-not-allowed" => 3,
                    "redirect-denied" | "too-many-redirects" => 47,
                    "timeout" => 28,
                    _ => 1,
                };
                if detail.is_empty() && code == "network" { b"fetch failed" } else { detail }
            }
            Reply::Http { status, text, url, headers } => {
                h.status = status;
                account(ctx, &mut left, url.len())?;
                h.url = bytes_in(url.as_bytes(), &b)?;
                if !opts.head && !opts.include && !opts.verbose && opts.outputs.is_empty() {
                    return Ok(h);
                }
                account(ctx, &mut left, text.len())?;
                for part in [b"HTTP/1.1 ".as_slice(), fmt_u64(status.into(), &mut digits),
                    b" ", text.as_bytes(), b"\r\n"] {
                    h.bytes.try_extend_from_slice(part)?;
                }
                h.lines.try_push((0, 0, h.bytes.len()))?;
                let count = headers.len();
                if count as u64 > ctx.limits().vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
                left = left.checked_sub((count as u64).saturating_mul(16)).ok_or(Fail::StringLength)?;
                for i in 0..count {
                    let (name, value) = headers.at(i).ok_or(Fail::Arguments)?;
                    account(ctx, &mut left, name.len())?;
                    account(ctx, &mut left, value.len())?;
                    let start = h.bytes.len();
                    h.bytes.try_extend_from_slice(name.as_bytes())?;
                    h.bytes.get_mut(start..).ok_or(Fail::Work)?.make_ascii_lowercase();
                    let end = h.bytes.len();
                    for part in [b": ".as_slice(), value, b"\r\n"] {
                        h.bytes.try_extend_from_slice(part)?;
                    }
                    h.lines.try_push((start, end, h.bytes.len()))?;
                }
                return Ok(h);
            }
        };
        if opts.diagnostics() {
            account(ctx, &mut left, detail.len())?;
            for part in [b"curl: (".as_slice(), fmt_u64(h.exit as u64, &mut digits), b") ", detail] {
                h.bytes.try_extend_from_slice(part)?;
            }
            if h.exit == 22 {
                h.bytes.try_extend_from_slice(fmt_u64(h.status.into(), &mut digits))?;
            }
            h.bytes.try_push(b'\n')?;
        }
        Ok(h)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stage { Error, Select, Name, Sort, Verbose, Dump, Include, Body, Format, Url, Done }

pub struct Finish {
    opts: Options,
    head: Head,
    body: KChunks,
    stage: Stage,
    dump: Option<Value>,
    file: Option<Value>,
    remote: Option<(usize, usize)>,
    format: Option<Value>,
    write: Option<VfsAccess>,
    // Line and byte cursors reset between header destinations.
    line: usize,
    pos: usize,
    sorted: usize,
    offset: u64,
}

fn chunk(data: &[u8], offset: usize) -> Result<&[u8], Fail> {
    let tail = data.get(offset..).ok_or(Fail::Work)?;
    Ok(tail.get(..BYTE_CHUNK).unwrap_or(tail))
}

impl Finish {
    pub fn new(ctx: &mut CmdCtx<'_>, opts: Options, reply: Reply<'_>, body: KChunks) -> Result<Self, Fail> {
        let head = Head::capture(ctx, &opts, reply)?;
        let stage = if head.exit == 0 { Stage::Select } else { Stage::Error };
        Ok(Self {
            opts, head, body, stage, dump: None, file: None, remote: None, format: None,
            write: None, line: 0, pos: 0, sorted: 2, offset: 0,
        })
    }

    fn advance(&mut self, stage: Stage) {
        self.stage = stage;
        self.line = 0;
        self.pos = 0;
    }

    fn select(&mut self) {
        match self.opts.outputs.get(self.pos) {
            Some(Output::File(loc)) => { self.file = Some(*loc); self.remote = None; }
            Some(Output::RemoteName) => { self.file = None; self.remote = Some((0, 0)); }
            Some(Output::DumpHeader(loc)) => self.dump = Some(*loc),
            Some(Output::WriteOut(loc)) => self.format = Some(*loc),
            Some(Output::CookieJar(_)) => {} // N6 handles the cookie jar.
            None => {
                self.advance(if self.remote.is_some() { Stage::Name } else { Stage::Sort });
                return;
            }
        }
        self.pos += 1;
    }

    fn name(&mut self) -> Result<(), Fail> {
        let url = &self.opts.url;
        let (start, end) = self.remote.as_mut().ok_or(Fail::Work)?;
        for &byte in chunk(url, *end)? {
            if matches!(byte, b'?' | b'#') { break; }
            *end += 1;
            if byte == b'/' { *start = *end; }
        }
        if matches!(url.get(*end), None | Some(b'?' | b'#')) {
            self.advance(Stage::Sort);
        }
        Ok(())
    }

    // Stable insertion, comparing at most one chunk of two names per tick.
    fn order(&mut self) -> Result<(), Fail> {
        let lines = &mut self.head.lines;
        if self.sorted >= lines.len() ||
            !(self.opts.include || self.opts.head || self.dump.is_some() || self.opts.verbose) {
            self.advance(Stage::Verbose);
            return Ok(());
        }
        if self.line == 0 { self.line = self.sorted; }
        let pair = lines.get_mut(self.line - 1..=self.line).ok_or(Fail::Work)?;
        let [prev, cur] = pair else { return Err(Fail::Work) };
        let key = |(start, end, _)| self.head.bytes.get(start..end).ok_or(Fail::Work);
        let (a, b) = (key(*prev)?, key(*cur)?);
        let n = a.len().min(b.len());
        let end = n.min(self.pos + BYTE_CHUNK);
        let diff = a.get(self.pos..end).cmp(&b.get(self.pos..end));
        if diff.is_eq() && end < n {
            self.pos = end;
            return Ok(());
        }
        self.pos = 0;
        if diff.then(a.len().cmp(&b.len())).is_gt() {
            core::mem::swap(prev, cur);
            self.line -= 1;
            if self.line > 1 { return Ok(()); }
        }
        self.sorted += 1;
        self.line = 0;
        Ok(())
    }

    fn write_out(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let Some(loc) = self.format else { self.stage = Stage::Done; return Ok(()) };
        let text = self.opts.value(loc).get(self.pos..).ok_or(Fail::Work)?;
        let mut digits = [0; 20];
        let (used, bytes) = if text.is_empty() {
            self.stage = Stage::Done;
            return Ok(());
        } else if text.starts_with(b"%{url_effective}") {
            self.stage = Stage::Url;
            (b"%{url_effective}".len(), b"".as_slice())
        } else if text.starts_with(b"%{http_code}") {
            (b"%{http_code}".len(), fmt_u64(self.head.status.into(), &mut digits))
        } else if text.starts_with(b"%{size_download}") {
            (b"%{size_download}".len(), fmt_u64(self.body.len(), &mut digits))
        } else if text.starts_with(b"\\n") { (2, b"\n".as_slice()) }
        else if text.starts_with(b"\\t") { (2, b"\t".as_slice()) }
        else if text.starts_with(b"\\r") { (2, b"\r".as_slice()) }
        else {
            let part = chunk(text, 0)?;
            let n = part.iter().skip(1).take_while(|&&c| c != b'%' && c != b'\\').count() + 1;
            (n, part.get(..n).ok_or(Fail::Work)?)
        };
        self.pos += used;
        ctx.stdout(bytes)
    }
}
