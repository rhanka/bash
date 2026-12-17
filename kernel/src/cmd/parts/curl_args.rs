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
    word: usize,
    offset: usize,
    last_url: Option<usize>,
    number: Option<(Value, Number, PrintfFloatScan)>,
    copying: bool,
    report: Option<Report>,
}

enum Argument { Request, Action(Action), Output(Output), Number(Number) }
enum Number { Redirects, Total, Connect }
enum Report { Help, Unknown(usize) }
enum Step { More, End, Invalid(Value) }

impl Options {
    fn output(&mut self, action: Output, cap: u64) -> Result<(), Fail> {
        if self.outputs.len() as u64 >= cap { return Err(Fail::Elements); }
        self.outputs.try_push(action)?;
        Ok(())
    }
}

impl Scanner {
    /// Advance by one flag or operand. Never scan a whole bundle or copy an argument.
    fn step(&mut self, opts: &mut Options, cap: u64) -> Result<Step, Fail> {
        let i = self.word;
        let Some(word) = opts.args.get(i).map(KBytes::as_slice) else { return Ok(Step::End) };
        if !word.starts_with(b"-") || word == b"-" {
            self.last_url = Some(i);
            self.word += 1;
            return Ok(Step::More);
        }

        let long = word.starts_with(b"--");
        let start = if long { 0 } else { self.offset.max(1) };
        let len = word.len();
        let end = if long { len } else { start + 1 };
        let flag = word.get(start..end).ok_or(Fail::Arguments)?;
        match flag {
            b"--help" => self.report = Some(Report::Help),
            b"G" | b"--get" => opts.get = true,
            b"I" | b"--head" => opts.head = true,
            b"i" | b"--include" => opts.include = true,
            b"s" | b"--silent" => opts.silent = true,
            b"S" | b"--show-error" => opts.show_error = true,
            b"f" | b"--fail" => opts.fail = true,
            b"L" | b"--location" => opts.follow_redirects = true,
            b"v" | b"--verbose" => opts.verbose = true,
            b"O" | b"--remote-name" => opts.output(Output::RemoteName, cap)?,
            _ => {
                // Only value flags can use '='. Limit the search to the longest name.
                let split = if long {
                    flag.iter().take(b"--connect-timeout=".len()).position(|&b| b == b'=').unwrap_or(end)
                } else { end };
                let key = word.get(start..split).ok_or(Fail::Arguments)?;
                let loc = if split < len { (i, split + usize::from(long)) } else { (i + 1, 0) };
                let action = match key {
                    b"H" | b"--header" => Argument::Action(Action::Header(loc)),
                    b"u" | b"--user" => Argument::Action(Action::User(loc)),
                    b"A" | b"--user-agent" => Argument::Action(Action::UserAgent(loc)),
                    b"e" | b"--referer" => Argument::Action(Action::Referer(loc)),
                    b"b" | b"--cookie" => Argument::Action(Action::Cookie(loc)),
                    b"d" | b"--data" => Argument::Action(Action::Data(loc)),
                    b"--data-raw" => Argument::Action(Action::Raw(loc)),
                    b"--data-binary" => Argument::Action(Action::Binary(loc)),
                    b"--data-urlencode" => Argument::Action(Action::UrlEncode(loc)),
                    b"F" | b"--form" => Argument::Action(Action::Form(loc)),
                    b"T" | b"--upload-file" => Argument::Action(Action::Upload(loc)),
                    b"X" | b"--request" => Argument::Request,
                    b"o" | b"--output" => Argument::Output(Output::File(loc)),
                    b"D" | b"--dump-header" => Argument::Output(Output::DumpHeader(loc)),
                    b"c" | b"--cookie-jar" => Argument::Output(Output::CookieJar(loc)),
                    b"w" | b"--write-out" => Argument::Output(Output::WriteOut(loc)),
                    b"--max-redirs" => Argument::Number(Number::Redirects),
                    b"m" | b"--max-time" => Argument::Number(Number::Total),
                    b"--connect-timeout" => Argument::Number(Number::Connect),
                    _ => return Ok(Step::Invalid((i, start))),
                };
                // A trailing -X or -o still reaches the ordinary missing URL check (08).
                if loc.0 >= opts.args.len() { return Ok(Step::End); }
                match action {
                    Argument::Request => opts.request = Some(loc),
                    Argument::Output(out) => opts.output(out, cap)?,
                    Argument::Number(n) => self.number = Some((loc, n, PrintfFloatScan::default())),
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
