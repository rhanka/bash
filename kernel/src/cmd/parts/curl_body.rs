//! L16b S6. Prepare a request without starting a fetch. Keep Options for response rendering.
use super::curl_args::{Action, Options, Output, Value};
use crate::base64::{self, Base64Error, Base64Limits};
use crate::cmd::{support::{self, fs_err}, CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{BatchList, Code};
use crate::limits::{I_ARRAY_ELEMENTS, I_INPUT_BYTES, I_STRING_LENGTH};
use crate::mem::{KBytes, KChunks, KString, KVec};
use crate::util::bytes_in;

// Path resolution and wire metadata need contiguous values. Account before copying.
fn account(ctx: &mut CmdCtx<'_>, n: usize) -> Result<(), Fail> {
    if n as u64 > ctx.limits().vals[I_STRING_LENGTH].min(ctx.limits().headroom() / 2) {
        return Err(Fail::StringLength);
    }
    let units = (n as u64).div_ceil(BYTE_CHUNK as u64);
    ctx.charge_work(units)?;
    ctx.fiber.burn_ticks(units);
    Ok(())
}

fn append(out: &mut KBytes, bytes: &[u8], cap: u64) -> Result<(), Fail> {
    if bytes.len() as u64 > cap.saturating_sub(out.len() as u64) { return Err(Fail::StringLength); }
    Ok(out.try_extend_from_slice(bytes)?)
}

pub struct Request {
    pub method: KString,
    pub url: KBytes,
    pub headers: KVec<(KString, KBytes)>,
    pub data: KChunks,
    explicit_type: bool,
}

impl Request {
    fn new(ctx: &mut CmdCtx<'_>, opts: &Options) -> Result<Self, Fail> {
        account(ctx, opts.method().len())?;
        let method = core::str::from_utf8(opts.method()).map_err(|_| Fail::Arguments)?;
        let b = ctx.live_budget();
        Ok(Self {
            method: KString::try_from_str_in(method, b)?, url: KBytes::new_in(b),
            headers: KVec::new_in(b), data: KChunks::new_in(b), explicit_type: false,
        })
    }

    fn header(&mut self, ctx: &CmdCtx<'_>, name: &[u8], value: KBytes) -> Result<(), Fail> {
        if self.headers.len() as u64 >= ctx.limits().vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
        if value.len() as u64 > ctx.limits().vals[I_STRING_LENGTH] { return Err(Fail::StringLength); }
        let name = core::str::from_utf8(name).map_err(|_| Fail::Arguments)?;
        self.explicit_type |= name.eq_ignore_ascii_case("content-type");
        self.headers.try_push((KString::try_from_str_in(name, ctx.live_budget())?, value))?;
        Ok(())
    }

    #[inline(never)]
    fn metadata(&mut self, ctx: &mut CmdCtx<'_>, action: Action, raw: &[u8]) -> Result<(), Fail> {
        account(ctx, raw.len())?;
        let b = ctx.live_budget();
        let (name, value): (&[u8], _) = match action {
            Action::UserAgent(_) => (b"User-Agent", raw),
            Action::Referer(_) => (b"Referer", raw),
            Action::Cookie(_) => (b"Cookie", raw),
            Action::Header(_) => {
                let Some(i) = raw.iter().position(|&c| c == b':') else { return Ok(()) };
                let (key, val) = raw.split_at_checked(i).ok_or(Fail::Arguments)?;
                (key.trim_ascii(), val.get(1..).ok_or(Fail::Arguments)?.trim_ascii())
            }
            Action::User(_) => {
                let max = ctx.limits().vals[I_STRING_LENGTH].saturating_sub(6) as usize;
                let limits = Base64Limits { max_string_length: max, max_output_size: max, max_array_elements: 0 };
                let encoded = base64::encode(raw, 0, limits, b, &mut |_| Ok(()))
                    .map_err(|e| match e { Base64Error::Mem(m) => Fail::Mem(m), _ => Fail::StringLength })?;
                let mut auth = bytes_in(b"Basic ", b)?;
                auth.try_extend_from_slice(&encoded)?;
                return self.header(ctx, b"Authorization", auth);
            }
            _ => return Err(Fail::Arguments),
        };
        self.header(ctx, name, bytes_in(value, b)?)
    }

    fn emit(&mut self, ctx: &CmdCtx<'_>, query: bool, bytes: &[u8]) -> Result<(), Fail> {
        if query { return append(&mut self.url, bytes, ctx.limits().vals[I_STRING_LENGTH]); }
        if bytes.len() as u64 > ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.data.len()) {
            return Err(Fail::Input);
        }
        Ok(self.data.try_append(bytes)?)
    }
}

