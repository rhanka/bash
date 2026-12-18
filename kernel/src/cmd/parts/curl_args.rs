//! L16b S5. Scan curl argv before any VFS or network operation.
use crate::cmd::{support, CmdCtx, CmdPoll};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::limits::{I_ARRAY_ELEMENTS, I_STRING_LENGTH};
use crate::mem::{KBytes, KVec};
use crate::num::PrintfFloatScan;

pub const HELP: &str = "curl - transfer a URL

Usage: curl [OPTIONS] URL

Options:
  -X, --request METHOD  HTTP method (GET, POST, PUT, DELETE, etc.)
  -H, --header HEADER   Add header (can be used multiple times)
  -d, --data DATA       HTTP POST data (DATA=@file reads from file, strips newlines)
  -G, --get             Append data payloads to URL query string
      --data-raw DATA   HTTP POST data (no @ interpretation)
      --data-binary DATA  HTTP POST binary data (DATA=@file reads file verbatim)
      --data-urlencode DATA  URL-encode and POST data (supports @file and name@file)
  -F, --form NAME=VALUE  Multipart form data
  -u, --user USER:PASS  HTTP authentication
  -A, --user-agent STR  Set User-Agent header
  -e, --referer URL     Set Referer header
  -b, --cookie DATA     Send cookies (name=value or @file)
  -c, --cookie-jar FILE Save cookies to file
  -T, --upload-file FILE  Upload file (PUT)
  -o, --output FILE     Write output to file
  -O, --remote-name     Write to file named from URL
  -D, --dump-header FILE  Write response headers to FILE (`-` for stdout)
  -I, --head            Show headers only (HEAD request)
  -i, --include         Include response headers in output
  -s, --silent          Silent mode (no progress)
  -S, --show-error      Show errors even when silent
  -f, --fail            Fail silently on HTTP errors (no output)
  -L, --location        Follow redirects (default)
      --max-redirs NUM  Maximum redirects (default: 20)
  -m, --max-time SECS   Maximum time for request
      --connect-timeout SECS  Connection timeout
  -w, --write-out FMT   Output format after completion
  -v, --verbose         Verbose output
      --help            Display this help and exit
\x20\x20
  Note: Network access must be configured via BashEnv network option.
        curl is not available by default for security reasons.
";

/// Index and byte offset in the owned argument vector, including attached values.
pub type Value = (usize, usize);

#[derive(Clone, Copy)]
pub enum Action {
    Header(Value),
    User(Value),
    UserAgent(Value),
    Referer(Value),
    Cookie(Value),
    Data(Value),
    Raw(Value),
    Binary(Value),
    UrlEncode(Value),
    Form(Value),
    Upload(Value),
}

#[derive(Clone, Copy)]
pub enum Output {
    File(Value),
    RemoteName,
    DumpHeader(Value),
    CookieJar(Value),
    WriteOut(Value),
}

pub struct Options {
    args: KVec<KBytes>,
    pub url: KBytes,
    pub request: Option<Value>,
    pub actions: KVec<Action>,
    pub outputs: KVec<Output>,
    pub get: bool,
    pub head: bool,
    pub include: bool,
    pub silent: bool,
    pub show_error: bool,
    pub fail: bool,
    pub verbose: bool,
    pub follow_redirects: bool,
    pub max_redirects: Option<u32>,
    pub max_time_ms: Option<u32>,
    pub connect_timeout_ms: Option<u32>,
    post: bool,
    upload: bool,
}

impl Options {
    pub fn new(args: KVec<KBytes>) -> Self {
        let b = args.budget();
        Self {
            url: KBytes::new_in(b), actions: KVec::new_in(b), outputs: KVec::new_in(b), args,
            request: None, get: false, head: false, include: false, silent: false,
            show_error: false, fail: false, verbose: false, follow_redirects: true,
            max_redirects: None, max_time_ms: None, connect_timeout_ms: None,
            post: false, upload: false,
        }
    }

    pub fn value(&self, loc: Value) -> &[u8] {
        support::slice_loc(&self.args, Some(loc))
    }

