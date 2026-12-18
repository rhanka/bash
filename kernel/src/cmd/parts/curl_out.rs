//! L16b S8. Own the borrowed fetch result before yielding to the VFS or VM.
use super::curl_args::{Action, Options, Output, Value};
use crate::cmd::{support::{fmt_u64, fs_err}, CmdCtx, CmdPoll, VfsAccess, VfsPoll};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{BatchList, Code};
use crate::limits::{I_ARRAY_ELEMENTS, I_STRING_LENGTH};
use crate::mem::{KBytes, KChunks, KMap, KVec};
use crate::util::bytes_in;

/// N9 passes the final response head or the wire error code and public detail.
/// Only argv supplies verbose request fields. Host policy overrides never enter this frame.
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
    diagnostic: KBytes,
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
    #[inline(never)]
    fn capture(ctx: &mut CmdCtx<'_>, opts: &Options, reply: Reply<'_>) -> Result<Self, Fail> {
        let mut left = ctx.limits().headroom() / 2;
        let b = ctx.live_budget().clone();
        let mut h = Self {
            bytes: KBytes::new_in(&b), lines: KVec::new_in(&b), url: KBytes::new_in(&b),
            diagnostic: KBytes::new_in(&b), status: 0, exit: 0,
        };
        let mut digits = [0; 20];
        let detail = match reply {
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
                if !opts.head && !opts.include && !opts.verbose && opts.outputs.is_empty()
                    && !(opts.fail && status >= 400) {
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
                if !opts.fail || status < 400 { return Ok(h); }
                h.exit = 22;
                b"The requested URL returned error: ".as_slice()
            }
        };
        if opts.diagnostics() {
            account(ctx, &mut left, detail.len())?;
            for part in [b"curl: (".as_slice(), fmt_u64(h.exit as u64, &mut digits), b") ", detail] {
                h.diagnostic.try_extend_from_slice(part)?;
            }
            if h.exit == 22 {
                h.diagnostic.try_extend_from_slice(fmt_u64(h.status.into(), &mut digits))?;
            }
            h.diagnostic.try_push(b'\n')?;
        }
        Ok(h)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Error, Select, Name, Sort, Dump, Method, RequestUrl, Fields, FieldName, FieldValue,
    Verbose, Include, Body, Format, Url, Done,
}