fn hex(n: u8) -> u8 {
    if n < 10 { b'0' + n } else { b'a' + (n - 10) }
}

// The destination is sized for the worst case of one percent escape per byte.
fn encode(raw: &[u8], buf: &mut [u8]) -> Result<usize, Fail> {
    let mut n = 0;
    for &c in raw {
        let escape = [b'%', hex(c >> 4), hex(c & 15)];
        let bytes: &[u8] = match c {
            b' ' => b"+",
            b'-' | b'_' | b'.' | b'~' => core::slice::from_ref(&c),
            _ if c.is_ascii_alphanumeric() => core::slice::from_ref(&c),
            _ => &escape,
        };
        for &byte in bytes {
            *buf.get_mut(n).ok_or(Fail::Work)? = byte;
            n += 1;
        }
    }
    Ok(n)
}

#[derive(Clone, Copy)]
enum Mode { Copy, Strip, Encode, Form }

struct Transfer {
    loc: Value,
    file: Option<KChunks>,
    offset: u64,
    mode: Mode,
    query: bool,
}

pub struct Body {
    pub request: Request,
    pub jar: Option<Value>,
    action: usize,
    output: usize,
    url_pos: usize,
    split: usize,
    fragment: bool,
    separator: u8,
    fields: bool,
    boundary: KBytes,
    read: u64,
    access: Option<VfsAccess>,
    transfer: Option<Transfer>,
}

impl Body {
    pub fn new(ctx: &mut CmdCtx<'_>, opts: &Options) -> Result<Self, Fail> {
        Ok(Self {
            request: Request::new(ctx, opts)?, jar: None, action: 0, output: 0,
            url_pos: 0, split: 0, fragment: false, separator: b'?', fields: false,
            boundary: KBytes::new_in(ctx.live_budget()), read: 0, access: None, transfer: None,
        })
    }

    // Copy the original fragment after all query fields.
    fn url_step(&mut self, ctx: &CmdCtx<'_>, opts: &Options) -> Result<(), Fail> {
        let tail = opts.url.get(self.url_pos..).ok_or(Fail::Arguments)?;
        let mut part = tail.get(..BYTE_CHUNK).unwrap_or(tail);
        if !self.fragment {
            if let Some(i) = part.iter().position(|&c| c == b'#') {
                self.fragment = true;
                part = part.get(..i).ok_or(Fail::Work)?;
            }
            if part.contains(&b'?') { self.separator = b'&'; }
        }
        self.request.emit(ctx, true, part)?;
        self.url_pos += part.len();
        Ok(())
    }