    /// Leave the spelling of an explicit request intact for the policy check.
    pub fn method(&self) -> &[u8] {
        if let Some(loc) = self.request { return self.value(loc); }
        if self.head { return b"HEAD"; }
        if self.upload { return b"PUT"; }
        if self.post && !self.get { return b"POST"; }
        b"GET"
    }

    pub fn diagnostics(&self) -> bool {
        !self.silent || self.show_error
    }
}

#[derive(Default)]
pub struct Scanner {
    preview: usize,
    word: usize,
    offset: usize,
    last_url: Option<usize>,
    timeout: Option<(Value, Timeout, PrintfFloatScan)>,
    redirects: Option<(Value, u64)>,
    copying: bool,
    report: Option<Report>,
}

enum Argument { Request, Action(Action), Output(Output), Timeout(Timeout), Redirects }
enum Timeout { Total, Connect }
enum Report { Help, Unknown(usize) }
enum Step { More, End, Invalid(Value), BadRedirects }

impl Options {
    fn output(&mut self, action: Output, cap: u64) -> Result<(), Fail> {
        if self.outputs.len() as u64 >= cap { return Err(Fail::Elements); }
        self.outputs.try_push(action)?;
        Ok(())
    }
}

impl Scanner {
    /// Advance by one flag or operand. Never scan a whole bundle or copy an argument.
    #[inline(never)]
    fn step(&mut self, opts: &mut Options, cap: u64) -> Result<Step, Fail> {
        if let Some((loc, n)) = self.redirects { return self.scan_redirects(opts, loc, n); }
        let i = self.word;
        let Some(word) = opts.args.get(i).map(KBytes::as_slice) else { return Ok(Step::End) };
        if !word.starts_with(b"-") || word == b"-" {
            if word != b"-" { self.last_url = Some(i); }
            self.word += 1;
            return Ok(Step::More);
        }

        let long = word.starts_with(b"--");
        let start = if long { 0 } else { self.offset.max(1) };
        let len = word.len();
        let end = if long { len } else { start + 1 };
        let flag = word.get(start..end).ok_or(Fail::Arguments)?;
        match flag {
            b"G" | b"--get" => opts.get = true,
            b"I" | b"--head" => opts.head = true,
            b"i" | b"--include" => opts.include = true,
            b"s" | b"--silent" => opts.silent = true,
            b"S" | b"--show-error" => opts.show_error = true,
            b"f" | b"--fail" => opts.fail = true,
            b"L" | b"--location" => opts.follow_redirects = true,
            b"v" | b"--verbose" => opts.verbose = true,
            b"O" | b"--remote-name" => opts.output(Output::RemoteName, cap)?,
            // Only switches can follow another flag in a short bundle.
            _ if start > 1 => return Ok(Step::Invalid((i, start))),
            _ => {
                // Only value flags can use '='. Limit the search to the longest name.
                let split = if long {
                    flag.iter().take(b"--connect-timeout=".len()).position(|&b| b == b'=').unwrap_or(end)
                } else { end };
                let key = word.get(start..split).ok_or(Fail::Arguments)?;
                let loc = if split < len { (i, split + usize::from(long)) } else { (i + 1, 0) };
                let action = match key {
                    b"u" | b"--user" => Argument::Action(Action::User(loc)),
                    b"A" | b"--user-agent" => Argument::Action(Action::UserAgent(loc)),
                    b"e" | b"--referer" => Argument::Action(Action::Referer(loc)),
                    b"b" | b"--cookie" => Argument::Action(Action::Cookie(loc)),
                    b"d" | b"--data" => Argument::Action(Action::Data(loc)),
                    b"X" | b"--request" => Argument::Request,
                    b"D" | b"--dump-header" => Argument::Output(Output::DumpHeader(loc)),
                    // Only the short forms above accept an attached value.
                    _ if !long && end < len => return Ok(Step::Invalid((i, start))),
                    b"H" | b"--header" => Argument::Action(Action::Header(loc)),
                    b"--data-raw" => Argument::Action(Action::Raw(loc)),
                    b"--data-binary" => Argument::Action(Action::Binary(loc)),
                    b"--data-urlencode" => Argument::Action(Action::UrlEncode(loc)),
                    b"F" | b"--form" => Argument::Action(Action::Form(loc)),
                    b"T" | b"--upload-file" => Argument::Action(Action::Upload(loc)),
                    b"o" | b"--output" => Argument::Output(Output::File(loc)),
                    b"c" | b"--cookie-jar" => Argument::Output(Output::CookieJar(loc)),
                    b"w" | b"--write-out" => Argument::Output(Output::WriteOut(loc)),
                    b"--max-redirs" => Argument::Redirects,
                    b"m" | b"--max-time" => Argument::Timeout(Timeout::Total),
                    b"--connect-timeout" => Argument::Timeout(Timeout::Connect),
                    _ => return Ok(Step::Invalid((i, start))),
                };
                // A trailing -X or -o still reaches the ordinary missing URL check (08).
                if loc.0 >= opts.args.len() {
                    if matches!(action, Argument::Redirects) { return Ok(Step::BadRedirects); }
                    self.word = opts.args.len();
                    self.offset = 0;
                    return Ok(Step::End);
                }
                match action {
                    Argument::Request => opts.request = Some(loc),
                    Argument::Redirects => self.redirects = Some((loc, 0)),
                    Argument::Output(out) => opts.output(out, cap)?,
                    Argument::Timeout(n) => self.timeout = Some((loc, n, PrintfFloatScan::default())),
                    Argument::Action(a) => {
                        if opts.actions.len() as u64 >= cap { return Err(Fail::Elements); }
                        opts.post |= matches!(a, Action::Data(_) | Action::Raw(_) | Action::Binary(_)
                            | Action::UrlEncode(_) | Action::Form(_));
                        opts.upload |= matches!(a, Action::Upload(_));
                        opts.actions.try_push(a)?;
                    }
                }
                self.word = loc.0 + 1;
                self.offset = 0;
                return Ok(Step::More);
            }
        }
        if end == len {
            self.word += 1;
            self.offset = 0;
        } else {
            self.offset = end;
        }
        Ok(Step::More)
    }
}