pub struct Finish {
    opts: Options,
    head: Head,
    body: KChunks,
    stage: Stage,
    dump: Option<Value>,
    file: Option<Value>,
    remote: Option<(usize, usize)>,
    format: Option<Value>,
    fields: KMap<KBytes, KBytes>,
    write: Option<VfsAccess>,
    flush: bool,
    append: bool,
    total: u64,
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
        Ok(Self {
            opts, head, body, stage: Stage::Select, dump: None, file: None, remote: None, format: None,
            fields: KMap::new_in(ctx.live_budget()),
            write: None, flush: false, append: false, total: 0, line: 0, pos: 0, sorted: 2, offset: 0,
        })
    }

    fn advance(&mut self, stage: Stage) {
        self.stage = stage;
        self.line = 0;
        self.pos = 0;
    }

    fn select(&mut self) {
        match self.opts.outputs.get(self.pos) {
            Some(Output::File(loc)) => self.file = (!self.opts.value(*loc).is_empty()).then_some(*loc),
            Some(Output::RemoteName) => self.remote = Some((0, 0)),
            Some(Output::DumpHeader(loc)) => self.dump = Some(*loc),
            Some(Output::WriteOut(loc)) => self.format = Some(*loc),
            Some(Output::CookieJar(_)) => {} // N6 handles the cookie jar.
            None => {
                if self.file.is_some() { self.remote = None; }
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
            self.advance(Stage::Dump);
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

    fn to_file(&self) -> bool {
        self.file.is_some() || self.remote.is_some()
    }

    // Process one argv action per tick. Explicit -H appends, named options replace.
    #[inline(never)]
    fn request_field(&mut self, ctx: &mut CmdCtx<'_>, action: Action) -> Result<(), Fail> {
        let (name, loc) = match action {
            Action::Header(loc) => (None, loc),
            Action::UserAgent(loc) => (Some(b"user-agent".as_slice()), loc),
            Action::Referer(loc) => (Some(b"referer".as_slice()), loc),
            Action::Cookie(loc) => (Some(b"cookie".as_slice()), loc),
            _ => return Ok(()),
        };
        let arg = self.opts.value(loc);
        let units = 1 + arg.len() as u64 / BYTE_CHUNK as u64;
        ctx.charge_work(units)?;
        ctx.fiber.burn_ticks(units);
        let (key, value) = if let Some(key) = name { (key, arg) } else {
            let mut parts = arg.splitn(2, |&c| c == b':');
            let (Some(key), Some(value)) = (parts.next(), parts.next()) else { return Ok(()) };
            (key.trim_ascii(), value)
        };
        let mut key = bytes_in(key, ctx.live_budget())?;
        key.make_ascii_lowercase();
        let value = value.trim_ascii();
        if name.is_none() {
            if let Some(old) = self.fields.get_mut(&key) {
                old.try_extend_from_slice(if key.as_slice() == b"cookie" { b"; " } else { b", " })?;
                old.try_extend_from_slice(value)?;
                return Ok(());
            }
        }
        self.fields.try_insert(key, bytes_in(value, ctx.live_budget())?)?;
        Ok(())
    }

    // The request precedes any redirects. The final URL belongs to write-out.
    #[inline(never)]
    fn request(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let (prefix, field, next) = match self.stage {
            Stage::Method => (b"> ".as_slice(), if self.opts.head { b"HEAD" } else { self.opts.method() }, Stage::RequestUrl),
            Stage::RequestUrl => (b" ".as_slice(), self.opts.url.as_slice(), Stage::Fields),
            Stage::Fields => {
                if let Some(&action) = self.opts.actions.get(self.pos) {
                    self.pos += 1;
                    return self.request_field(ctx, action);
                }
                self.advance(Stage::FieldName);
                return Ok(());
            }
            _ => match self.fields.first_key_value() {
                Some((key, _)) if self.stage == Stage::FieldName => (b"\n> ".as_slice(), key.as_slice(), Stage::FieldValue),
                Some((_, value)) => (b": ".as_slice(), value.as_slice(), Stage::FieldName),
                None => { self.advance(Stage::Verbose); return ctx.stdout(b"\n>\n"); }
            }
        };
        if self.pos == 0 { ctx.stdout(prefix)?; }
        let part = chunk(field, self.pos)?;
        ctx.stdout(part)?;
        self.pos += part.len();
        if self.pos == field.len() {
            if self.stage == Stage::FieldValue {
                let (key, _) = self.fields.first_key_value().ok_or(Fail::Work)?;
                let key = bytes_in(key, ctx.live_budget())?;
                self.fields.remove(&key);
            }
            self.advance(next);
        }
        Ok(())
    }

    #[inline(never)]
    fn write_out(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let Some(loc) = self.format else { self.stage = Stage::Done; return Ok(()) };
        let text = self.opts.value(loc).get(self.pos..).ok_or(Fail::Work)?;
        let mut digits = [0; 20];
        let (used, bytes) = if text.is_empty() {
            // Verbose file output also renders the format on its stdout copy.
            if self.opts.verbose && self.to_file() {
                self.file = None;
                self.remote = None;
                self.pos = 0;
            } else { self.stage = Stage::Done; }
            return Ok(());
        } else if text.starts_with(b"%{url_effective}") {
            self.stage = Stage::Url;
            (b"%{url_effective}".len(), b"".as_slice())
        } else if text.starts_with(b"%{http_code}") {
            (b"%{http_code}".len(), fmt_u64(self.head.status.into(), &mut digits))
        } else if text.starts_with(b"%{size_download}") {
            (b"%{size_download}".len(), fmt_u64(self.offset, &mut digits))
        } else if text.starts_with(b"\\n") { (2, b"\n".as_slice()) }
        else {
            let part = chunk(text, 0)?;
            let n = part.iter().skip(1).take_while(|&&c| c != b'%' && c != b'\\').count() + 1;
            (n, part.get(..n).ok_or(Fail::Work)?)
        };
        self.pos += used;
        ctx.stdout(bytes)
    }
}

impl Finish {
    #[inline(never)]
    fn open(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        if self.write.is_some() { return Ok(()); }
        let path = if self.stage == Stage::Dump {
            self.dump.map(|v| self.opts.value(v)).filter(|&p| p != b"-")
        } else if let Some((a, b)) = self.remote {
            let name = self.opts.url.get(a..b).ok_or(Fail::Work)?;
            Some(if name.is_empty() { b"index.html".as_slice() } else { name })
        } else {
            self.file.map(|v| self.opts.value(v))
        };
        if let Some(path) = path {
            let cwd = if path.starts_with(b"/") { 0 } else { ctx.cwd().len().saturating_add(1) };
            let len = cwd.saturating_add(path.len());
            if len > crate::cmd::VFS_CHUNK - crate::cmd::HOST_REQ_FIXED - BYTE_CHUNK {
                return Err(Fail::StringLength);
            }
            let units = 1 + len as u64 / BYTE_CHUNK as u64;
            ctx.charge_work(units)?;
            ctx.fiber.burn_ticks(units);
            let op = VfsAccess::write_all(ctx, path, b"", self.append, true, Some(0o644), None)?;
            if !self.append {
                self.total = if self.stage == Stage::Dump {
                    if self.head.lines.is_empty() { 0 } else { self.head.bytes.len() as u64 + 2 }
                } else if self.opts.head { 0 } else { self.body.len() };
            }
            self.write = Some(op);
        }
        Ok(())
    }

    #[inline(never)]
    fn output(&mut self, ctx: &mut CmdCtx<'_>) -> Result<(), Fail> {
        let verbose = self.stage == Stage::Verbose;
        let next = match self.stage {
            Stage::Dump if self.head.exit != 0 => Stage::Error,
            Stage::Dump if self.opts.verbose => Stage::Method,
            Stage::Dump => Stage::Include,
            Stage::Verbose => Stage::Body,
            Stage::Include => Stage::Body,
            _ => Stage::Format,
        };
        let enabled = match self.stage {
            Stage::Dump => self.dump.is_some(),
            Stage::Include => (self.opts.head || self.opts.include) && !self.to_file(),
            _ => true,
        };
        if enabled {
            if matches!(self.stage, Stage::Dump | Stage::Body) { self.open(ctx)?; }
            let mut buf = [0; BYTE_CHUNK];
            let (bytes, done) = if self.stage == Stage::Body {
                let n = if self.opts.head { 0 } else { self.body.read_at(self.offset, &mut buf) };
                self.offset += n as u64;
                (buf.get(..n).ok_or(Fail::Work)?, self.opts.head || self.offset == self.body.len())
            } else {
                let line = if let Some(&(a, _, end)) = self.head.lines.get(self.line) {
                    let raw = self.head.bytes.get(a..end).ok_or(Fail::Work)?;
                    if verbose {
                        if self.pos == 0 { ctx.stdout(b"< ")?; }
                        raw.strip_suffix(b"\r\n").ok_or(Fail::Work)?
                    } else { raw }
                } else if verbose { b"<".as_slice() }
                else if self.head.lines.is_empty() { b"".as_slice() } else { b"\r\n".as_slice() };
                let part = chunk(line, self.pos)?;
                self.pos += part.len();
                if self.pos == line.len() { self.line += 1; self.pos = 0; }
                (part, self.line > self.head.lines.len())
            };
            if let Some(op) = &mut self.write {
                op.data.try_extend_from_slice(bytes)?;
                // Bound each local write and retain the operation across host suspension.
                if op.data.len() >= 64 * 1024 { self.flush = true; self.append = true; }
            }
            if self.write.is_none() || (self.opts.verbose && self.stage == Stage::Body) {
                ctx.stdout(bytes)?;
                if verbose && self.pos == 0 { ctx.stdout(b"\n")?; }
            }
            if !done { return Ok(()); }
        }
        self.flush = self.write.is_some();
        self.append = false;
        self.advance(next);
        Ok(())
    }
}

impl Finish {
    #[inline(never)]
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            // Consume a borrowed reply before any yield, even with exhausted fuel.
            if self.flush {
                let op = self.write.as_mut().ok_or(Fail::Work)?;
                // Preflight the complete file before truncating it. A host suspension
                // must never leave this fiber's reservation on the shared volume.
                ctx.vfs().reserve_write(self.total);
                let result = op.poll(ctx, outcome.take());
                ctx.vfs().reserve_write(u64::MAX);
                match result? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(Err(Code::NoSpace)) => return Err(fs_err::fail_of(Code::NoSpace)),
                    VfsPoll::Ready(Err(code)) => {
                        if self.opts.diagnostics() { fs_err::diag(ctx, "curl", "write", &op.a, code)?; }
                        return Ok(CmdPoll::Done(1));
                    }
                    VfsPoll::Ready(Ok(_)) => { self.write = None; self.flush = false; self.total = u64::MAX; }
                }
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            match self.stage {
                Stage::Select => self.select(),
                Stage::Name => self.name()?,
                Stage::Sort => self.order()?,
                Stage::Method | Stage::RequestUrl | Stage::Fields | Stage::FieldName | Stage::FieldValue => self.request(ctx)?,
                Stage::Error => {
                    let part = chunk(&self.head.diagnostic, self.pos)?;
                    ctx.stderr(part)?;
                    self.pos += part.len();
                    if self.pos == self.head.diagnostic.len() { return Ok(CmdPoll::Done(self.head.exit)); }
                }
                Stage::Verbose | Stage::Dump | Stage::Include | Stage::Body => self.output(ctx)?,
                Stage::Format => self.write_out(ctx)?,
                Stage::Url => {
                    let part = chunk(&self.head.url, self.line)?;
                    ctx.stdout(part)?;
                    self.line += part.len();
                    if self.line == self.head.url.len() {
                        self.line = 0;
                        self.stage = Stage::Format;
                    }
                }
                Stage::Done => return Ok(CmdPoll::Done(0)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::curl_args::{Scan, Scanner};
    use crate::cmd::diff::input::tests::{chk, fiber_with, TRes};
    use crate::cmd::{dyn_frame, CmdFrame};
    use crate::fiber::{CancelReason, Fiber, HostReq, Step};
    use crate::fs::{BatchOk, BatchOp, BatchResult, Ok_, Op};
    use crate::mem::KBox;
    use crate::shell::G_HOST_FS;

    const OK: &str = "http://127.0.0.1:47301/v1/ok";
    const ERROR: &str = "http://127.0.0.1:47301/v1/error";
    const HEADER: &[u8] = b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 3\r\ncontent-type: text/plain\r\n\r\n";

    const NOT_FOUND: &[u8] = b"HTTP/1.1 404 Not Found\r\nconnection: close\r\ncontent-length: 7\r\ncontent-type: text/plain\r\n\r\n";

    struct Headers(bool);
    impl<'a> BatchList<'a, (&'a str, &'a [u8])> for Headers {
        fn len(&self) -> usize { 3 }
        fn at(&self, i: usize) -> Option<(&'a str, &'a [u8])> {
            match i {
                0 => Some(("Content-Type", b"text/plain")),
                1 => Some(("CONTENT-length", if self.0 { b"7" } else { b"3" })),
                2 => Some(("Connection", b"close")),
                _ => None,
            }
        }
    }

    struct Probe(Scanner, Option<Options>, Option<Finish>);

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            if let Some(opts) = &mut self.1 {
                match self.0.poll(ctx, opts)? {
                    Scan::Yield => return Ok(CmdPoll::Yield),
                    Scan::Exit(code) => return Ok(CmdPoll::Done(code)),
                    Scan::Ready => {}
                }
                let opts = self.1.take().ok_or(Fail::Work)?;
                let error = opts.url.as_slice() == ERROR.as_bytes();
                let headers = Headers(error);
                let reply = if opts.url.ends_with(b"/closed") {
                    Reply::Failed("network", b"fetch failed")
                } else {
                    Reply::Http {
                        status: if error { 404 } else { 200 }, text: if error { "Not Found" } else { "OK" },
                        url: if error { ERROR } else { OK }, headers: &headers,
                    }
                };
                let empty = KChunks::new_in(ctx.live_budget());
                let body = core::mem::replace(&mut ctx.fiber.body, empty);
                self.2 = Some(Finish::new(ctx, opts, reply, body)?);
            }
            self.2.as_mut().ok_or(Fail::Work)?.poll(ctx, outcome)
        }
    }

    fn probe(args: &[&str], data: &[u8], limits: &[(&str, u64)]) -> Result<Fiber, String> {
        let mut f = fiber_with(G_HOST_FS, limits, |v| {
            v.mount_host(b"/m", 1)?;
            v.op(Op::Mkdir { path: b"/home/user", recursive: true, mode: None }).map(|_| ())
        })?;
        f.cwd = bytes_in(b"/home/user", f.live_budget()).map_err(|_| "cwd")?;
        f.body.try_append(data).map_err(|_| "body")?;
        let b = f.live_budget();
        let mut argv = KVec::new_in(b);
        for arg in args {
            argv.try_push(bytes_in(arg.as_bytes(), b).map_err(|_| "arg")?).map_err(|_| "argv")?;
        }
        let p = Probe(Scanner::default(), Some(Options::new(argv)), None);
        f.active = Some(dyn_frame(KBox::try_new_in(p, b).map_err(|_| "frame")?));
        Ok(f)
    }

    fn check(mut f: Fiber, code: i32, out: &[u8], err: &[u8], files: &[(&[u8], &[u8])]) -> TRes {
        for _ in 0..10000 {
            match f.run(1) {
                Step::OutOfFuel => continue,
                Step::Host { .. } => return Err("unexpected request".into()),
                Step::Done(r) => {
                    chk(r.exit == code, "exit")?;
                    for (stderr, want) in [(false, out), (true, err)] {
                        let mut bytes = Vec::new();
                        f.drain_output(stderr, 1 << 20, |data| bytes.extend_from_slice(data));
                        chk(bytes == want, if stderr { "stderr" } else { "stdout" })?;
                    }
                    for &(path, want) in files {
                        let v = &f.shell.root;
                        chk(matches!(v.op(Op::Stat(path)), Ok(Ok_::Info(s)) if s.mode & 0o777 == 0o644), "mode")?;
                        let read = v.op(Op::ReadFile { path, offset: 0, len: 1 << 20 });
                        chk(matches!(read, Ok(Ok_::Data(b)) if b.as_slice() == want), "file bytes")?;
                    }
                    return Ok(());
                }
            }
        }
        Err("stalled output".into())
    }

    #[test]
    fn output_12() -> TRes {
        let missing = b"absent\n";
        check(probe(&["-o", "result", OK], b"ok\n", &[])?, 0, b"", b"", &[(b"/home/user/result", b"ok\n")])?;
        check(probe(&["-O", OK], b"ok\n", &[])?, 0, b"", b"", &[(b"/home/user/ok", b"ok\n")])?;
        check(probe(&["-D", "headers", "-o", "body", ERROR], missing, &[])?, 0, b"", b"",
            &[(b"/home/user/headers", NOT_FOUND), (b"/home/user/body", missing)])?;
        check(probe(&["-sS", "-f", ERROR], missing, &[])?, 22, b"",
            b"curl: (22) The requested URL returned error: 404\n", &[])?;
        let fmt = "%{url_effective} %{http_code} %{size_download}";
        check(probe(&["-w", fmt, OK], b"ok\n", &[])?, 0, b"ok\nhttp://127.0.0.1:47301/v1/ok 200 3", b"", &[])
    }

    #[test]
    fn failure_15() -> TRes {
        let url = "http://127.0.0.1:47301/v1/closed";
        check(probe(&[url], b"", &[])?, 1, b"", b"curl: (1) fetch failed\n", &[])?;
        check(probe(&["-s", url], b"discard", &[])?, 1, b"", b"", &[])
    }

    #[test]
    fn dump_before_http_failure() -> TRes {
        let args = ["-f", "-D", "h", "-o", "b", "-w", "no", ERROR];
        let f = probe(&args, b"absent\n", &[])?;
        let v = f.shell.root.clone();
        check(f, 22, b"", b"curl: (22) The requested URL returned error: 404\n", &[(b"/home/user/h", NOT_FOUND)])?;
        chk(matches!(v.op(Op::Exists(b"/home/user/b")), Ok(Ok_::Flag(false))), "unexpected body")?;
        check(probe(&["-sfvi", "-D", "-", ERROR], b"discard", &[])?, 22, NOT_FOUND, b"", &[])
    }

    #[test]
    fn empty_dump_on_fetch_failure() -> TRes {
        let url = "http://127.0.0.1:47301/v1/closed";
        let args = ["-sSv", "-D", "h", "-o", "b", "-w", "no", url];
        let f = probe(&args, b"discard", &[])?;
        for path in [b"/home/user/h", b"/home/user/b"] {
            crate::cmd::diff::input::tests::wf(&f.shell.root, path, b"prior").map_err(|_| "seed")?;
        }
        check(f, 1, b"", b"curl: (1) fetch failed\n", &[(b"/home/user/h", b""), (b"/home/user/b", b"prior")])?;
        check(probe(&["-s", "-D", "new/h", url], b"", &[])?, 1, b"", b"", &[(b"/home/user/new/h", b"")])
    }

    #[test]
    fn headers_and_body() -> TRes {
        check(probe(&["-I", OK], b"ignored", &[])?, 0, HEADER, b"", &[])?;
        let joined = [HEADER, b"ok\n"].concat();
        for args in [&["-D", "-", OK][..], &["-i", OK]] {
            check(probe(args, b"ok\n", &[])?, 0, &joined, b"", &[])?;
        }
        check(probe(&["-sf", ERROR], b"absent\n", &[])?, 22, b"", b"", &[])?;
        check(probe(&["-i", "-o", "f", "-w", "(%{http_code})", OK], b"ok\n", &[])?,
            0, b"(200)", b"", &[(b"/home/user/f", b"ok\n")])?;
        check(probe(&["-I", "-o", "h", OK], b"ignored", &[])?, 0, b"", b"", &[(b"/home/user/h", b"")])?;
        check(probe(&["-I", "-D", "-", "-O", "-w", "%{size_download}", OK], b"ignored", &[])?,
            0, &[HEADER, b"0"].concat(), b"", &[(b"/home/user/ok", b"")])?;
        check(probe(&["-O", "http://a/x?u=/y"], b"", &[])?, 0, b"", b"", &[(b"/home/user/x", b"")])
    }

    #[test]
    fn write_out_only_decodes_line_feeds() -> TRes {
        let fmt = r"A%{http_code}\tB\nC\r%% %{bogus} \\n \x \n%{size_download}";
        check(probe(&["-w", "first", "-w", fmt, OK], b"ok\n", &[])?, 0,
            b"ok\nA200\\tB\nC\\r%% %{bogus} \\\n \\x \n3", b"", &[])
    }

    #[test]
    fn verbose_stdout_and_file_routing() -> TRes {
        let lines = b"\n>\n< HTTP/1.1 200 OK\n< connection: close\n< content-length: 3\n< content-type: text/plain\n<\n";
        let get = [b"> GET ".as_slice(), OK.as_bytes(), lines, b"ok\n"].concat();
        for flags in ["-v", "-sv", "-vi"] {
            check(probe(&[flags, OK], b"ok\n", &[])?, 0, &get, b"", &[])?;
        }
        let args = ["-v", "-D", "-", "-o", "f", "-w", "%{http_code}", OK];
        check(probe(&args, b"ok\n", &[])?, 0, &[HEADER, &get, b"200200"].concat(), b"",
            &[(b"/home/user/f", b"ok\n")])?;
        let head = [b"> HEAD ".as_slice(), OK.as_bytes(), lines].concat();
        check(probe(&["-vI", "-o", "h", OK], b"", &[])?, 0, &head, b"", &[(b"/home/user/h", b"")])
    }

    #[test]
    fn verbose_argv_fields() -> TRes {
        let args = ["-v", "-H", "X-Demo: one", "-e", "ref", "-H", "x-demo: two", "-A", "old",
            "-A", "demo", "-b", "n=blue", "-u", "u:p", "-d", "hello", OK];
        let lines = b"\n> cookie: n=blue\n> referer: ref\n> user-agent: demo\n> x-demo: one, two\n>\n";
        let response = b"< HTTP/1.1 200 OK\n< connection: close\n< content-length: 3\n< content-type: text/plain\n<\nok\n";
        let out = [b"> POST ".as_slice(), OK.as_bytes(), lines, response].concat();
        check(probe(&args, b"ok\n", &[])?, 0, &out, b"", &[])
    }

    #[test]
    fn verbose_chunk_boundaries() -> TRes {
        let value = "v".repeat(BYTE_CHUNK + 3);
        let field = String::from("X: ") + &value;
        let out = [b"> GET ".as_slice(), OK.as_bytes(), b"\n> x: ", value.as_bytes(),
            b"\n>\n< HTTP/1.1 200 OK\n< connection: close\n< content-length: 3\n< content-type: text/plain\n<\nok\n"].concat();
        check(probe(&["-sv", "-H", &field, OK], b"ok\n", &[])?, 0, &out, b"", &[])
    }

    #[test]
    fn binary_and_limits() -> TRes {
        let data = [0, 255, 65].repeat(26000);
        check(probe(&["-o", "f", OK], &data, &[])?, 0, b"", b"", &[(b"/home/user/f", &data)])?;
        let len = data.len() as u64;
        check(probe(&[OK], &data, &[("maxOutputSize", len)])?, 0, &data, b"", &[])?;
        for limits in [&[("maxOutputSize", len - 1)], &[("maxWorkUnits", 50)]] {
            let mut f = probe(&[OK], &data, limits)?;
            let Step::Done(r) = f.run(10000) else { return Err("limit stalled".into()) };
            chk(r.exit == 126, "resource limit")?;
        }
        let mut f = probe(&["-o", "cancelled", OK], &data, &[])?;
        chk(matches!(f.run(4), Step::OutOfFuel), "bounded body")?;
        chk(f.cancel(CancelReason::Aborted).exit == 124, "cancel")?;
        chk(matches!(f.shell.root.op(Op::Exists(b"/home/user/cancelled")), Ok(Ok_::Flag(false))), "published early")
    }

    struct Written;
    impl<'a> BatchList<'a, BatchResult<'a>> for Written {
        fn len(&self) -> usize { 1 }
        fn at(&self, i: usize) -> Option<BatchResult<'a>> { (i == 0).then_some(Ok(BatchOk::None)) }
    }

    #[test]
    fn suspended_dump_then_body() -> TRes {
        let args = ["-D", "/m/h", "-o", "/m/b", "-w", "%{size_download}", OK];
        let mut f = probe(&args, b"ok\n", &[])?;
        let mut step = f.run(1);
        let mut writes = 0;
        for _ in 0..100 {
            step = match step {
                Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                    let [BatchOp::WriteFile { data, path, truncate: true, .. }] = ops.as_slice()
                        else { return Err("unexpected op".into()) };
                    let (file, want) = if writes == 0 { (b"/h", HEADER) } else { (b"/b", b"ok\n".as_slice()) };
                    chk(path.as_slice() == file && data.as_slice() == want, "wrong write")?;
                    writes += 1;
                    f.resume(epoch, Outcome::Fs(&Written)).map_err(|_| "resume")?
                }
                Step::Host { .. } => return Err("unexpected request".into()),
                Step::OutOfFuel => f.run(1),
                Step::Done(r) => {
                    chk(r.exit == 0 && writes == 2, "status or repeated writes")?;
                    let mut bytes = Vec::new();
                    f.drain_output(false, 100, |p| bytes.extend_from_slice(p));
                    return chk(bytes == b"3", "write-out after body");
                }
            };
        }
        Err("VFS stalled".into())
    }

    #[test]
    fn failure_codes_and_missing_parent() -> TRes {
        for (code, exit) in [("access-denied", 7), ("method-not-allowed", 3), ("redirect-denied", 47),
            ("too-many-redirects", 47), ("response-too-large", 1), ("timeout", 28)] {
            let mut f = fiber_with(0, &[], |_| Ok(()))?;
            let opts = Options::new(KVec::new_in(f.live_budget()));
            let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
            let head = Head::capture(&mut ctx, &opts, Reply::Failed(code, b"detail")).map_err(|_| "capture")?;
            chk(head.exit == exit, code)?;
        }
        let args = ["-s", "-o", "missing/dir/f", "-D", "other/h", "-w", "success", OK];
        check(probe(&args, b"x", &[])?, 0, b"success", b"",
            &[(b"/home/user/missing/dir/f", b"x"), (b"/home/user/other/h", HEADER)])
    }

    #[test]
    fn dash_only_redirects_header_dumps() -> TRes {
        for args in [&["-D", "-", "-o", "-", OK][..], &["-i", "-o", "-", "-O", "-D", "-", OK]] {
            check(probe(args, b"ok\n", &[])?, 0, HEADER, b"", &[(b"/home/user/-", b"ok\n")])?;
        }
        Ok(())
    }

    #[test]
    fn quota_refuses_the_whole_replacement_before_truncation() -> TRes {
        let data = [7; 70_000];
        let mut f = probe(&["-i", "-o", "f", OK], &data, &[])?;
        let v = f.shell.root.clone();
        let path = b"/home/user/f";
        crate::cmd::diff::input::tests::wf(&v, path, b"prior").map_err(|_| "seed")?;
        v.set_content_cap((data.len() - 1) as u64);
        let Step::Done(r) = f.run(10000) else { return Err("quota stalled".into()) };
        chk(r.exit == 126, "VFS limit")?;
        let read = v.op(Op::ReadFile { path, offset: 0, len: 100000 });
        chk(matches!(read, Ok(Ok_::Data(b)) if b.as_slice() == b"prior"), "truncated on limit")
    }
}