    #[inline(never)]
    fn form(&mut self, ctx: &CmdCtx<'_>, name: &[u8], filename: Option<&[u8]>, mime: &[u8])
        -> Result<(), Fail>
    {
        if self.boundary.is_empty() {
            self.boundary.try_extend_from_slice(b"----curl-")?;
            self.boundary.try_extend_from_slice(support::fmt_u64(ctx.next_random(), &mut [0; 20]))?;
        }
        let req = &mut self.request;
        req.emit(ctx, false, b"--")?;
        req.emit(ctx, false, &self.boundary)?;
        req.emit(ctx, false, b"\r\nContent-Disposition: form-data; name=\"")?;
        quoted(req, ctx, name)?;
        if let Some(file) = filename {
            req.emit(ctx, false, b"\"; filename=\"")?;
            quoted(req, ctx, file)?;
        }
        req.emit(ctx, false, b"\"\r\n")?;
        if !mime.is_empty() && !mime.contains(&b'\r') && !mime.contains(&b'\n') {
            req.emit(ctx, false, b"Content-Type: ")?;
            req.emit(ctx, false, mime)?;
            req.emit(ctx, false, b"\r\n")?;
        }
        req.emit(ctx, false, b"\r\n")
    }

    #[inline(never)]
    fn finish(&mut self, ctx: &CmdCtx<'_>, opts: &Options) -> Result<(), Fail> {
        let req = &mut self.request;
        let value = if !self.boundary.is_empty() {
            req.emit(ctx, false, b"--")?;
            req.emit(ctx, false, &self.boundary)?;
            req.emit(ctx, false, b"--\r\n")?;
            let mut value = bytes_in(b"multipart/form-data; boundary=", ctx.live_budget())?;
            value.try_extend_from_slice(&self.boundary)?;
            value
        } else if self.fields && !opts.get {
            bytes_in(b"application/x-www-form-urlencoded", ctx.live_budget())?
        } else { return Ok(()) };
        if !req.explicit_type { req.header(ctx, b"Content-Type", value)?; }
        Ok(())
    }
}

// Quote field metadata without introducing extra MIME headers.
fn quoted(req: &mut Request, ctx: &CmdCtx<'_>, mut raw: &[u8]) -> Result<(), Fail> {
    while let Some(i) = raw.iter().position(|c| matches!(c, b'"' | b'\n' | b'\r')) {
        let (left, right) = raw.split_at_checked(i).ok_or(Fail::Work)?;
        req.emit(ctx, false, left)?;
        let (&byte, rest) = right.split_first().ok_or(Fail::Work)?;
        req.emit(ctx, false, &[b'%', hex(byte >> 4), hex(byte & 15).to_ascii_uppercase()])?;
        raw = rest;
    }
    req.emit(ctx, false, raw)
}

impl Body {
    // The delimiter may be absent, even for a multi-megabyte value.
    fn scan_field(&mut self, opts: &Options, action: Action) -> Result<bool, Fail> {
        let (loc, at) = match action {
            Action::Form(loc) => (loc, false),
            Action::UrlEncode(loc) => (loc, true),
            _ => return Ok(true),
        };
        let raw = opts.value(loc);
        let tail = raw.get(self.split..).ok_or(Fail::Arguments)?;
        for &c in tail.iter().take(BYTE_CHUNK) {
            if c == b'=' || (at && c == b'@') { return Ok(true); }
            self.split += 1;
        }
        Ok(self.split == raw.len())
    }