/// Keep the scanner and options together across yields. Only Ready permits N6 to start.
pub enum Scan { Ready, Yield, Exit(i32) }

impl Scanner {
    // Check every digit, including leading zeros, before narrowing to the policy field.
    fn scan_redirects(&mut self, opts: &mut Options, loc: Value, mut n: u64) -> Result<Step, Fail> {
        let raw = opts.value(loc);
        let tail = raw.get(self.offset..).ok_or(Fail::Arguments)?;
        for &b in tail.iter().take(BYTE_CHUNK) {
            if !b.is_ascii_digit() { return Ok(Step::BadRedirects); }
            n = n * 10 + u64::from(b - b'0');
            if n > crate::num::MAX_SAFE_INT { return Ok(Step::BadRedirects); }
            self.offset += 1;
        }
        if self.offset == raw.len() {
            if raw.is_empty() { return Ok(Step::BadRedirects); }
            opts.max_redirects = Some(n.min(u64::from(u32::MAX)) as u32);
            self.redirects = None;
            self.offset = 0;
        } else {
            self.redirects = Some((loc, n));
        }
        Ok(Step::More)
    }

    fn scan_timeout(&mut self, opts: &mut Options) {
        let Some((loc, kind, scan)) = &mut self.timeout else { return };
        let raw = opts.value(*loc);
        for _ in 0..BYTE_CHUNK {
            let Some(parsed) = scan.step(raw) else { continue };
            if let Some(n) = parsed.filter(|n| n.is_finite() && *n >= 0.0) {
                match kind {
                    Timeout::Total => opts.max_time_ms = Some((n * 1000.0) as u32),
                    Timeout::Connect => opts.connect_timeout_ms = Some((n * 1000.0) as u32),
                }
            }
            self.timeout = None;
            break;
        }
    }

