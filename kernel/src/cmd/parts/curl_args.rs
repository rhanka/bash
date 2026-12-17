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