    #[inline(never)]
    fn start(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, action: Action) -> Result<(), Fail> {
        let loc = match action {
            Action::Header(v) | Action::User(v) | Action::UserAgent(v) | Action::Referer(v) | Action::Cookie(v) =>
                return self.request.metadata(ctx, action, opts.value(v)),
            Action::Data(v) | Action::Raw(v) | Action::Binary(v) | Action::UrlEncode(v)
            | Action::Upload(v) | Action::Form(v) => v,
        };
        let raw = opts.value(loc);
        let field = matches!(action, Action::Data(_) | Action::Binary(_) | Action::Raw(_) | Action::UrlEncode(_));
        let query = opts.get && field;
        if field {
            let open = self.separator == b'&' && matches!(self.request.url.last(), Some(b'?' | b'&'));
            if self.fields || (query && !open) {
                let sep = if self.fields { b'&' } else { self.separator };
                self.request.emit(ctx, query, &[sep])?;
            }
            self.fields = true;
        }
        let mut value = raw;
        let mut file = false;
        let mode = match action {
            Action::Upload(_) => {
                file = true;
                Mode::Copy
            }
            Action::Form(_) => {
                let i = self.split;
                if i == raw.len() { return Ok(()); }
                account(ctx, i)?;
                let name = raw.get(..i).ok_or(Fail::Arguments)?;
                value = raw.get(i + 1..).ok_or(Fail::Arguments)?;
                file = matches!(value.first(), Some(b'@' | b'<'));
                let mut filename = None;
                let mut mime: &[u8] = b"";
                if file {
                    account(ctx, value.len())?;
                    let mut fields = value.split(|&c| c == b';');
                    value = fields.next().ok_or(Fail::Arguments)?;
                    let path = value.get(1..).ok_or(Fail::Arguments)?;
                    filename = path.rsplit(|&c| c == b'/').next();
                    for field in fields {
                        if let Some(v) = field.strip_prefix(b"filename=") { filename = Some(v); }
                        if let Some(v) = field.strip_prefix(b"type=") { mime = v; }
                    }
                }
                self.form(ctx, name, filename, mime)?;
                Mode::Form
            }
            Action::UrlEncode(_) => {
                let i = self.split;
                if i < raw.len() {
                    account(ctx, i)?;
                    if i > 0 {
                        self.request.emit(ctx, query, raw.get(..i).ok_or(Fail::Arguments)?)?;
                        self.request.emit(ctx, query, b"=")?;
                    }
                    file = raw.get(i) == Some(&b'@');
                    value = raw.get(i + usize::from(!file)..).ok_or(Fail::Arguments)?;
                }
                Mode::Encode
            }
            _ => {
                file = !matches!(action, Action::Raw(_)) && raw.starts_with(b"@");
                if file && matches!(action, Action::Data(_)) { Mode::Strip } else { Mode::Copy }
            }
        };
        let mut source = loc;
        if file {
            if !matches!(action, Action::Upload(_)) {
                value = value.get(1..).ok_or(Fail::Arguments)?;
            }
            account(ctx, value.len())?;
            let remaining = ctx.limits().vals[I_INPUT_BYTES].saturating_sub(self.read);
            self.access = Some(VfsAccess::read_all_metered(ctx, value, remaining)?);
        } else {
            source.1 = loc.1.checked_add(raw.len() - value.len()).ok_or(Fail::Arguments)?;
        }
        self.transfer = Some(Transfer { loc: source, file: None, offset: 0, mode, query });
        Ok(())
    }
}

impl Transfer {
    #[inline(never)]
    fn step(&mut self, ctx: &CmdCtx<'_>, opts: &Options, req: &mut Request) -> Result<bool, Fail> {
        let mut buf = [0; BYTE_CHUNK];
        let (part, len) = if let Some(data) = &self.file {
            let n = data.read_at(self.offset, &mut buf);
            (buf.get(..n).ok_or(Fail::Work)?, data.len())
        } else {
            let src = opts.value(self.loc);
            let tail = src.get(self.offset as usize..).ok_or(Fail::Arguments)?;
            (tail.get(..BYTE_CHUNK).unwrap_or(tail), src.len() as u64)
        };
        self.offset += part.len() as u64;
        let done = self.offset == len;
        let mut scratch = [0; 3 * BYTE_CHUNK];
        match self.mode {
            Mode::Encode => {
                let n = encode(part, &mut scratch)?;
                req.emit(ctx, self.query, scratch.get(..n).ok_or(Fail::Work)?)?;
            }
            Mode::Copy if !self.query => req.emit(ctx, false, part)?,
            Mode::Strip | Mode::Copy => {
                let mut n = 0;
                for &c in part {
                    if matches!(self.mode, Mode::Strip) && matches!(c, b'\r' | b'\n') { continue; }
                    if self.query && c == b' ' {
                        scratch.get_mut(n..n + 3).ok_or(Fail::Work)?.copy_from_slice(b"%20");
                        n += 3;
                    } else {
                        *scratch.get_mut(n).ok_or(Fail::Work)? = c;
                        n += 1;
                    }
                }
                req.emit(ctx, self.query, scratch.get(..n).ok_or(Fail::Work)?)?;
            }
            Mode::Form => {
                req.emit(ctx, self.query, part)?;
                if done { req.emit(ctx, false, b"\r\n")?; }
            }
        }
        Ok(done)
    }
}

impl Body {
    /// None hands the complete request to N9. Forward any suspension or local exit.
    #[inline(never)]
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, mut outcome: Option<Outcome<'_>>)
        -> Result<Option<CmdPoll>, Fail>
    {
        loop {
            if let Some(access) = &mut self.access {
                let data = match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(Some(p)),
                    VfsPoll::Ready(Ok(VfsReply::Bytes(data))) => data,
                    VfsPoll::Ready(Err(Code::TooLarge)) => return Err(Fail::Input),
                    VfsPoll::Ready(Err(Code::NoSpace)) => return Err(fs_err::fail_of(Code::NoSpace)),
                    VfsPoll::Ready(Err(code)) => {
                        if opts.diagnostics() {
                            let msg: &[u8] = if code == Code::IsDirectory {
                                b"EISDIR: illegal operation on a directory, read '"
                            } else { b"ENOENT: no such file or directory, open '" };
                            support::write_stderr_parts(ctx, &[b"curl: (1) ", msg, &access.a, b"'\n"])?;
                        }
                        return Ok(Some(CmdPoll::Done(1)));
                    }
                    _ => return Err(Fail::Work),
                };
                self.access = None;
                self.read = self.read.saturating_add(data.len());
                let transfer = self.transfer.as_mut().ok_or(Fail::Work)?;
                if !transfer.query && matches!(transfer.mode, Mode::Copy) && self.request.data.is_empty() {
                    // An upload or first binary field already owns the required chunks.
                    self.request.data = data;
                    self.transfer = None;
                } else {
                    transfer.file = Some(data);
                }
            }
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            if let Some(t) = &mut self.transfer {
                if t.step(ctx, opts, &mut self.request)? { self.transfer = None; }
            } else if !self.fragment && self.url_pos < opts.url.len() {
                self.url_step(ctx, opts)?;
            } else if let Some(&action) = opts.actions.get(self.action) {
                if self.scan_field(opts, action)? {
                    self.start(ctx, opts, action)?;
                    self.split = 0;
                    self.action += 1;
                }
            } else if self.url_pos < opts.url.len() {
                self.url_step(ctx, opts)?;
            } else if let Some(&out) = opts.outputs.get(self.output) {
                if let Output::CookieJar(loc) = out { self.jar = Some(loc); }
                self.output += 1;
            } else {
                self.finish(ctx, opts)?;
                return Ok(None);
            }
        }
    }
}