    /// Add the default scheme only to the final operand. Leave explicit schemes
    /// for the policy layer, including unsupported ones. A host:port needs https.
    fn url(&mut self, opts: &mut Options, i: usize, cap: u64) -> Result<bool, Fail> {
        let arg = opts.args.get_mut(i).ok_or(Fail::Arguments)?;
        if !self.copying {
            let tail = arg.get(self.offset..).ok_or(Fail::Arguments)?;
            let chunk = tail.get(..BYTE_CHUNK).unwrap_or(tail);
            let n = chunk.iter().take_while(|b| b.is_ascii_alphanumeric()
                || matches!(b, b'+' | b'-' | b'.')).count();
            self.offset += n;
            if n == chunk.len() && self.offset < arg.len() { return Ok(false); }
            let scheme = self.offset > 0 && arg.first().is_some_and(u8::is_ascii_alphabetic)
                && arg.get(self.offset..).is_some_and(|s| s.starts_with(b"://"));
            let prefix = if scheme { &b""[..] } else { &b"https://"[..] };
            let len = arg.len().checked_add(prefix.len()).ok_or(Fail::StringLength)?;
            if len as u64 > cap { return Err(Fail::StringLength); }
            if scheme {
                core::mem::swap(&mut opts.url, arg);
                return Ok(true);
            }
            opts.url.try_reserve_exact(len)?;
            opts.url.try_extend_from_slice(prefix)?;
            self.copying = true;
            self.offset = 0;
            return Ok(false);
        }
        let tail = arg.get(self.offset..).ok_or(Fail::Arguments)?;
        let chunk = tail.get(..BYTE_CHUNK).unwrap_or(tail);
        opts.url.try_extend_from_slice(chunk)?;
        self.offset += chunk.len();
        Ok(self.offset == arg.len())
    }