/// Capture the borrowed final headers before handing Options to Finish.
/// Only the cookie pairs go into the VFS, never the response attributes.
pub struct CookieJar {
    write: VfsAccess,
    diagnostics: bool,
}

impl CookieJar {
    #[inline(never)]
    pub fn capture<'a>(
        ctx: &mut CmdCtx<'_>, opts: &Options, dest: Option<Value>,
        headers: &'a dyn BatchList<'a, (&'a str, &'a [u8])>,
    ) -> Result<Option<Self>, Fail> {
        let Some(loc) = dest else { return Ok(None) };
        let path = opts.value(loc);
        account(ctx, path.len())?;
        let count = headers.len();
        if count as u64 > ctx.limits().vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
        let mut left = (ctx.limits().headroom() / 2)
            .checked_sub((count as u64).saturating_mul(16)).ok_or(Fail::StringLength)?;
        ctx.charge_work(count as u64)?;
        ctx.fiber.burn_ticks(count as u64);
        let cap = ctx.limits().vals[I_STRING_LENGTH];
        let mut jar = KBytes::new_in(ctx.live_budget());
        for i in 0..count {
            let (name, value) = headers.at(i).ok_or(Fail::Arguments)?;
            left = left.checked_sub(name.len() as u64).and_then(|n| n.checked_sub(value.len() as u64))
                .ok_or(Fail::StringLength)?;
            if !name.eq_ignore_ascii_case("set-cookie") { continue; }
            account(ctx, value.len())?;
            let pair = value.split(|&c| c == b';').next().ok_or(Fail::Arguments)?.trim_ascii();
            if !pair.contains(&b'=') { continue; }
            if !jar.is_empty() { append(&mut jar, b"\n", cap)?; }
            append(&mut jar, pair, cap)?;
        }
        let write = VfsAccess::write_all(ctx, path, &jar, false, false, Some(0o644), None)?;
        Ok(Some(Self { write, diagnostics: opts.diagnostics() }))
    }

    #[inline(never)]
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>)
        -> Result<Option<CmdPoll>, Fail>
    {
        match self.write.poll(ctx, outcome)? {
            VfsPoll::Pending(p) => Ok(Some(p)),
            VfsPoll::Ready(Ok(_)) => Ok(None),
            VfsPoll::Ready(Err(Code::NoSpace)) => Err(fs_err::fail_of(Code::NoSpace)),
            VfsPoll::Ready(Err(code)) => {
                if self.diagnostics { fs_err::diag(ctx, "curl", "write", &self.write.a, code)?; }
                Ok(Some(CmdPoll::Done(1)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::curl_args::{Scan, Scanner};
    use crate::cmd::{diff::input::tests::{chk, fiber_with, wf, TRes}, dyn_frame, CmdFrame};
    use crate::fiber::{CancelReason, Fiber, HostReq, Status, Step};
    use crate::fs::{Ok_, Op};
    use crate::mem::KBox;

    struct Headers;
    impl<'a> BatchList<'a, (&'a str, &'a [u8])> for Headers {
        fn len(&self) -> usize { 2 }
        fn at(&self, i: usize) -> Option<(&'a str, &'a [u8])> {
            match i {
                0 => Some(("Connection", b"close")),
                1 => Some(("Set-Cookie", b"demo=green; Path=/")),
                _ => None,
            }
        }
    }

    struct Probe {
        scan: Scanner,
        opts: Options,
        body: Option<Body>,
        jar: Option<CookieJar>,
        check: fn(&Request) -> bool,
    }

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut reply: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            if self.body.is_none() {
                match self.scan.poll(ctx, &mut self.opts)? {
                    Scan::Ready => self.body = Some(Body::new(ctx, &self.opts)?),
                    Scan::Exit(_) => return Ok(CmdPoll::Done(98)),
                    Scan::Yield => return Ok(CmdPoll::Yield),
                }
            }
            if self.jar.is_none() {
                let body = self.body.as_mut().ok_or(Fail::Work)?;
                if let Some(p) = body.poll(ctx, &self.opts, reply.take())? { return Ok(p); }
                if !(self.check)(&body.request) { return Ok(CmdPoll::Done(99)); }
                self.jar = CookieJar::capture(ctx, &self.opts, body.jar, &Headers)?;
            }
            if let Some(jar) = &mut self.jar {
                if let Some(p) = jar.poll(ctx, reply)? { return Ok(p); }
            }
            Ok(CmdPoll::Done(0))
        }
    }

    const ECHO: &[u8] = b"http://127.0.0.1:47301/v1/echo";
    fn probe(args: &[&[u8]], limits: &[(&str, u64)], check: fn(&Request) -> bool) -> Result<Fiber, String> {
        let mut f = fiber_with(0, limits, |v| {
            v.op(Op::Mkdir { path: b"/home/user", recursive: true, mode: None })?;
            wf(v, b"/f", b"a\nb\n")?;
            wf(v, b"/spaced", b"a b\r\n")?;
            wf(v, b"/binfile", b"\0\xff\r\n")?;
            v.op(Op::WriteLazy { path: b"/lazy", mode: 0o644, mtime_ms: None }).map(|_| ())
        })?;
        let b = f.live_budget();
        let mut argv = KVec::new_in(b);
        for arg in args {
            argv.try_push(bytes_in(arg, b).map_err(|_| "arg")?).map_err(|_| "argv")?;
        }
        let p = Probe { scan: Scanner::default(), opts: Options::new(argv), body: None, jar: None, check };
        f.active = Some(dyn_frame(KBox::try_new_in(p, b).map_err(|_| "frame")?));
        Ok(f)
    }

    fn finish(f: &mut Fiber, code: i32) -> TRes {
        for _ in 0..20_000 {
            match f.run(1) {
                Step::OutOfFuel => continue,
                Step::Done(r) => return chk(r.exit == code && (code != 126 || r.status == Status::LimitExceeded),
                    "request, exit or limit mismatch"),
                Step::Host { .. } => return Err("unexpected host operation".into()),
            }
        }
        Err("stalled".into())
    }

    fn ready(args: &[&[u8]], check: fn(&Request) -> bool) -> TRes {
        finish(&mut probe(args, &[], check)?, 0)
    }

    fn header<'a>(r: &'a Request, key: &str) -> Option<&'a [u8]> {
        r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_slice())
    }

    fn payload(r: &Request, method: &str, bytes: &[u8]) -> bool {
        r.method.as_str() == method && r.url.as_slice() == ECHO &&
            r.data.chunks().flatten().eq(bytes.iter())
    }

    #[test]
    fn data_09() -> TRes {
        ready(&[b"-X", b"PATCH", b"-H", b"X-Demo: hello", b"-d", b"a", b"-d", b"b", ECHO], |r|
            payload(r, "PATCH", b"a&b") && header(r, "x-demo") == Some(b"hello"))?;
        ready(&[b"-d", b"@f", ECHO], |r| payload(r, "POST", b"ab"))?;
        ready(&[b"--data-raw", b"@f", ECHO], |r| payload(r, "POST", b"@f"))?;
        ready(&[b"--data-binary", b"@f", ECHO], |r| payload(r, "POST", b"a\nb\n"))?;
        ready(&[b"-G", b"--data-urlencode", b"k=a b", ECHO], |r| r.method.as_str() == "GET"
            && r.url.strip_prefix(ECHO) == Some(b"?k=a+b") && r.data.is_empty())?;
        ready(&[b"-T", b"f", ECHO], |r| payload(r, "PUT", b"a\nb\n"))?;
        ready(&[b"-F", b"k=value", b"http://127.0.0.1:47301/v1/form"], |r| {
            let Some(boundary) = header(r, "Content-Type").and_then(|v|
                v.strip_prefix(b"multipart/form-data; boundary=")) else { return false };
            let parts: &[&[u8]] = &[b"--", boundary, b"\r\nContent-Disposition: form-data; name=\"k\"\r\n\r\n",
                b"value\r\n--", boundary, b"--\r\n"];
            !boundary.is_empty() && r.method.as_str() == "POST" && r.url.ends_with(b"/form")
                && r.data.chunks().flatten().eq(parts.iter().flat_map(|s| s.iter()))
        })
    }

    #[test]
    fn meta_10() -> TRes {
        ready(&[b"-A", b"demo", b"-e", b"ref", b"-b", b"n=blue", b"http://127.0.0.1:47301/v1/meta"], |r|
            r.method.as_str() == "GET" && r.url.ends_with(b"/meta") &&
            r.headers.iter().map(|(n, v)| (n.as_str(), v.as_slice())).eq([
                ("User-Agent", b"demo".as_slice()), ("Referer", b"ref"), ("Cookie", b"n=blue")]))?;
        let mut f = probe(&[b"-c", b"cookies", b"http://127.0.0.1:47301/v1/cookie"], &[], |r|
            r.method.as_str() == "GET" && r.url.ends_with(b"/cookie"))?;
        f.cwd = bytes_in(b"/home/user", f.live_budget()).map_err(|_| "cwd")?;
        finish(&mut f, 0)?;
        let path = b"/home/user/cookies";
        chk(matches!(f.shell.root.op(Op::ReadFile { path, offset: 0, len: 64 }),
            Ok(Ok_::Data(d)) if d.as_slice() == b"demo=green"), "cookie bytes")?;
        chk(matches!(f.shell.root.op(Op::Stat(path)), Ok(Ok_::Info(s)) if s.mode & 0o777 == 0o644), "mode")?;
        drop(f);
        ready(&[b"-H", b"X-Demo: xy", ECHO], |r| payload(r, "GET", b"") && header(r, "X-Demo") == Some(b"xy"))
    }

    #[test]
    fn urlencode_query_and_body() -> TRes {
        let field = b"k=~*.-_ a+b&c=d";
        ready(&[b"--data-urlencode", field, ECHO], |r|
            payload(r, "POST", b"k=~%2a.-_+a%2bb%26c%3dd"))?;
        ready(&[b"-G", b"--data-urlencode", field, b"-d", b"q=2", b"h/?x=1#end"], |r|
            r.url.as_slice() == b"https://h/?x=1&k=~%2a.-_+a%2bb%26c%3dd&q=2#end" && r.data.is_empty())
    }

    #[test]
    fn raw_query_spaces() -> TRes {
        ready(&[b"-G", b"-d", b"k=a b", b"h/?"], |r| r.url.as_slice() == b"https://h/?k=a%20b")?;
        ready(&[b"-G", b"-d", b"@spaced", b"--data-raw", b"c= +", ECHO], |r|
            r.url.strip_prefix(ECHO) == Some(b"?a%20b&c=%20+") && r.data.is_empty())
    }

    #[test]
    fn cookie_never_opens_a_file() -> TRes {
        ready(&[b"-b", b"@lazy", ECHO], |r| header(r, "Cookie") == Some(b"@lazy"))?;
        ready(&[b"--cookie", b"@missing", ECHO], |r| header(r, "Cookie") == Some(b"@missing"))
    }

    #[test]
    fn binary_files_fields_and_auth() -> TRes {
        ready(&[b"-u", b"a:b", b"-b", b"@f", b"--data-binary", b"@binfile", ECHO], |r|
            payload(r, "POST", b"\0\xff\r\n") && header(r, "Cookie") == Some(b"@f")
            && header(r, "Authorization") == Some(b"Basic YTpi"))?;
        ready(&[b"--data-urlencode", b"k@binfile", b"--data-urlencode", b"@f", ECHO], |r|
            payload(r, "POST", b"k=%00%ff%0d%0a&a%0ab%0a"))?;
        ready(&[b"--data-urlencode", &[b'!'; 8192], ECHO], |r| r.data.len() == 3 * 8192)?;
        ready(&[b"-H", b"content-type: test", b"-d", b"x", ECHO], |r|
            r.headers.len() == 1 && header(r, "Content-Type") == Some(b"test"))
    }

    #[test]
    fn multipart_file_metadata() -> TRes {
        ready(&[
            b"-F", b"k=@binfile", b"-F", b"other=</f", b"-F", b"typed=@f;type=text/plain",
            b"-F", b"named=@f;filename=x.txt", b"-F", b"both=<f;filename=y;type=text/html", ECHO,
        ], |r| {
            let Some(boundary) = header(r, "Content-Type").and_then(|v|
                v.strip_prefix(b"multipart/form-data; boundary=")) else { return false };
            let start = b"\r\nContent-Disposition: form-data; name=";
            let parts: &[&[u8]] = &[
                b"--", boundary, start, b"\"k\"; filename=\"binfile\"\r\n\r\n\0\xff\r\n",
                b"\r\n--", boundary, start, b"\"other\"; filename=\"f\"\r\n\r\na\nb\n",
                b"\r\n--", boundary, start, b"\"typed\"; filename=\"f\"\r\nContent-Type: text/plain\r\n\r\na\nb\n",
                b"\r\n--", boundary, start, b"\"named\"; filename=\"x.txt\"\r\n\r\na\nb\n",
                b"\r\n--", boundary, start, b"\"both\"; filename=\"y\"\r\nContent-Type: text/html\r\n\r\na\nb\n",
                b"\r\n--", boundary, b"--\r\n",
            ];
            !boundary.is_empty() && r.data.chunks().flatten().eq(parts.iter().flat_map(|s| s.iter()))
        })
    }

    #[test]
    fn missing_and_silent() -> TRes {
        for args in [&[b"-d".as_slice(), b"@missing", ECHO][..], &[b"-s", b"-T", b"missing", ECHO]] {
            let mut f = probe(args, &[], |_| false)?;
            f.cwd = bytes_in(b"/home/user", f.live_budget()).map_err(|_| "cwd")?;
            finish(&mut f, 1)?;
            let mut err = Vec::new();
            f.drain_output(true, 2048, |p| err.extend_from_slice(p));
            let text: &[u8] = if args.len() == 4 { b"" } else {
                b"curl: (1) ENOENT: no such file or directory, open '/home/user/missing'\n"
            };
            chk(err == text, "file error")?;
        }
        Ok(())
    }

    #[test]
    fn exact_and_over_limits() -> TRes {
        for (cap, code) in [(8, 0), (7, 126)] {
            finish(&mut probe(&[b"-d", b"@f", b"-d", b"@f", ECHO], &[("maxInputBytes", cap)],
                |r| payload(r, "POST", b"ab&ab"))?, code)?;
        }
        for (cap, code) in [(12, 0), (11, 126)] {
            finish(&mut probe(&[b"--data-urlencode", b"@binfile", ECHO], &[("maxInputBytes", cap)],
                |r| payload(r, "POST", b"%00%ff%0d%0a"))?, code)?;
        }
        for (len, code) in [(1012, 0), (1013, 126)] {
            finish(&mut probe(&[b"-G", b"-d", &vec![b'x'; len], b"abc"], &[("maxStringLength", 1024)],
                |r| r.url.len() == 1024)?, code)?;
        }
        finish(&mut probe(&[b"-d", &[b'a'; 32768], ECHO], &[("maxWorkUnits", 64)], |_| false)?, 126)
    }

    #[test]
    fn lazy_resume_and_cancel() -> TRes {
        for cancel in [false, true] {
            let mut f = probe(&[b"-T", b"lazy", ECHO], &[], |r| payload(r, "PUT", &[b'q'; 8192]))?;
            let Step::Host { epoch, req: HostReq::LazyFile(_) } = f.run(2) else { return Err("no lazy read".into()) };
            if cancel {
                chk(f.cancel(CancelReason::Aborted).status == Status::Aborted, "cancel")?;
            } else {
                f.body.try_append(&[b'q'; 8192]).map_err(|_| "stage")?;
                chk(matches!(f.resume(epoch, Outcome::Completed), Ok(Step::OutOfFuel)), "copy yielded")?;
                finish(&mut f, 0)?;
            }
        }
        Ok(())
    }
}