    #[inline(never)]
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, opts: &mut Options) -> Result<Scan, Fail> {
        while !ctx.should_yield() {
            ctx.charge_work(1)?;
            // An exact --help wins even in a value position. Charge each word.
            if let Some(arg) = opts.args.get(self.preview) {
                self.preview += 1;
                if arg.as_slice() == b"--help" {
                    self.preview = opts.args.len();
                    self.report = Some(Report::Help);
                }
                continue;
            }
            if let Some(report) = &self.report {
                let help = matches!(report, Report::Help);
                let bytes = match report {
                    Report::Help => HELP.as_bytes(),
                    Report::Unknown(i) => opts.value((*i, 0)),
                };
                if self.offset == 0 {
                    let prefix = b"curl: unrecognized option '";
                    let extra = if help { 0 } else { prefix.len() + 2 };
                    if !ctx.fiber.out_len_ok(bytes.len() as u64 + extra as u64) { return Err(Fail::Output); }
                    if !help { ctx.stderr(prefix)?; }
                }
                let tail = bytes.get(self.offset..).ok_or(Fail::Arguments)?;
                let chunk = tail.get(..BYTE_CHUNK).unwrap_or(tail);
                if help {
                    let line = chunk.split_inclusive(|&b| b == b'\n').next().ok_or(Fail::Output)?;
                    ctx.stdout(line)?;
                    self.offset += line.len();
                    if self.offset == bytes.len() { return Ok(Scan::Exit(0)); }
                } else {
                    ctx.stderr(chunk)?;
                    self.offset += chunk.len();
                    if self.offset == bytes.len() {
                        ctx.stderr(b"'\n")?;
                        return Ok(Scan::Exit(1));
                    }
                }
                continue;
            }
            if self.timeout.is_some() {
                self.scan_timeout(opts);
                continue;
            }
            let diagnostic = match self.step(opts, ctx.limits().vals[I_ARRAY_ELEMENTS])? {
                Step::More => continue,
                Step::BadRedirects => support::usage_error(ctx, "curl",
                    b"option --max-redirs: expected a non-negative integer", 2)?,
                Step::End => {
                    if let Some(i) = self.last_url.filter(|&i| !opts.value((i, 0)).is_empty()) {
                        if self.url(opts, i, ctx.limits().vals[I_STRING_LENGTH])? {
                            return Ok(Scan::Ready);
                        }
                        continue;
                    }
                    support::usage_error(ctx, "curl", b"no URL specified", 2)?
                }
                Step::Invalid((i, 0)) if opts.value((i, 0)).len() > BYTE_CHUNK => {
                    self.report = Some(Report::Unknown(i));
                    continue;
                }
                Step::Invalid(loc @ (_, 0)) => support::unknown_option(ctx, "curl", opts.value(loc))?,
                Step::Invalid(loc) if opts.value(loc).starts_with(b"-") =>
                    support::unknown_option(ctx, "curl", b"--")?,
                Step::Invalid(loc) => support::invalid_bundle_opt(ctx, "curl", opts.value(loc))?,
            };
            if let CmdPoll::Done(code) = diagnostic { return Ok(Scan::Exit(code)); }
            return Ok(Scan::Yield);
        }
        Ok(Scan::Yield)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::diff::input::tests::{chk, fiber_with, TRes};
    use crate::cmd::{dyn_frame, CmdFrame};
    use crate::fiber::{Fiber, Outcome, Step as Run};
    use crate::mem::KBox;
    use crate::util::bytes_in;

    struct Probe(Scanner, Options, fn(&Options) -> bool);

    // Distinguish the handoff from a successful --help or a parser diagnostic.
    const READY: i32 = 42;

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            Ok(match self.0.poll(ctx, &mut self.1)? {
                Scan::Ready if (self.2)(&self.1) => CmdPoll::Done(READY),
                Scan::Ready => CmdPoll::Done(99),
                Scan::Exit(n) => CmdPoll::Done(n),
                Scan::Yield => CmdPoll::Yield,
            })
        }
    }

    fn probe(args: &[&[u8]], limits: &[(&str, u64)], check: fn(&Options) -> bool) -> Result<Fiber, String> {
        let mut f = fiber_with(0, limits, |_| Ok(()))?;
        let b = f.live_budget();
        let mut argv = KVec::new_in(b);
        for word in args {
            argv.try_push(bytes_in(word, b).map_err(|_| "arg")?).map_err(|_| "argv")?;
        }
        let probe = Probe(Scanner::default(), Options::new(argv), check);
        f.active = Some(dyn_frame(KBox::try_new_in(probe, b).map_err(|_| "frame")?));
        Ok(f)
    }

    fn verify(mut f: Fiber, code: i32, stdout: &[u8], stderr: &[u8]) -> TRes {
        for _ in 0..50_000 {
            match f.run(1) {
                Run::OutOfFuel => continue,
                Run::Host { .. } => return Err("unexpected host request".into()),
                Run::Done(r) => {
                    chk(r.exit == code, "status or option mismatch")?;
                    let mut bytes = Vec::new();
                    for (err, expected) in [(false, stdout), (true, stderr)] {
                        f.drain_output(err, 1 << 20, |part| bytes.extend_from_slice(part));
                        chk(bytes == expected, "output mismatch")?;
                        bytes.clear();
                    }
                    return Ok(());
                }
            }
        }
        Err("parser stalled".into())
    }

    fn ready(args: &[&[u8]], check: fn(&Options) -> bool) -> TRes {
        verify(probe(args, &[], check)?, READY, b"", b"")
    }

    #[test]
    fn parse_08_local_exits() -> TRes {
        verify(probe(&[b"--help"], &[], |_| false)?, 0, HELP.as_bytes(), b"")?;
        let missing: &[&[&[u8]]] = &[&[], &[b"-X"], &[b"-o"]];
        for args in missing {
            verify(probe(args, &[], |_| false)?, 2, b"", b"curl: no URL specified\n")?;
        }
        verify(probe(&[b"--bad"], &[], |_| false)?, 1, b"", b"curl: unrecognized option '--bad'\n")?;
        verify(probe(&[b"-Z"], &[], |_| false)?, 1, b"", b"curl: invalid option -- 'Z'\n")
    }

    #[test]
    fn help_precedes_validation_and_value_consumption() -> TRes {
        let help: &[&[&[u8]]] = &[
            &[b"--bad", b"--help"], &[b"-Z", b"--help"], &[b"-d", b"--help", b"h"],
            &[b"-X", b"--help", b"h"], &[b"--max-time", b"--help", b"h"],
            &[b"--max-redirs", b"bad", b"--help"],
        ];
        for args in help {
            verify(probe(args, &[], |_| false)?, 0, HELP.as_bytes(), b"")?;
        }
        verify(probe(&[b"--help=x"], &[], |_| false)?, 1, b"", b"curl: unrecognized option '--help=x'\n")?;
        ready(&[b"--data=--help", b"h"], |o| o.method() == b"POST")
    }

    #[test]
    fn short_value_forms() -> TRes {
        // Each row mirrors a denied-URL probe. Only parser successes reach policy.
        for (flag, long, value, attached) in [
            ('X', "request", "POST", true), ('d', "data", "DATA", true),
            ('u', "user", "user:pass", true), ('A', "user-agent", "agent", true),
            ('e', "referer", "REF", true), ('D', "dump-header", "hdr", true),
            ('b', "cookie", "name=val", true), ('H', "header", "X:A", false),
            ('F', "form", "name=val", false), ('T', "upload-file", "/f", false),
            ('o', "output", "out", false), ('c', "cookie-jar", "jar", false),
            ('w', "write-out", "fmt", false), ('m', "max-time", "5", false),
        ] {
            let err = format!("curl: invalid option -- '{flag}'\n");
            for (form, valid) in [
                (format!("-{flag}{value}"), attached), (format!("-{flag}={value}"), attached),
                (format!("-{flag}s"), attached), (format!("-{flag} {value}"), true),
                (format!("-{flag} -s"), true), (format!("--{long}={value}"), true),
                (format!("-s{flag}{value}"), false), (format!("-s{flag} {value}"), false),
            ] {
                let mut args: Vec<_> = form.split_ascii_whitespace().map(str::as_bytes).collect();
                args.push(b"badurlzz");
                let f = probe(&args, &[], |o| o.url.as_slice() == b"https://badurlzz" && !o.silent)?;
                let (code, stderr) = if valid { (READY, "") } else { (1, err.as_str()) };
                verify(f, code, b"", stderr.as_bytes()).map_err(|e| format!("{form}: {e}"))?;
            }
        }
        verify(probe(&[b"-so"], &[], |_| false)?, 1, b"", b"curl: invalid option -- 'o'\n")?;
        ready(&[b"-XPOST", b"h"], |o| o.method() == b"POST")?;
        ready(&[b"-Xs", b"h"], |o| o.method() == b"s" && !o.silent)
    }

    #[test]
    fn dash_inside_a_bundle_reports_a_double_dash() -> TRes {
        for word in [b"-s-".as_slice(), b"-s--", b"-s--help", b"-G-XPOST"] {
            verify(probe(&[word, b"badurlzz"], &[], |_| false)?, 1, b"", b"curl: unrecognized option '--'\n")?;
        }
        Ok(())
    }

    #[test]
    fn silent_preserves_parse_errors() -> TRes {
        let missing: &[&[&[u8]]] = &[&[b"-s"], &[b"-s", b"-o"]];
        for args in missing {
            verify(probe(args, &[], |_| false)?, 2, b"", b"curl: no URL specified\n")?;
        }
        verify(probe(&[b"-s", b"--bad"], &[], |_| false)?, 1, b"", b"curl: unrecognized option '--bad'\n")?;
        verify(probe(&[b"-s", b"-Z"], &[], |_| false)?, 1, b"", b"curl: invalid option -- 'Z'\n")
    }

    #[test]
    fn lone_dash_is_ignored_as_an_operand() -> TRes {
        verify(probe(&[b"-"], &[], |_| false)?, 2, b"", b"curl: no URL specified\n")?;
        ready(&[b"h", b"-"], |o| o.url.as_slice() == b"https://h")
    }

    #[test]
    fn redirect_count_requires_a_safe_decimal_integer() -> TRes {
        let err = b"curl: option --max-redirs: expected a non-negative integer\n";
        let bad: &[&[&[u8]]] = &[
            &[b"--max-redirs"], &[b"h", b"--max-redirs"], &[b"--max-redirs=", b"h"],
            &[b"--max-redirs", b"bad", b"h"], &[b"-s", b"--max-redirs", b"-1", b"h"],
            &[b"--max-redirs", b"3.7", b"h"], &[b"--max-redirs=+1", b"h"],
            &[b"--max-redirs", b"1", b"--max-redirs", b"abc", b"h"],
            &[b"--max-redirs=1.0", b"h"], &[b"--max-redirs=1e2", b"h"],
            &[b"--max-redirs= 1", b"h"], &[b"--max-redirs=9007199254740992", b"h"],
        ];
        for args in bad {
            verify(probe(args, &[], |_| false)?, 2, b"", err)?;
        }
        ready(&[b"--max-redirs=0", b"h"], |o| o.max_redirects == Some(0))?;
        ready(&[b"--max-redirs=9007199254740991", b"h"], |o| o.max_redirects == Some(u32::MAX))?;
        ready(&[b"--max-redirs=3", b"--max-redirs", b"02", b"h"], |o| o.max_redirects == Some(2))?;
        let mut long = "0".repeat(4096) + "12";
        ready(&[b"--max-redirs", long.as_bytes(), b"h"], |o| o.max_redirects == Some(12))?;
        long.push('x');
        verify(probe(&[b"--max-redirs", long.as_bytes(), b"h"], &[], |_| false)?, 2, b"", err)
    }

    #[test]
    fn parse_08_handoffs() -> TRes {
        ready(&[b"bad"], |o| o.url.as_slice() == b"https://bad" && o.method() == b"GET")?;
        ready(&[b"--max-time", b"bad", b"http://127.0.0.1:47301/v1/ok"], |o| {
            o.url.as_slice() == b"http://127.0.0.1:47301/v1/ok" && o.max_time_ms.is_none()
                && o.follow_redirects && o.max_redirects.is_none()
        })?;
        ready(&[b"-d", b"@missing", b"http://127.0.0.1:47301/v1/echo"], |o| {
            o.url.as_slice() == b"http://127.0.0.1:47301/v1/echo" && o.method() == b"POST"
                && matches!(o.actions.as_slice(), [Action::Data(p)] if o.value(*p) == b"@missing")
        })
    }

    #[test]
    fn request_actions_preserve_values_and_order() -> TRes {
        ready(&[b"-X", b"POST", b"-H", b"x: a", b"-da", b"--header=x: b", b"--data", b"b",
            b"--data-raw", b"@f", b"--data-binary=\x00\xff", b"--data-urlencode", b"k=a b",
            b"-F", b"name=value", b"--request=PATCH", b"host:8443/v1"], |o| {
            o.method() == b"PATCH" && o.url.as_slice() == b"https://host:8443/v1"
                && matches!(o.actions.as_slice(), [
                    Action::Header(a), Action::Data(b), Action::Header(c), Action::Data(d),
                    Action::Raw(e), Action::Binary(f), Action::UrlEncode(g), Action::Form(h)
                ] if o.value(*a) == b"x: a" && o.value(*b) == b"a" && o.value(*c) == b"x: b"
                    && o.value(*d) == b"b" && o.value(*e) == b"@f" && o.value(*f) == b"\x00\xff"
                    && o.value(*g) == b"k=a b" && o.value(*h) == b"name=value")
        })?;
        ready(&[b"-A", b"demo", b"-e", b"ref", b"-b", b"n=blue", b"-u", b"a:b",
            b"-T", b"f", b"http://h"], |o| {
            o.method() == b"PUT" && matches!(o.actions.as_slice(), [
                Action::UserAgent(a), Action::Referer(e), Action::Cookie(b),
                Action::User(u), Action::Upload(t)
            ] if o.value(*a) == b"demo" && o.value(*e) == b"ref" && o.value(*b) == b"n=blue"
                && o.value(*u) == b"a:b" && o.value(*t) == b"f")
        })?;
        ready(&[b"-G", b"--data-urlencode", b"k=a b", b"h"], |o| o.get && o.method() == b"GET")?;
        ready(&[b"--form", b"k=value", b"h"], |o| o.method() == b"POST")
    }

    #[test]
    fn response_actions_and_last_url() -> TRes {
        ready(&[b"http://first", b"-sSfIivL", b"-D", b"-", b"-o", b"body", b"-O",
            b"-c", b"cookies", b"-w", b"%{http_code}", b"HTTPS://last"], |o| {
            o.url.as_slice() == b"HTTPS://last" && o.method() == b"HEAD"
                && o.silent && o.show_error && o.diagnostics() && o.fail && o.include && o.verbose
                && matches!(o.outputs.as_slice(), [
                    Output::DumpHeader(d), Output::File(f), Output::RemoteName,
                    Output::CookieJar(c), Output::WriteOut(w)
                ] if o.value(*d) == b"-" && o.value(*f) == b"body"
                    && o.value(*c) == b"cookies" && o.value(*w) == b"%{http_code}")
        })?;
        ready(&[b"--silent", b"ftp://host"], |o| !o.diagnostics() && o.url.as_slice() == b"ftp://host")
    }

    #[test]
    fn resume_large_values_and_diagnostics() -> TRes {
        let num = String::from("--max-time=") + &"0".repeat(4096) + "1.125";
        let host = vec![b'x'; 8192];
        ready(&[b"-m", b"2", num.as_bytes(), b"--connect-timeout=.5", b"--max-redirs", b"1", &host], |o| {
            o.max_time_ms == Some(1125) && o.connect_timeout_ms == Some(500) && o.max_redirects == Some(1)
                && o.url.strip_prefix(b"https://").is_some_and(|v| v.len() == 8192 && v.iter().all(|&b| b == b'x'))
        })?;
        let bad = String::from("--") + &"z".repeat(8192);
        let err = String::from("curl: unrecognized option '") + &bad + "'\n";
        verify(probe(&[b"-s", bad.as_bytes()], &[], |_| false)?, 1, b"", err.as_bytes())?;
        verify(probe(&[b"-iZ"], &[], |_| false)?, 1, b"", b"curl: invalid option -- 'Z'\n")
    }

    fn limited(mut f: Fiber) -> TRes {
        chk(matches!(f.run(50_000), Run::Done(r) if r.exit == 126
            && r.status == crate::fiber::Status::LimitExceeded), "expected limit")?;
        let mut empty = true;
        f.drain_output(false, 1 << 20, |_| empty = false);
        chk(empty, "partial stdout")
    }

    #[test]
    fn exact_caps_and_one_over() -> TRes {
        let cap = [("maxArrayElements", 2)];
        verify(probe(&[b"-d1", b"-d2", b"-OO", b"h"], &cap, |_| true)?, READY, b"", b"")?;
        limited(probe(&[b"-d1", b"-d2", b"-d3", b"h"], &cap, |_| true)?)?;
        limited(probe(&[b"-OOO", b"h"], &cap, |_| true)?)?;
        let len = HELP.len() as u64;
        verify(probe(&[b"--help"], &[("maxOutputSize", len)], |_| false)?, 0, HELP.as_bytes(), b"")?;
        limited(probe(&[b"--help"], &[("maxOutputSize", len - 1)], |_| false)?)?;
        let cap = [("maxStringLength", 1024)];
        verify(probe(&[&[b'a'; 1016]], &cap, |o| o.url.len() == 1024)?, READY, b"", b"")?;
        limited(probe(&[&[b'a'; 1017]], &cap, |_| true)?)
    }

    #[test]
    fn work_and_cancellation_bound_bundles() -> TRes {
        use crate::fiber::{CancelReason, Status};
        let bundle = String::from("-") + &"i".repeat(10_000);
        let mut f = probe(&[bundle.as_bytes(), b"h"], &[], |_| true)?;
        chk(matches!(f.run(1), Run::OutOfFuel), "yield")?;
        chk(f.cancel(CancelReason::Aborted).status == Status::Aborted, "cancel")?;
        drop(f);
        limited(probe(&[bundle.as_bytes(), b"h"], &[("maxWorkUnits", 100)], |_| true)?)?;
        ready(&[bundle.as_bytes(), b"h"], |o| o.include)
    }
}
