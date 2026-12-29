//! One exec: a resumable VM, its pipe streams and the epoch-checked resource boundary.
#![forbid(unsafe_code)]
use crate::cmd::{CmdCtx, CmdFrame, CmdPoll};
use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, Code};
use crate::limits::{
    self, I_ARRAY_ELEMENTS, I_CALL_DEPTH, I_COMMAND_COUNT, I_EXEC_DEPTH, I_FS_BYTES, I_INPUT_BYTES,
    I_LIVE_BYTES, I_OUTPUT_SIZE, I_SOURCE_BYTES, I_STRING_LENGTH, I_WORK_UNITS,
};
use crate::mem::{
    reserve_scope, Budget, KBox, KBytes, KChunks, KRc, KString, KVec, LimitId, MemError, MemResult,
    TryClone,
};
use crate::shell::{Shell, G_CUSTOM, G_HOST_FS};
use crate::util::{bytes_in, fmt_in, str_in, Env, EnvValue};
use core::{cell::Cell, fmt::Write};

mod arith;
mod array;
mod brace;
mod expand;
mod fdio;
mod fdtab;
mod glob_walk;
pub(crate) mod io;
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) mod sites;
mod param;
#[cfg(test)]
mod param_tests;
#[cfg(test)]
mod subst_tests;
mod prompt;
#[cfg(feature = "sh2")]
#[allow(dead_code)] // no caller until the selector and driver hook of lot BC-4a
mod sh2;
mod split;
mod syntax;
mod trap;
mod vars;
mod vm;
mod words;
mod xform;
use array::{ArrayStore, ShellOpts, ShoptOpts, VarAttrs};
use fdtab::{FdEntry, FdTable, StdinMode};
use trap::Traps;
pub(crate) use expand::BYTE_CHUNK;
pub(crate) fn utf16_len(bytes: &[u8]) -> u64 { syntax::utf16_len(bytes) }
use syntax::Ast;
use vm::{ResolveOutcome, Vm};

/// True for a generated lone-surrogate sentinel window: lead `0xF5` (never a valid UTF-8 lead byte)
/// and two continuation bytes carrying the UTF-16 half (see `compgen::push_lone_surrogate`).
fn is_surrogate_sentinel(window: &[u8]) -> bool {
    matches!(window, [0xF5, b, c] if (b & 0xE0) == 0x80 && (c & 0xC0) == 0x80)
}

/// True when `chunk` holds the sentinel pattern anywhere: the one byte shape whose later text
/// reading could be mistaken for a generated lone-surrogate half.
fn contains_surrogate_sentinel(chunk: &[u8]) -> bool {
    chunk.windows(3).any(is_surrogate_sentinel)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Completed,
    LimitExceeded,
    Aborted,
    Deadline,
}

pub struct ExecResult {
    pub exit: i32,
    pub status: Status,
    pub limit_name: Option<KString>,
    pub env: KRc<Env>,
    pub stdout_bytes: bool,
}

impl TryClone for ExecResult {
    fn try_clone(&self) -> MemResult<Self> {
        Ok(ExecResult {
            exit: self.exit,
            status: self.status,
            limit_name: self.limit_name.try_clone()?,
            env: self.env.try_clone()?,
            stdout_bytes: self.stdout_bytes,
        })
    }
}

pub const COVERAGE_BUF_CAP: usize = 4_096;
pub const TRACE_BUF_CAP: usize = 256;

/// Only the upload length crosses with the request head.
pub struct FetchSettings {
    pub follow_redirects: bool,
    pub max_redirects: Option<u32>,
    pub timeout_ms: u32,
    pub max_response_bytes: u64,
    pub(crate) input_len: u64,
}

pub struct FetchRequest {
    method: KString,
    url: KString,
    headers: KVec<(KBytes, KBytes)>,
    pub settings: FetchSettings,
    upload: KChunks,
    longest: usize,
    wire_bytes: u64,
}

impl FetchRequest {
    pub fn new(method: KString, url: KString, upload: KChunks) -> Self {
        Self {
            longest: method.len().max(url.len()),
            wire_bytes: method.len() as u64 + url.len() as u64,
            headers: KVec::new_in(upload.budget()),
            settings: FetchSettings {
                input_len: upload.len(), follow_redirects: true, max_redirects: None,
                timeout_ms: 30_000, max_response_bytes: 10 << 20,
            },
            method, url, upload,
        }
    }

    /// Called once per header by the producing frame, avoiding a rescan at suspension.
    pub fn header(&mut self, name: KString, value: KBytes) -> MemResult<()> {
        let len = name.len().max(value.len());
        let bytes = 16 + name.len() as u64 + value.len() as u64;
        self.headers.try_push((name.into_bytes(), value))?;
        self.longest = self.longest.max(len);
        self.wire_bytes = self.wire_bytes.saturating_add(bytes);
        Ok(())
    }

    /// Return this request immediately as CmdPoll::Host. The pending fiber owns the upload.
    pub fn stage(self, f: &mut Fiber) -> Result<HostReq, Fail> {
        if self.longest as u64 > f.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        if self.wire_bytes > f.shell.lim.headroom() / 2 {
            return Err(Fail::Mem(MemError::Limit(LimitId::HEADROOM)));
        }
        f.charge_work(self.wire_bytes.saturating_add(self.settings.input_len))?;
        f.burn_ticks(self.wire_bytes.div_ceil(BYTE_CHUNK as u64));
        f.fetch = Some(self.upload);
        f.response_cap = self.settings.max_response_bytes;
        Ok(HostReq::FetchCall {
            method: self.method.into_bytes(), url: self.url.into_bytes(),
            headers: self.headers, settings: self.settings,
        })
    }
}

/// A host request, owned (it leaves the kernel through the adapter).
pub enum HostReq {
    FsBatch {
        mount_id: u32,
        ops: KVec<BatchOp>,
    },
    LazyFile(KBytes),
    Custom {
        name: KBytes,
        args: KVec<KBytes>,
        cwd: KBytes,
        env: KVec<(KRc<KBytes>, EnvValue)>,
        input_len: u64,
    },
    FetchCall {
        method: KBytes,
        url: KBytes,
        headers: KVec<(KBytes, KBytes)>,
        settings: FetchSettings,
    },
    // The test-only __fetch command still constructs the original shorthand.
    #[cfg(feature = "test-commands")]
    Fetch {
        url: KBytes,
    },
    Sleep(u64),
    Clock,
    TraceClock,
    Entropy(u32),
    #[cfg(feature = "split-loader")]
    Module(u32),
}

pub enum Step {
    Done(ExecResult),
    OutOfFuel,
    Host { epoch: u64, req: HostReq },
}

/// A borrowed response head, also used for each hop in wire order.
pub struct ResponseHead<'a> {
    pub status: u16,
    pub status_text: &'a str,
    pub url: &'a str,
    pub headers: &'a dyn BatchList<'a, (&'a str, &'a [u8])>,
}

pub struct FetchResponse<'a> {
    pub head: ResponseHead<'a>,
    pub redirect_chain: &'a dyn BatchList<'a, ResponseHead<'a>>,
}

pub struct NetError<'a> {
    pub code: &'static str,
    pub detail: &'a [u8],
}

/// The driver's answer to a host call, borrowed from the adapter's decoded value.
pub enum Outcome<'a> {
    Fs(&'a dyn BatchList<'a, BatchResult<'a>>),
    Data(&'a [u8]),
    CommandExit(i32),
    Captured(&'a mut KChunks),
    FetchReply(&'a FetchResponse<'a>),
    FetchError(&'a NetError<'a>),
    // The original __fetch probe consumes only the status or code.
    #[cfg(feature = "test-commands")]
    Fetched(u16),
    Clock { wall_ms: i64, monotonic_ns: u64 },
    Completed,
    Denied,
    LimitExceeded(&'a str),
    #[cfg(feature = "test-commands")]
    NetFailed(&'static str),
    Failed(&'a [u8]),
}

pub enum TraceValue {
    Number(f64),
    Text(KBytes),
}

pub struct TraceDetail {
    pub key: KString,
    pub value: TraceValue,
}

pub struct TraceEvent {
    pub category: KString,
    pub name: KString,
    pub duration_ms: f64,
    pub details: KVec<TraceDetail>,
}

/// Exact counter & fuel-apportionment payload for `find` (`summary` + `searchPath`, EVOL Annex D.6).
#[derive(Clone, Copy, Debug, Default)]
pub struct FindTraceStats {
    pub readdir_calls: u64,
    pub stat_calls: u64,
    pub eval_calls: u64,
    pub node_count: u64,
    pub batch_count: u64,
    pub early_prunes: u64,
    /// Fuel units spent in each phase; apportioned across `duration_ms` per EVOL Annex D.6:
    /// `phase_ms = if total_fuel > 0 { duration_ms * (phase_fuel as f64 / total_fuel as f64) } else { 0.0 }`.
    pub readdir_fuel: u64,
    pub stat_fuel: u64,
    pub eval_fuel: u64,
    pub batch_fuel: u64,
    pub total_fuel: u64,
    pub results_found: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CancelReason {
    Aborted,
    Deadline,
    Limit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Chan {
    Stdout,
    StdoutBytes,
    Stderr,
    Body,
}

/// Errors of the stateful calls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallError {
    StaleEpoch,
    BadState,
    Denied,
}
/// Terminal limits and recoverable expansion errors.
#[allow(dead_code)]
#[derive(Debug)]
pub enum Fail {
    Output,
    Input,
    StringLength,
    StreamCap { map: bool, elements: bool },
    /// A redirection target over the 1,024-byte pilot word cap.
    TargetLength,
    /// Open descriptors exceeded `maxFileDescriptors` (L5-3a, §4.4).
    FdLimit(u64),
    SourceDepth(u64),
    EvalDepth { trap: bool, cap: u64 },
    SourceBytes(u64),
    ProgramLimit { name: KBytes, index: usize },
    LexerFatal { line: u32, msg: KBytes },
    Elements,
    Arguments,
    CommandCount,
    CallDepth(KBytes),
    ExecDepth,
    Work,
    LoopLimit(&'static str),
    BraceLimit(u64),
    GlobLimit(u64),
    GlobStarsCap,
    /// A glob walk waits on a host-mount listing (`vm.host_req`); never fatal on a resumable path.
    GlobHost,
    SubstDepth { proc: bool, cap: u64 },
    ProcSubstCap(u64),
    DeferredSyntax(KBytes),
    /// A malformed alias expansion at a non-containing site: exit 2 with stdout
    /// cleared and `bash: syntax error: <msg>` where `<msg>` is the full
    /// `Parse error at L:C: ...` text (review-131-r2 B3).
    SyntaxFatal(KBytes),
    BadSubstitution(KBytes),
    Nounset(KBytes),
    ParamExit(KBytes),
    Arith(KBytes),
    BraceSeq(KBytes),
    Failglob(KBytes),
    AmbiguousRedirect(KBytes),
    IndirectUnset(KBytes),
    Readonly(KBytes),
    /// POSIX-mode special-builtin error (contained by compound bodies, §5.8.6).
    PosixFatal { exit: i32, msg: KBytes },
    /// A construct this sandbox does not run (fails closed, status 1).
    Unsupported(&'static str),
    #[cfg(feature = "split-loader")]
    Protocol,
    /// A limit raised by a command with its own text. `end_fail` writes `bash: <text>\n` to stderr, ends the
    /// exec with exit code 126 and `Status::LimitExceeded`, and reports `limit` as the limit name.
    CmdLimit { text: KBytes, limit: &'static str },
    /// Like `CmdLimit`, without the `"bash: "` prefix (AWK runtime limits, spec L14a §5.8).
    RawLimit { text: KBytes, limit: &'static str },
    Mem(MemError),
}

impl Fail {
    /// True for execution/resource limits (exit 126, `Status::LimitExceeded`), which are
    /// never caught or contained by `[[ ]]`, compound bodies, or arithmetic fallbacks (§4.7).
    pub(crate) fn is_limit(&self) -> bool {
        match self {
            #[cfg(feature = "split-loader")]
            Self::Protocol => false,
            Self::Output
            | Self::Input
            | Self::StringLength
            | Self::StreamCap { .. }
            | Self::TargetLength
            | Self::FdLimit(_)
            | Self::SourceDepth(_)
            | Self::EvalDepth { .. }
            | Self::SourceBytes(_)
            | Self::ProgramLimit { .. }
            | Self::Elements
            | Self::Arguments
            | Self::CommandCount
            | Self::CallDepth(_)
            | Self::ExecDepth
            | Self::Work
            | Self::LoopLimit(_)
            | Self::BraceLimit(_)
            | Self::GlobLimit(_)
            | Self::GlobStarsCap
            | Self::SubstDepth { .. }
            | Self::ProcSubstCap(_)
            | Self::CmdLimit { .. }
            | Self::RawLimit { .. }
            | Self::Mem(_) => true,
            Self::GlobHost
            | Self::SyntaxFatal(_)
            | Self::DeferredSyntax(_)
            | Self::BadSubstitution(_)
            | Self::Nounset(_)
            | Self::ParamExit(_)
            | Self::Arith(_)
            | Self::BraceSeq(_)
            | Self::Failglob(_)
            | Self::AmbiguousRedirect(_)
            | Self::IndirectUnset(_)
            | Self::Readonly(_)
            | Self::PosixFatal { .. }
            | Self::LexerFatal { .. }
            | Self::Unsupported(_) => false,
        }
    }
}

impl From<MemError> for Fail {
    fn from(error: MemError) -> Self {
        Self::Mem(error)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Pending {
    Custom,
    Kernel,
    #[cfg(feature = "split-loader")]
    Module,
    Redirect,
    /// A command-path stat issued by VM dispatch against a host mount.
    ResolveStat,
    /// A host-mount directory listing for a glob walk.
    Glob,
    /// The content of a host-mount file for a `<` redirection.
    RedirRead,
    SourceRead,
    ScriptRead,
    FdRead,
    #[allow(dead_code)]
    Test(u8, u64),
}

#[allow(dead_code)]
pub(crate) enum Flow {
    Next,
    Spin,
    Yield,
    Exit,
    Host(Pending, HostReq),
    Fail(Fail),
}

enum State {
    Ready,
    Spin,
    Pending(Pending),
    Done,
}

/// Small formatting buffer for fixed diagnostics and decimal values.
struct Diagnostic {
    bytes: [u8; 256],
    len: usize,
}

impl Diagnostic {
    fn new() -> Self {
        Self {
            bytes: [0; 256],
            len: 0,
        }
    }
    fn bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or(&[])
    }
    pub(crate) fn push(&mut self, s: &[u8]) {
        let take = s.len().min(self.bytes.len().saturating_sub(self.len));
        for (dst, &src) in self.bytes.get_mut(self.len..).unwrap_or(&mut []).iter_mut().zip(s.iter().take(take)) {
            *dst = src;
        }
        self.len += take;
    }
    #[inline(never)]
    pub(crate) fn push_u64(&mut self, n: u64) {
        let _ = self.write_u64(n);
    }
    #[inline(never)]
    fn write_u64(&mut self, mut n: u64) -> core::fmt::Result {
        let mut tmp = [0u8; 20];
        let mut i = 20usize;
        loop {
            i = i.saturating_sub(1);
            if let Some(slot) = tmp.get_mut(i) {
                *slot = b'0' + (n % 10) as u8;
            }
            n /= 10;
            if n == 0 { break; }
        }
        self.write_bytes(tmp.get(i..).unwrap_or(b"0"))
    }
    fn write_bytes(&mut self, s: &[u8]) -> core::fmt::Result {
        if s.len() > self.bytes.len().saturating_sub(self.len) {
            return Err(core::fmt::Error);
        }
        self.push(s);
        Ok(())
    }
    #[inline(never)]
    fn push_lim(&mut self, prefix: &[u8], n: u64, suffix: &[u8]) {
        self.push(b"bash: ");
        self.push(prefix);
        self.push(b" limit exceeded (");
        self.push_u64(n);
        self.push(suffix);
        self.push(b"\n");
    }
}

impl Write for Diagnostic {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.write_bytes(s.as_bytes())
    }
}

pub(crate) struct SharedWork {
    work: Cell<u64>,
    pub(crate) cmds: Cell<u64>,
}

impl SharedWork {
    pub(crate) fn get(&self) -> u64 { self.work.get() }
    pub(crate) fn set(&self, v: u64) { self.work.set(v); }
}

struct Program {
    #[allow(dead_code)]
    source: KBytes,
    ast: Ast,
    source_name: Option<KRc<KBytes>>,
}

pub struct Fiber {
    pub(crate) shell: KRc<Shell>,
    pub(crate) live: Budget,
    pub(crate) scratch: Budget,
    out_budget: Budget,
    out_cap: u64,
    out_total: u64,
    in_cap: u64,
    stdout: KChunks,
    stdout_bytes: bool,
    stderr: KChunks,
    stderr_tail: KBytes,
    /// Initial source, or source staged for a nested script while `script_mode` is nonzero.
    pub(crate) script: Option<KBytes>,
    pub(crate) script_mode: u8,
    pub(crate) nested_cmd_hit: bool,
    pub(crate) nested_env: Option<Env>,
    pub(crate) nested_deadline: Option<u64>,
    pub(crate) elapsed_ms: u64,
    vm: Vm,
    pub(crate) active: Option<KBox<dyn CmdFrame>>,
    #[cfg(feature = "test-commands")]
    active_test: Option<KBox<testcmd::TestCmdFrame>>,
    overflow: Option<(u64, u64)>,
    raw_script: bool,
    pub(crate) stdin: KChunks,
    input_window: KBytes,
    stdin_total: u64,
    stdin_error: Option<MemError>,
    failed: Option<Fail>,
    pub(crate) env: Env,
    overlay: Env,
    pub(crate) opts: ShellOpts,
    pub(crate) shopt: ShoptOpts,
    pub(crate) arrays: ArrayStore,
    pub(crate) fds: FdTable,
    pub(crate) traps: Traps,
    pub(crate) current_line: u32,
    pub(crate) bash_pid: u32,
    /// `RANDOM=seed` / `SECONDS=n` state: the assigned value (held, so a new assignment is a
    /// new allocation) and the generator state or the virtual time of the assignment.
    /// This fiber's private `/dev/fd` namespace on the volume (`Vfs::set_fd_ns`).
    pub(crate) fd_ns: u32,
    /// Counted by the volume as waiting on a custom command (`Vfs::host_wait`).
    host_wait: core::cell::Cell<bool>,
    pub(crate) dyn_vars: core::cell::RefCell<[Option<(KRc<KBytes>, u64)>; 2]>,
    pub(crate) next_virtual_pid: u32,
    pub(crate) cwd: KBytes,
    /// Directory stack, top first; empty means `[cwd]` (lazily materialised by `dirs`).
    pub(crate) dirs: KVec<KBytes>,
    pub(crate) last_exit: i32,
    last_arg: Option<KRc<KBytes>>,
    params: KVec<KBytes>,
    args: KVec<KBytes>,
    epoch: u64,
    state: State,
    // The single-threaded fiber owns its readiness word across slices.
    #[cfg(feature = "split-loader")]
    modules_ready: u32,
    pub(crate) body: KChunks,
    // Some, even for an empty upload, isolates fd 0 from shell stdin.
    fetch: Option<KChunks>,
    response_cap: u64,
    #[cfg(feature = "test-commands")]
    fs_test_path: KBytes,
    /// Normalized path awaiting its `ResolveStat` outcome (set at emit, taken on resume).
    resolve_want: Option<KBytes>,
    /// A chained host call parked when the fuel slice ran out; re-emitted by `advance`.
    parked: Option<(Pending, HostReq)>,
    /// Full `__write` payload still being appended chunk by chunk (`test-commands` only).
    #[cfg(feature = "test-commands")]
    fs_write_data: Option<KBytes>,
    call_env: Option<Env>,
    fuel: Cell<u64>,
    fuel_credit: Cell<u8>,
    exec_depth: u64,
    pub(crate) work: KRc<SharedWork>,
    result: ExecResult,
    pub(crate) kept: KVec<KBytes>,
    bypass: Option<KString>,
    coverage: KVec<u16>,
    trace: KVec<TraceEvent>,
}

/// Inputs borrowed while creating a fiber.
#[derive(Default)]
pub struct Opts<'a> {
    pub script: &'a [u8],
    pub overflow: Option<(u64, u64)>,
    pub args: &'a [&'a [u8]],
    pub env: &'a [(&'a [u8], &'a [u8], bool)],
    pub replace_env: bool,
    pub cwd: Option<&'a [u8]>,
    pub raw_script: bool,
    pub bypass_custom: Option<&'a str>,
}

impl Drop for Fiber {
    fn drop(&mut self) {
        self.release_frame();
        self.host_unwait();
    }
}

impl Fiber {
    pub fn host_fs_batch(&self, mount_id: u32, ops: KVec<BatchOp>) -> Result<HostReq, Code> {
        if !self.shell.granted(G_HOST_FS) {
            return Err(Code::Permission);
        }
        // One tick per op, best-effort: the slice gate in `resume` decides whether a
        // chained call may continue, but the fuel itself is always accounted here.
        for _ in 0..ops.len() {
            self.tick();
        }
        Ok(HostReq::FsBatch { mount_id, ops })
    }

    pub fn spawn(shell: KRc<Shell>, parent: Option<&Fiber>, o: &Opts<'_>) -> MemResult<Fiber> {
        let cap = shell.lim.vals[I_LIVE_BYTES];
        let live = parent
            .map_or(&shell.live, |p| &p.live)
            .child(limits::id_of_index(I_LIVE_BYTES), cap)?;
        let out_cap = shell.lim.vals[I_OUTPUT_SIZE];
        let out_budget = Budget::root(limits::id_of_index(I_OUTPUT_SIZE), u64::MAX)?;
        let scratch = Budget::root(LimitId::HEADROOM, u64::MAX)?;
        let mut result = ExecResult {
            exit: 0,
            status: Status::Completed,
            limit_name: None,
            stdout_bytes: false,
            env: KRc::try_new_in(Env::new_in(&scratch), &scratch).map_err(|(_, e)| e)?,
        };
        let mut overlay = Env::new_in(&live);
        let exec_depth = parent.map_or(0, |p| p.exec_depth.saturating_add(1));
        let work = match parent {
            Some(p) => p.work.clone(),
            None => KRc::try_new_in(SharedWork { work: Cell::new(0), cmds: Cell::new(0) }, &scratch).map_err(|(_, e)| e)?,
        };
        let mut failed = (exec_depth > shell.lim.vals[I_EXEC_DEPTH]).then_some(Fail::ExecDepth);
        let mut env = Env::new_in(&live);
        let mut cwd = KBytes::new_in(&live);
        let mut args = KVec::new_in(&live);
        let mut script = KBytes::new_in(&live);
        let mut shopt = ShoptOpts::default();
        let mut arrays = ArrayStore::new_in(&live);
        let simple_opts = parent.is_none() && failed.is_none() && !o.replace_env && o.env.is_empty() && o.cwd.is_none()
            && o.args.is_empty() && o.overflow.is_none() && o.script.len() as u64 <= shell.lim.vals[I_SOURCE_BYTES];
        if simple_opts {
            if let Err(e) = (|| -> MemResult<()> {
                env.copy_from(&shell.env)?;
                cwd = bytes_in(&shell.cwd, &live)?;
                script = bytes_in(o.script, &live)?;
                Ok(())
            })() { failed = Some(Fail::Mem(e)); }
        } else {
            Self::spawn_prepare_slow(&shell, o, &live, &mut overlay, &mut env, &mut cwd, &mut args, &mut script, &mut failed)?;
            if let Some(p) = parent {
                if failed.is_none() {
                    if let Err(e) = Self::inherit_parent(p, &live, &mut env, &mut shopt, &mut arrays) {
                        failed = Some(Fail::Mem(e));
                    }
                }
            }
            if failed.is_none() {
                if let Some(initial) = KRc::get_mut(&mut result.env) {
                    if let Err(e) = initial.merge_shared(&env) {
                        failed = Some(Fail::Mem(e));
                    }
                }
            }
        }
        let overflow = if simple_opts { None } else {
            o.overflow.or_else(|| (o.script.len() as u64 > shell.lim.vals[I_SOURCE_BYTES]).then(|| (utf16_len(o.script), o.script.len() as u64)))
        };
        let bypass = o.bypass_custom.map(|b| str_in(b, &scratch)).transpose()?;
        let mut vm = Vm::new(&live);
        vm.initial_env_from_shell = simple_opts;
        Ok(Self {
            in_cap: shell.lim.vals[I_INPUT_BYTES].min(shell.lim.vals[I_STRING_LENGTH]),
            stdout: KChunks::new_in(&out_budget),
            stderr: KChunks::new_in(&out_budget),
            stderr_tail: KBytes::new_in(&scratch),
            stdin: KChunks::new_in(&live),
            input_window: KBytes::new_in(&live),
            body: KChunks::new_in(&live),
            fetch: None,
            response_cap: 0,
            #[cfg(feature = "test-commands")]
            fs_test_path: KBytes::new_in(&scratch),
            resolve_want: None,
            parked: None,
            #[cfg(feature = "test-commands")]
            fs_write_data: None,
            kept: KVec::new_in(&live),
            vm,
            dirs: KVec::new_in(&live),
            params: KVec::new_in(&live),
            last_arg: None,
            coverage: KVec::new_in(&live),
            trace: KVec::new_in(&live),
            opts: ShellOpts::default(),
            shopt,
            arrays,
            fds: FdTable::new_in(&live),
            traps: Traps::new_in(&live),
            current_line: 1,
            bash_pid: shell.process_info.pid,
            dyn_vars: core::cell::RefCell::new([None, None]),
            fd_ns: NEXT_FD_NS.fetch_add(1, core::sync::atomic::Ordering::Relaxed).max(1),
            host_wait: core::cell::Cell::new(false),
            next_virtual_pid: shell.process_info.pid.saturating_add(1),
            shell,
            live,
            scratch,
            out_budget,
            out_cap,
            overflow,
            env,
            overlay,
            cwd,
            bypass,
            args,
            raw_script: o.raw_script,
            script: Some(script),
            script_mode: 0,
            nested_cmd_hit: false,
            nested_env: None,
            nested_deadline: None,
            elapsed_ms: 0,
            active: None,
            #[cfg(feature = "test-commands")]
            active_test: None,
            failed,
            stdout_bytes: false,
            stdin_total: 0,
            stdin_error: None,
            out_total: 0,
            last_exit: 0,
            epoch: 0,
            state: State::Ready,
            #[cfg(feature = "split-loader")]
            modules_ready: 0,
            call_env: None,
            fuel: Cell::new(0),
            fuel_credit: Cell::new(0),
            exec_depth,
            work,
            result,
        })
    }

    pub(crate) fn charge_work(&self, units: u64) -> Result<(), Fail> {
        let next = self.work.get().checked_add(units).ok_or(Fail::Work)?;
        if next > self.shell.lim.vals[I_WORK_UNITS] {
            return Err(Fail::Work);
        }
        self.work.set(next);
        Ok(())
    }

    pub(crate) fn positional_arg(&self, n: u64) -> Option<&[u8]> {
        let idx = usize::try_from(n.checked_sub(1)?).ok()?;
        if let Some(p) = self.params.get(idx) {
            return Some(p.as_slice());
        }
        idx.checked_sub(9).and_then(|t| self.vm.source_tail.get(t)).map(KBytes::as_slice)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn charge_transfer_work(&mut self, units: u64) {
        if let Err(fail) = self.charge_work(units) {
            self.failed.get_or_insert(fail);
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn work_remaining(&self) -> u64 {
        self.shell.lim.vals[I_WORK_UNITS].saturating_sub(self.work.get())
    }

    pub(crate) fn out_len_ok(&self, n: u64) -> bool {
        self.out_total
            .checked_add(n)
            .is_some_and(|total| total <= self.out_cap)
    }

    pub(crate) fn write_out(&mut self, channel: Chan, data: &[u8]) -> Result<(), Fail> {
        let index = usize::from(channel == Chan::Stderr) + 1;
        match &self.fds.std[index] {
            FdEntry::Stdout => {
                if !self.out_len_ok(data.len() as u64) {
                    return Err(Fail::Output);
                }
                self.stdout.try_append(data)?;
                self.out_total += data.len() as u64;
                self.stdout_bytes |= channel == Chan::StdoutBytes;
                Ok(())
            }
            FdEntry::Stderr if channel != Chan::StdoutBytes => {
                if !self.out_len_ok(data.len() as u64) {
                    return Err(Fail::Output);
                }
                self.stderr.try_append(data)?;
                self.out_total += data.len() as u64;
                Ok(())
            }
            _ => self.write_fd_slow(channel, data, false),
        }
    }

    #[cfg(feature = "test-commands")]
    pub(crate) fn fill_out(&mut self, channel: Chan, byte: u8, len: u64) -> Result<(), Fail> {
        if !self.out_len_ok(len) {
            return Err(Fail::Output);
        }
        let block = [byte; 4096];
        let mut left = len;
        while left > 0 {
            let n = left.min(block.len() as u64);
            self.write_out(channel, &block[..n as usize])?;
            left -= n;
        }
        Ok(())
    }

    #[cfg(feature = "test-commands")]
    pub(crate) fn say(
        &mut self,
        channel: Chan,
        format: impl FnOnce(&mut KString) -> core::fmt::Result,
    ) -> Result<(), Fail> {
        let text = fmt_in(&self.live, format)?;
        self.write_out(channel, text.as_str().as_bytes())
    }

    #[cfg(test)]
    pub fn stdout_chunk(&self, max: usize) -> &[u8] {
        first_chunk(&self.stdout, max)
    }
    #[cfg(test)]
    pub fn stdout_consume(&mut self, n: usize) {
        self.drain_output(false, n, |_| {});
    }
    #[cfg(test)]
    pub fn stderr_chunk(&self, max: usize) -> &[u8] {
        if self.stderr.is_empty() {
            &self.stderr_tail[..self.stderr_tail.len().min(max)]
        } else {
            first_chunk(&self.stderr, max)
        }
    }
    #[cfg(test)]
    pub fn stderr_consume(&mut self, n: usize) {
        self.drain_output(true, n, |_| {});
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn output_segment_len(&self, stderr: bool) -> usize {
        if stderr && !self.stderr.is_empty() {
            self.stderr.len() as usize
        } else {
            self.output_len(stderr)
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn output_len(&self, stderr: bool) -> usize {
        if stderr {
            self.stderr.len() as usize + self.stderr_tail.len()
        } else {
            self.stdout.len() as usize
        }
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn drain_output(&mut self, stderr: bool, n: usize, mut sink: impl FnMut(&[u8])) {
        if !stderr {
            self.stdout.drain_front(n, sink);
            return;
        }
        let drained = self.stderr.drain_front(n, &mut sink);
        let tail = (n - drained).min(self.stderr_tail.len());
        sink(self.stderr_tail.get(..tail).unwrap_or(&[]));
        if tail == self.stderr_tail.len() {
            self.stderr_tail = KBytes::new_in(&self.scratch);
        } else if tail != 0 {
            let remain = self.stderr_tail.len().saturating_sub(tail);
            let sl = self.stderr_tail.as_mut_slice();
            for i in 0..remain {
                if let Some(&v) = sl.get(tail + i) {
                    if let Some(d) = sl.get_mut(i) { *d = v; }
                }
            }
            self.stderr_tail.truncate(remain);
        }
    }

    pub fn write_stdin(&mut self, chunk: &[u8], _last: bool) -> Result<(), CallError> {
        if self.is_done() {
            return Err(CallError::BadState);
        }
        self.stdin_total = self.stdin_total.saturating_add(chunk.len() as u64);
        if self.stdin_total > self.in_cap {
            self.failed.get_or_insert(Fail::Input);
            self.stdin.clear();
        } else if self.failed.is_none() && self.stdin_error.is_none() {
            if let Err(e) = self.stdin.try_append(chunk) {
                // A later chunk can still establish that the whole input exceeds
                // the input cap. Keep this storage error separate from spawn failures.
                self.stdin_error = Some(e);
            }
        }
        Ok(())
    }

    fn take_failure(&mut self) -> Option<Fail> {
        self.failed.take().or_else(|| self.stdin_error.take().map(Fail::Mem))
    }

    fn check_call(&self, epoch: u64) -> Result<Pending, CallError> {
        match self.state {
            State::Done => Err(CallError::BadState),
            State::Pending(p) if epoch == self.epoch => Ok(p),
            _ => Err(CallError::StaleEpoch),
        }
    }

    #[inline(always)]
    fn check_call_data(&self, epoch: u64) -> Result<(), CallError> {
        match self.check_call(epoch)? {
            #[cfg(feature = "split-loader")]
            Pending::Module => Err(CallError::BadState),
            _ => Ok(()),
        }
    }

    pub fn read_call_input(&mut self, epoch: u64, fd: u32, max: usize) -> Result<&[u8], CallError> {
        let data = self.call_input_chunk(epoch, fd, max)?;
        self.input_window = bytes_in(data, &self.live).map_err(|_| CallError::Denied)?;
        self.consume_call_input(self.input_window.len());
        Ok(&self.input_window)
    }

    pub(crate) fn call_input_chunk(
        &self,
        epoch: u64,
        fd: u32,
        max: usize,
    ) -> Result<&[u8], CallError> {
        self.check_call_data(epoch)?;
        Ok(if fd == 0 {
            first_chunk(self.fetch.as_ref().unwrap_or(&self.stdin), max.min(1 << 20))
        } else {
            &[]
        })
    }

    pub(crate) fn consume_call_input(&mut self, len: usize) {
        let source = self.fetch.as_mut().unwrap_or(&mut self.stdin);
        source.drain_front(len, |_| {});
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn fail_abi_transfer(&mut self) {
        self.end_fail(Fail::Mem(MemError::Ceiling));
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn stdout_bytes(&self) -> bool {
        self.stdout_bytes
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn coverage_hits(&self, max: usize) -> &[u16] {
        // Never publish hits whose alias reorder is unresolved (B7): the host
        // consumes exactly the returned prefix, so held hits stay unpublished.
        let limit = max.min(self.coverage.len()).min(self.coverage_barrier());
        &self.coverage[..limit]
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn consume_coverage(&mut self, n: usize) {
        let n = n.min(self.coverage.len());
        self.shift_coverage_indices(n);
        if n == 0 {
            return;
        }
        let remain = self.coverage.len().saturating_sub(n);
        let sl = self.coverage.as_mut_slice();
        for i in 0..remain {
            if let Some(&v) = sl.get(n + i) {
                if let Some(d) = sl.get_mut(i) { *d = v; }
            }
        }
        self.coverage.truncate(remain);
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn trace_events(&self, max: usize) -> &[TraceEvent] {
        &self.trace[..self.trace.len().min(max)]
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn consume_trace(&mut self, n: usize) {
        let n = n.min(self.trace.len());
        if n == 0 {
            return;
        }
        let remain = self.trace.len() - n;
        self.trace.as_mut_slice().rotate_left(n);
        self.trace.truncate(remain);
    }

    pub fn coverage_enabled(&self) -> bool {
        self.shell.coverage
    }

    pub fn trace_enabled(&self) -> bool {
        self.shell.trace
    }

    /// True when either observability buffer has reached its slice cap.
    pub fn should_yield_observability(&self) -> bool {
        self.coverage.len() >= COVERAGE_BUF_CAP || self.trace.len() >= TRACE_BUF_CAP
    }

    /// Appends `id` when `shell.coverage` is true; whenever `coverage.len() >= COVERAGE_BUF_CAP`
    /// (`4_096`), zeroes **both** `self.fuel` and `self.fuel_credit` so the next `take_fuel()` or
    /// `tick()` checkpoint yields `Step::OutOfFuel` cleanly between VM opcodes for draining.
    pub(crate) fn hit_coverage_id(&mut self, id: u16) -> Result<(), Fail> {
        if !self.shell.coverage {
            return Ok(());
        }
        self.coverage.try_push(id)?;
        if self.coverage.len() >= COVERAGE_BUF_CAP {
            self.fuel.set(0);
            self.fuel_credit.set(0);
            #[cfg(feature = "bc2")]
            self.bc_yield_for_coverage();
        }
        Ok(())
    }

    /// Looks up `coverage_id(feature)` and delegates to `hit_coverage_id`.
    pub(crate) fn hit_coverage(&mut self, feature: &str) -> Result<(), Fail> {
        if self.shell.coverage {
            if let Some(id) = crate::cmd::coverage_id(feature) {
                self.hit_coverage_id(id)?;
            }
        }
        Ok(())
    }

    /// Appends `event` when `shell.trace` is true; whenever `trace.len() >= TRACE_BUF_CAP` (`256`),
    /// zeroes **both** `self.fuel` and `self.fuel_credit` so the next `take_fuel()` or `tick()`
    /// checkpoint yields `Step::OutOfFuel` cleanly for draining.
    pub(crate) fn push_trace(&mut self, event: TraceEvent) -> Result<(), Fail> {
        if !self.shell.trace {
            return Ok(());
        }
        self.trace.try_push(event)?;
        if self.trace.len() >= TRACE_BUF_CAP {
            self.fuel.set(0);
            self.fuel_credit.set(0);
        }
        Ok(())
    }

    /// Formats and pushes the two `find` trace events (`summary` then `searchPath`) for `raw_search_path`
    /// using `start_ns` and `end_ns` (`duration_ms = (end_ns.saturating_sub(start_ns) as f64) / 1_000_000.0`).
    pub(crate) fn emit_find_trace(
        &mut self,
        raw_search_path: &[u8],
        start_ns: u64,
        end_ns: u64,
        stats: &FindTraceStats,
    ) -> Result<(), Fail> {
        self.emit_find_trace_path(raw_search_path, start_ns, end_ns, stats, true)
    }

    /// Like `emit_find_trace`, with the search path the walk itself displays (§5.3): no `.` default and
    /// no trailing-slash normalisation, the caller already applied `display_of`.
    pub(crate) fn emit_find_trace_exact(
        &mut self,
        search_path: &[u8],
        start_ns: u64,
        end_ns: u64,
        stats: &FindTraceStats,
    ) -> Result<(), Fail> {
        self.emit_find_trace_path(search_path, start_ns, end_ns, stats, false)
    }

    fn emit_find_trace_path(
        &mut self,
        raw_search_path: &[u8],
        start_ns: u64,
        end_ns: u64,
        stats: &FindTraceStats,
        normalise: bool,
    ) -> Result<(), Fail> {
        if !self.shell.trace {
            return Ok(());
        }
        let norm_path = if !normalise {
            raw_search_path
        } else if raw_search_path.is_empty() {
            b".".as_slice()
        } else if raw_search_path.len() > 1 && raw_search_path.ends_with(b"/") {
            &raw_search_path[..raw_search_path.len() - 1]
        } else {
            raw_search_path
        };
        let duration_ms = (end_ns.saturating_sub(start_ns) as f64) / 1_000_000.0;
        let apportion = |f: u64| -> f64 {
            if stats.total_fuel > 0 {
                duration_ms * (f as f64) / (stats.total_fuel as f64)
            } else {
                0.0
            }
        };
        let readdir_ms = apportion(stats.readdir_fuel);
        let stat_ms = apportion(stats.stat_fuel);
        let eval_ms = apportion(stats.eval_fuel);
        let batch_ms = apportion(stats.batch_fuel);
        let other_ms = duration_ms - (readdir_ms + stat_ms + eval_ms + batch_ms);

        let mut summary_details = KVec::with_capacity_in(11, &self.live)?;
        let summary_nums = [
            ("readdirCalls", stats.readdir_calls as f64),
            ("readdirTimeMs", readdir_ms),
            ("statCalls", stats.stat_calls as f64),
            ("statTimeMs", stat_ms),
            ("evalCalls", stats.eval_calls as f64),
            ("evalTimeMs", eval_ms),
            ("nodeCount", stats.node_count as f64),
            ("batchCount", stats.batch_count as f64),
            ("batchTimeMs", batch_ms),
            ("earlyPrunes", stats.early_prunes as f64),
            ("otherTimeMs", other_ms),
        ];
        for (key, value) in summary_nums {
            summary_details.try_push(TraceDetail {
                key: str_in(key, &self.live)?,
                value: TraceValue::Number(value),
            })?;
        }
        let summary = TraceEvent {
            category: str_in("find", &self.live)?,
            name: str_in("summary", &self.live)?,
            duration_ms,
            details: summary_details,
        };

        let mut path_details = KVec::with_capacity_in(2, &self.live)?;
        path_details.try_push(TraceDetail {
            key: str_in("path", &self.live)?,
            value: TraceValue::Text(bytes_in(norm_path, &self.live)?),
        })?;
        path_details.try_push(TraceDetail {
            key: str_in("resultsFound", &self.live)?,
            value: TraceValue::Number(stats.results_found as f64),
        })?;
        let search_path = TraceEvent {
            category: str_in("find", &self.live)?,
            name: str_in("searchPath", &self.live)?,
            duration_ms,
            details: path_details,
        };

        self.push_trace(summary)?;
        self.push_trace(search_path)?;
        Ok(())
    }

    pub fn push_call_data(
        &mut self,
        epoch: u64,
        channel: Chan,
        chunk: &[u8],
    ) -> Result<(), CallError> {
        self.check_call_data(epoch)?;
        if self.fetch.is_some() {
            if channel != Chan::Body || chunk.len() > 1 << 20 {
                return Err(CallError::Denied);
            }
            if self.body.len().saturating_add(chunk.len() as u64) > self.response_cap {
                // The driver maps oversize responses to net-failed before pushing.
                // A direct host violating the stream cap gets a terminal limit.
                self.body.clear();
                self.failed.get_or_insert(Fail::CmdLimit {
                    text: bytes_in(b"maxResponseBytes exceeded", &self.live)
                        .unwrap_or_else(|_| KBytes::new_in(&self.live)),
                    limit: "maxResponseBytes",
                });
            } else if let Err(e) = self.charge_work(chunk.len() as u64) {
                self.failed.get_or_insert(e);
            }
        }
        if self.failed.is_none() {
            let written = match channel {
                Chan::Body => self.body.try_append(chunk).map_err(Fail::Mem),
                c => self.write_out(c, chunk),
            };
            if let Err(f) = written {
                self.failed = Some(f);
            }
        }
        Ok(())
    }

    /// Bears host bytes as UTF-8 Latin-1 scalars, for a chunk holding the sentinel pattern only
    /// (see `write_fd_slow`); ordinary bytes pass through unchanged.
    fn recover_latin1(&self, chunk: &[u8]) -> Result<KBytes, Fail> {
        let mut rec = KBytes::new_in(&self.live);
        for &b in chunk {
            if b < 0x80 {
                rec.try_push(b).map_err(Fail::Mem)?;
            } else {
                // The UTF-8 form of the Latin-1 scalar U+00XX is these two bytes.
                rec.try_extend_from_slice(&[0xC0 | (b >> 6), 0x80 | (b & 0x3F)]).map_err(Fail::Mem)?;
            }
        }
        Ok(rec)
    }

    /// Gives each generated lone-surrogate sentinel of a text chunk its byte form, the UTF-8 `U+FFFD`
    /// that a reference text encoder substitutes for an unpaired half. Raw codec output bypasses
    /// this conversion. A chunk is text when its sentinel-free runs
    /// are valid UTF-8; any other non-UTF-8 byte makes it a byte stream, which passes verbatim so that a
    /// copy of binary content keeps its bytes. `None` means "not text, or no sentinel": no allocation.
    #[inline(never)]
    fn encode_surrogates(&self, chunk: &[u8]) -> Result<Option<KBytes>, Fail> {
        if !chunk.contains(&0xF5) {
            return Ok(None);
        }
        let mut out = KBytes::with_capacity_in(chunk.len(), &self.live).map_err(Fail::Mem)?;
        let mut run = 0;
        for (at, window) in chunk.windows(3).enumerate() {
            if !is_surrogate_sentinel(window) {
                continue;
            }
            let Some(ok) = chunk.get(run..at) else { return Ok(None) };
            if core::str::from_utf8(ok).is_err() {
                return Ok(None);
            }
            out.try_extend_from_slice(ok).map_err(Fail::Mem)?;
            out.try_extend_from_slice(&[0xEF, 0xBF, 0xBD]).map_err(Fail::Mem)?;
            run = at + 3;
        }
        let Some(tail) = chunk.get(run..) else { return Ok(None) };
        if core::str::from_utf8(tail).is_err() {
            return Ok(None);
        }
        out.try_extend_from_slice(tail).map_err(Fail::Mem)?;
        Ok(Some(out))
    }

    pub fn assign_variable(
        &mut self,
        epoch: u64,
        name: &[u8],
        value: &[u8],
        subscript: Option<&[u8]>,
    ) -> Result<(), CallError> {
        self.check_call_data(epoch)?;
        if subscript.is_some() || name.is_empty() || name.contains(&b'=') || readonly(name) {
            return Err(CallError::Denied);
        }
        let exported = self.env.get(name).is_some_and(|e| e.exported);
        if let Err(error) = self.env.set(name, value, exported) {
            self.failed.get_or_insert(Fail::Mem(error));
        }
        Ok(())
    }

    pub fn set_call_env(
        &mut self,
        epoch: u64,
        env: &[(&[u8], &[u8], bool)],
    ) -> Result<(), CallError> {
        self.check_call_data(epoch)?;
        let mut next = Env::new_in(&self.live);
        for &(name, value, exported) in env {
            if let Err(error) = next.set(name, value, exported) {
                self.failed.get_or_insert(Fail::Mem(error));
                return Ok(());
            }
        }
        self.call_env = Some(next);
        Ok(())
    }

    pub fn live_budget(&self) -> &Budget {
        &self.live
    }

    #[cfg(feature = "split-loader")]
    pub(crate) fn modules_ready(&self) -> u32 {
        self.modules_ready
    }

    #[cfg(feature = "split-loader")]
    #[allow(dead_code)] // Called by the private installer in Lot 4b.
    pub(crate) fn mark_modules_installed(&mut self, mask: u32) {
        self.modules_ready |= mask & crate::cmd::MODULE_BITS;
    }

    pub fn run(&mut self, fuel: u64) -> Step {
        #[cfg(feature = "split-loader")]
        if matches!(self.state, State::Pending(Pending::Module)) {
            return Step::OutOfFuel;
        }
        #[cfg(feature = "bc2")]
        if let Some(step) = self.begin_slice(fuel) { return step; }
        self.fuel.set(fuel);
        self.fuel_credit.set(0);
        self.fd_enter();
        let step = self.advance();
        self.fd_leave();
        step
    }

    /// The volume shows this fiber's `/dev/fd` while it runs, and none between slices.
    pub(crate) fn fd_enter(&self) {
        self.shell.root.set_fd_ns(self.fd_ns, self.vm.proc_fds);
    }

    /// Between slices the volume shows no fiber's `/dev/fd`, except to a custom command this
    /// fiber waits on (`rd <(...)` reads through the host API).
    fn fd_leave(&self) {
        let root = &self.shell.root;
        root.set_fd_ns(0, 0);
        if matches!(self.state, State::Pending(Pending::Custom)) {
            root.host_wait(self.fd_ns, self.vm.proc_fds, !self.host_wait.replace(true));
        } else {
            self.host_unwait();
        }
    }

    fn host_unwait(&self) {
        if self.host_wait.replace(false) {
            self.shell.root.host_release(self.fd_ns);
        }
    }

    /// Unlinks the live `/dev/fd/<n>` entries and the namespace (normal end, limit, abort, fatal).
    fn fd_sweep(&mut self) {
        self.fd_enter();
        for fd in 10..64u32 {
            if self.vm.proc_fds & (1u64 << fd) != 0 {
                let mut path = *b"/dev/fd/00";
                path[8] += (fd / 10) as u8;
                path[9] += (fd % 10) as u8;
                let _ = self.shell.root.op(crate::fs::Op::Remove { path: &path, recursive: false, force: true });
            }
        }
        if self.vm.proc_fds != 0 {
            let _ = self.shell.root.op(crate::fs::Op::Remove { path: b"/dev/fd", recursive: true, force: true });
        }
        self.vm.proc_fds = 0;
        self.fd_leave();
    }

    fn take_fuel(&self) -> bool {
        let Some(left) = self.fuel.get().checked_sub(1) else {
            return false;
        };
        self.fuel.set(left);
        self.fuel_credit.set(16);
        true
    }

    /// A stage pays one unit up front. Longer stages spend another unit for
    /// every 16 small operations, including each 256-byte chunk or field.
    pub(crate) fn tick(&self) -> bool {
        // A refused link resolution yields at once so that the next slice reports the work limit.
        if self.shell.root.link_exhausted() || (self.fuel_credit.get() == 0 && !self.take_fuel()) {
            return false;
        }
        self.fuel_credit.set(self.fuel_credit.get() - 1);
        true
    }

    pub(crate) fn burn_ticks(&self, ticks: u64) {
        let credit = self.fuel_credit.get() as u64;
        if ticks <= credit {
            self.fuel_credit.set((credit - ticks) as u8);
        } else {
            let need = ticks - credit;
            let units = need.div_ceil(16);
            let fuel = self.fuel.get();
            if units <= fuel {
                self.fuel.set(fuel - units);
                self.fuel_credit.set((units * 16 - need) as u8);
            } else {
                self.fuel.set(0);
                self.fuel_credit.set(0);
            }
        }
    }

    fn pay_bytes(&self, remaining: &mut usize) -> bool {
        while *remaining > 0 {
            if !self.tick() {
                return false;
            }
            *remaining = remaining.saturating_sub(BYTE_CHUNK);
        }
        true
    }

    /// KMap uses at most five comparisons per node, with at least eight
    /// keys per non-root node. An insertion can traverse the tree twice.
    fn name_work(len: usize, entries: usize, traversals: usize) -> usize {
        let comparisons = entries.checked_ilog2().map_or(0, |l| 5 * (1 + l as usize / 3));
        len.max(1).saturating_mul(1 + traversals * comparisons)
    }

    pub fn resume(&mut self, epoch: u64, outcome: Outcome<'_>) -> Result<Step, CallError> {
        self.resume_charged(epoch, outcome, 0)
    }

    pub(crate) fn resume_charged(&mut self, epoch: u64, outcome: Outcome<'_>, work: u64) -> Result<Step, CallError> {
        self.fd_enter();
        let step = self.resume_inner(epoch, outcome, work);
        self.fd_leave();
        step
    }

    fn resume_inner(&mut self, epoch: u64, outcome: Outcome<'_>, work: u64) -> Result<Step, CallError> {
        let pending = self.check_call(epoch)?;
        #[cfg(feature = "split-loader")]
        if matches!(pending, Pending::Module) || self.vm.launch.is_some() {
            if !matches!(pending, Pending::Module) || work != 0 {
                return Err(CallError::BadState);
            }
            let launch = self.vm.launch.as_ref().ok_or(CallError::BadState)?;
            let unavailable = match outcome {
                Outcome::Completed if launch.required & !self.modules_ready() == 0 => false,
                Outcome::Failed(payload) if payload.is_empty() => true,
                _ => return Err(CallError::BadState),
            };
            if let Some(fail) = self.take_failure() {
                return Ok(self.end_fail(fail));
            }
            if unavailable {
                self.finish_msg(126, Status::Completed, None, true, &[b"bash: command module unavailable\n"]);
                return Ok(self.done_step());
            }
            self.state = State::Ready;
            return Ok(self.advance());
        }
        #[cfg(feature = "bc2")]
        self.check_reply(pending, &outcome)?;
        let fetching = self.fetch.is_some();
        if fetching && !matches!(outcome, Outcome::FetchReply(_) | Outcome::FetchError(_)
            | Outcome::Denied | Outcome::LimitExceeded(_)) {
            return Err(CallError::BadState);
        }
        self.state = State::Ready;
        if fetching {
            self.fetch = None;
            self.response_cap = 0;
            self.input_window = KBytes::new_in(&self.live);
            if !matches!(outcome, Outcome::FetchReply(_)) {
                self.body.clear();
            }
        }
        if let Some(fail) = self.take_failure() {
            return Ok(self.end_fail(fail));
        }
        if let Err(fail) = self.charge_work(work) {
            return Ok(self.end_fail(fail));
        }
        if let Outcome::LimitExceeded(name) = outcome {
            let name = name.get(..name.floor_char_boundary(128)).unwrap_or(name);
            self.finish_msg(
                126,
                Status::LimitExceeded,
                Some(name),
                true,
                &[b"bash: ", name.as_bytes(), b" exceeded\n"],
            );
            return Ok(self.done_step());
        }
        if matches!(pending, Pending::Redirect) {
            self.vm.redirect_reply = Some(io::write_reply(outcome));
            return Ok(self.advance());
        }
        if matches!(pending, Pending::Kernel) {
            let resumed = self.resume_command(Some(outcome));
            // The receiving frame must move any retained chunks out on this poll.
            if fetching { self.body.clear(); }
            return Ok(match resumed {
                Ok(Some(step)) => step,
                Ok(None) => self.advance(),
                Err(fail) => self.end_fail(fail),
            });
        }
        #[cfg(feature = "test-commands")]
        let outcome = if fetching && matches!(outcome, Outcome::Denied) {
            Outcome::NetFailed("access-denied")
        } else { outcome };
        match self.complete(pending, outcome) {
            Ok(Some((next, req))) => {
                // Chained host calls (test-command chunking, resolve retries) must still
                // yield when the fuel slice is spent, instead of chaining without bound.
                if !self.take_fuel() {
                    self.parked = Some((next, req));
                    return Ok(Step::OutOfFuel);
                }
                return Ok(self.host(next, req));
            }
            Ok(None) => {}
            Err(CompleteError::BadOutcome) => {
                self.state = State::Pending(pending);
                return Err(CallError::BadState);
            }
            Err(CompleteError::Fail(f)) => return Ok(self.end_fail(f)),
        }
        self.body.clear();
        self.input_window = KBytes::new_in(&self.live);
        if let Some(env) = self.call_env.take() {
            self.env = env;
        }
        Ok(self.advance())
    }

    fn done_result(&self) -> ExecResult {
        let r = &self.result;
        r.try_clone()
            .or_else(|_| reserve_scope(|| r.try_clone()))
            .unwrap_or_else(|_| ExecResult {
                exit: r.exit,
                status: r.status,
                limit_name: reserve_scope(|| r.limit_name.try_clone()).ok().flatten(),
                env: r.env.clone(),
                stdout_bytes: r.stdout_bytes,
            })
    }

    fn done_step(&self) -> Step {
        Step::Done(self.done_result())
    }

    pub fn is_done(&self) -> bool {
        matches!(self.state, State::Done)
    }

    /// Runs one slice with the volume's link hops charged as work units (one per lookup). A
    /// resolution past the remaining work is refused, and the next slice ends with `Fail::Work`.
    fn advance(&mut self) -> Step {
        let left = self.shell.lim.vals[I_WORK_UNITS].saturating_sub(self.work.get());
        self.shell.root.limit_link_hops(left);
        let step = self.advance_slice();
        let (hops, refused) = self.shell.root.take_link_hops();
        if self.charge_work(hops).is_err() || refused {
            self.failed.get_or_insert(Fail::Work);
        }
        step
    }

    fn advance_slice(&mut self) -> Step {
        match self.state {
            State::Done => return self.done_step(),
            State::Pending(_) | State::Spin => return Step::OutOfFuel,
            State::Ready => {}
        }
        if self.coverage.len() >= COVERAGE_BUF_CAP * 2 || self.trace.len() >= TRACE_BUF_CAP * 2 {
            return Step::OutOfFuel;
        }
        // Re-emit a chained request parked by resume on an exhausted slice.
        if let Some((pending, req)) = self.parked.take() {
            return self.host(pending, req);
        }
        if self.script_mode == 0 {
            if let Some(source) = self.script.take() {
                if let Some(step) = self.prepare(source) {
                    return step;
                }
            }
        }
        if let Some(fail) = self.take_failure() {
            return self.end_fail(fail);
        }
        if self.has_active_cmd() {
            match self.resume_command(None) {
                Ok(Some(step)) => return step,
                Ok(None) => {}
                Err(fail) => return self.end_fail(fail),
            }
        }
        match self.run_vm() {
            Ok(Some(step)) => step,
            Ok(None) => {
                self.finish(self.last_exit, Status::Completed, None, self.vm.early_exit, None);
                self.done_step()
            }
            Err(fail) => self.end_fail(fail),
        }
    }

    #[cfg(feature = "bc2")]
    fn prepare(&mut self, source: KBytes) -> Option<Step> { self.bc_prepare(source) }
    #[cfg(not(feature = "bc2"))]
    fn prepare(&mut self, mut source: KBytes) -> Option<Step> {
        let cap = self.shell.lim.vals[I_SOURCE_BYTES];
        let (units, bytes) = self.overflow.unwrap_or_else(|| (utf16_len(&source), source.len() as u64));
        if units > cap || bytes > cap {
            drop(source);
            return Some(self.finish_prepare_err(0, cap, None));
        }
        if let Some(fail) = self.take_failure() {
            drop(source);
            return Some(self.end_fail(fail));
        }
        let is_blank = self.overflow.is_none() && if source.is_ascii() {
            source.iter().all(|&b| matches!(b, b'\t'..=b'\r' | b' '))
        } else { Self::is_blank_unicode(&source) };
        if is_blank {
            drop(source);
            self.finish_early(0, Status::Completed, None, None);
            return Some(self.done_step());
        }
        let units = if self.overflow.is_none() && !self.raw_script && !(source.is_ascii() && !source.contains(&b'\n') && source.first().is_some_and(|&b| !matches!(b, b'\t'..=b'\r' | b' '))) {
            match syntax::normalize(&source, &self.live) {
                Ok(normalized) => source = normalized,
                Err(e) => {
                    drop(source);
                    return Some(self.end_fail(Fail::Mem(e)));
                }
            }
            utf16_len(&source)
        } else {
            units
        };
        if self.overflow.is_some() || units > 1_000_000 {
            drop(source);
            return Some(self.finish_prepare_err(1, units, None));
        }
        let max_heredoc = limits::index_of("maxHeredocSize").and_then(|i| self.shell.lim.vals.get(i).copied()).unwrap_or(u64::MAX);
        let work_cell = self.work.clone();
        let work_cap = self.shell.lim.vals[I_WORK_UNITS];
        let mut charge = |units: u64| -> Result<(), ()> {
            let next = work_cell.get().checked_add(units).ok_or(())?;
            if next > work_cap { return Err(()); }
            work_cell.set(next);
            Ok(())
        };
        let ast = match Ast::parse(&source, max_heredoc, &self.live, &mut charge) {
            Ok(ast) => ast,
            Err(syntax::Error::Memory(e)) => {
                drop(source);
                return Some(self.end_fail(Fail::Mem(e)));
            }
            Err(syntax::Error::Work) => {
                drop(source);
                return Some(self.end_fail(Fail::Work));
            }
            Err(error) => {
                drop(source);
                return Some(self.finish_prepare_err(2, 0, Some(error)));
            }
        };
        if let Err(e) = self.start_vm(ast.root) {
            drop(ast);
            drop(source);
            return Some(self.end_fail(e));
        }
        match KRc::try_new_in(Program { source, ast, source_name: None }, &self.live) {
            Ok(program) => self.vm.cur = Some(program),
            Err((program, e)) => {
                drop(program);
                return Some(self.end_fail(Fail::Mem(e)));
            }
        }
        None
    }
    fn host(&mut self, pending: Pending, req: HostReq) -> Step {
        #[cfg(feature = "split-loader")]
        if matches!(pending, Pending::Module) || matches!(req, HostReq::Module(_)) {
            // A module wait owns no host-call streams or write reply. Queued writes
            // stay parked in the VM for the normal flush after the launch.
            if !matches!((&pending, &req), (Pending::Module, HostReq::Module(mask)) if *mask != 0)
                || !matches!(self.state, State::Ready)
                || self.vm.launch.is_none()
                || self.has_active_cmd()
                || self.fetch.is_some()
                || !self.body.is_empty()
                || self.call_env.is_some()
                || self.vm.io.host_write_inflight.is_some()
                || self.vm.redirect_reply.is_some()
                || self.parked.is_some()
            {
                return self.end_fail(Fail::Protocol);
            }
            let Some(epoch) = self.epoch.checked_add(1) else {
                return self.end_fail(Fail::Protocol);
            };
            self.epoch = epoch;
            self.state = State::Pending(pending);
            return Step::Host { epoch, req };
        }
        #[cfg(feature = "bc2")]
        if self.bc_spent() {
            self.parked = Some((pending, req));
            return Step::OutOfFuel;
        } else if let Err(fail) = self.arm_request(&req) {
            return self.end_fail(fail);
        }
        #[cfg(feature = "test-commands")]
        let req = if let HostReq::Fetch { url } = req {
            let mut make = || {
                let method = str_in("GET", &self.live)?;
                let url = str_in(core::str::from_utf8(&url).map_err(|_| MemError::Overflow)?, &self.live)?;
                FetchRequest::new(method, url, KChunks::new_in(&self.live)).stage(self)
            };
            match make() {
                Ok(r) => r,
                Err(e) => return self.end_fail(e),
            }
        } else { req };
        if matches!(req, HostReq::FetchCall { .. })
            && (!self.shell.granted(crate::shell::G_NETWORK) || self.fetch.is_none()) {
            self.finish_msg(126, Status::Completed, None, true, &[b"bash: permission denied\n"]);
            return self.done_step();
        }
        self.epoch += 1;
        self.state = State::Pending(pending);
        self.body.clear();
        self.call_env = None;
        Step::Host { epoch: self.epoch, req }
    }

    fn command_poll(&mut self, poll: CmdPoll) -> Option<Step> {
        match poll {
            CmdPoll::Done(code) => { self.last_exit = code; None }
            CmdPoll::Yield => Some(Step::OutOfFuel),
            CmdPoll::Host(req) => Some(self.host(Pending::Kernel, req)),
            // `step_command` parks a request with its frame; a frame that cannot be parked never
            // answers one, so no request reaches this funnel.
            CmdPoll::Request { .. } => None,
        }
    }

    #[inline(never)]
    fn finish_prepare_err(&mut self, kind: u8, n: u64, err: Option<syntax::Error>) -> Step {
        let mut t = Diagnostic::new();
        if kind == 0 {
            t.push_lim(b"script input size", n, b" bytes)");
            self.finish_msg(126, Status::LimitExceeded, Some("maxSourceBytes"), true, &[t.bytes()]);
        } else if kind == 1 {
            t.push(b"bash: syntax error: Parse error at 1:1: ");
            t.push(b"Input too large: ");
            t.push_u64(n);
            t.push(b" bytes exceeds limit of 1000000\n");
            self.finish_msg(2, Status::Completed, None, true, &[t.bytes()]);
        } else if let Some(e) = err {
            self.finish_early(2, Status::Completed, None, Some(format_args!("{e}")));
        }
        self.done_step()
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn spawn_prepare_slow(
        shell: &Shell, o: &Opts<'_>, live: &Budget, overlay: &mut Env, env: &mut Env,
        cwd: &mut KBytes, args: &mut KVec<KBytes>, script: &mut KBytes, failed: &mut Option<Fail>,
    ) -> MemResult<()> {
        if failed.is_none() && o.args.len() as u64 > shell.lim.vals[I_ARRAY_ELEMENTS] {
            *failed = Some(Fail::Arguments);
        }
        for &(name, value, _) in o.env { overlay.set(name, value, syntax::identifier(name))?; }
        if failed.is_some() { return Ok(()); }
        let prepare = (|| -> MemResult<()> {
            if !o.replace_env { env.copy_from(&shell.env)?; }
            env.merge_shared(overlay)?;
            let opt_cwd = o.cwd.filter(|p| !p.is_empty());
            let resolved = opt_cwd
                .filter(|_| !shell.granted(G_HOST_FS) && !o.env.is_empty() && overlay.get(b"PWD").is_none())
                .and_then(|p| shell.root.resolve(&shell.cwd, p).ok())
                .filter(|p| shell.root.stat_normalized(p).is_ok());
            let path = resolved.as_deref().or(opt_cwd).unwrap_or(&shell.cwd);
            if path.starts_with(b"/") { *cwd = bytes_in(path, live)?; } else {
                cwd.try_reserve_exact(shell.cwd.len() + 1 + path.len())?;
                cwd.try_extend_from_slice(shell.cwd.strip_suffix(b"/").unwrap_or(&shell.cwd))?;
                cwd.try_push(b'/')?;
                cwd.try_extend_from_slice(path)?;
            }
            if opt_cwd.is_some() {
                if let Some(pwd) = overlay.get(b"PWD") {
                    let mut pwd = pwd.clone(); pwd.exported = true;
                    env.replace_shared(b"PWD", pwd)?;
                } else { env.set(b"PWD", cwd, true)?; }
            }
            args.try_reserve_exact(o.args.len())?;
            for arg in o.args { args.try_push(bytes_in(arg, live)?)?; }
            if o.overflow.is_none() && o.script.len() as u64 <= shell.lim.vals[I_SOURCE_BYTES] {
                *script = bytes_in(o.script, live)?;
            }
            Ok(())
        })();
        if let Err(e) = prepare { *failed = Some(Fail::Mem(e)); }
        Ok(())
    }

    /// Copies child-fiber inherited state for `ctx.exec` (§5.13.7): `shopt` (+ `BASHOPTS`) and
    /// `VarAttrs::READONLY` flags from `parent`.
    #[inline(never)]
    fn inherit_parent(
        parent: &Fiber, live: &Budget, env: &mut Env, shopt: &mut ShoptOpts, arrays: &mut ArrayStore,
    ) -> MemResult<()> {
        *shopt = parent.shopt;
        if let Some(exported) = env.get(b"BASHOPTS").map(|e| e.exported) {
            let mut buf = KBytes::new_in(live);
            shopt.format_bashopts(&mut buf)?;
            env.set(b"BASHOPTS", &buf, exported)?;
        }
        for (k, v) in parent.arrays.attrs.iter() {
            if v.0 & VarAttrs::READONLY != 0 {
                arrays.set_attr(k, VarAttrs::READONLY, live)?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn is_blank_unicode(source: &[u8]) -> bool {
        !source
            .utf8_chunks()
            .any(|c| !c.invalid().is_empty() || c.valid().chars().any(|c| !syntax::space(c)))
    }

    fn has_active_cmd(&self) -> bool {
        #[cfg(feature = "test-commands")]
        if self.active_test.is_some() {
            return true;
        }
        self.active.is_some()
    }

    /// §4.1: hands the suspended frame's buffers back before the fibre discards a frame it will
    /// never resume again (a reset or a cancellation through `finish`, and the fibre's own drop).
    /// A frame that keeps its buffers in `ManuallyDrop` to stay off the R10 drop-glue count relies
    /// on this.
    #[inline(never)]
    fn release_frame(&mut self) {
        if let Some(frame) = self.active.as_mut() {
            frame.release();
        }
    }

    #[inline(never)]
    fn resume_command(&mut self, outcome: Option<Outcome<'_>>) -> Result<Option<Step>, Fail> {
        #[cfg(feature = "test-commands")]
        if let Some(mut frame) = self.active_test.take() {
            let poll = frame.resume(&mut CmdCtx { fiber: self, xpg_echo: false }, outcome)?;
            if !matches!(poll, CmdPoll::Done(_)) {
                self.active_test = Some(frame);
            }
            return Ok(self.command_poll(poll));
        }
        let Some(frame) = self.active.take() else {
            return Err(Fail::Unsupported("command: missing frame"));
        };
        self.step_command(frame, outcome)
    }

    /// Resumes one command frame. A nested-command request parks the frame on a VM continuation
    /// instead of the active slot; the continuation resumes it with `Outcome::CommandExit`.
    #[inline(never)]
    fn step_command(
        &mut self,
        mut frame: KBox<dyn CmdFrame>,
        outcome: Option<Outcome<'_>>,
    ) -> Result<Option<Step>, Fail> {
        let xpg_echo = self.shopt.xpg_echo;
        let poll = match frame.resume(&mut CmdCtx { fiber: self, xpg_echo }, outcome) {
            Ok(poll) => poll,
            Err(fail) => {
                if self.vm.io.stdin_lease.is_some() { self.unmount_stdin(); }
                self.finish_cmd_io(1);
                return Err(fail);
            }
        };
        match poll {
            CmdPoll::Done(code) => {
                if self.vm.io.stdin_lease.is_some() { self.unmount_stdin(); }
                self.last_exit = self.finish_cmd_io(code);
                if let Some(owner) = self.vm.timeout_owner.take() {
                    self.expire_timeout(owner);
                }
                return Ok(None);
            }
            CmdPoll::Request { argv, stdin } => {
                self.park_request(Some(frame), argv, stdin)?;
                return Ok(None);
            }
            poll => {
                self.active = Some(frame);
                Ok(self.command_poll(poll))
            }
        }
    }

    #[inline(never)]
    fn custom_call(&mut self, name: &[u8], args: KVec<KBytes>) -> Result<Flow, Fail> {
        if !self.shell.granted(G_CUSTOM) {
            self.last_exit = 126;
            self.write_out(Chan::Stderr, b"bash: permission denied\n")?;
            return Ok(Flow::Next);
        }
        if !matches!(self.fds.std[0], FdEntry::Stdin) { self.mount_stdin()?; }
        self.start_cmd_io(fdio::ActiveCmd::Owned(bytes_in(name, &self.live)?));
        Ok(Flow::Host(
            Pending::Custom,
            HostReq::Custom {
                name: bytes_in(name, &self.live)?,
                args,
                cwd: bytes_in(&self.cwd, &self.live)?,
                env: self.env.snapshot()?,
                input_len: self.stdin.len(),
            },
        ))
    }
    #[cfg_attr(feature = "bc2", inline(never))]
    fn complete(&mut self, p: Pending, o: Outcome<'_>) -> Result<Option<(Pending, HostReq)>, CompleteError> {
        match p {
            #[cfg(feature = "split-loader")]
            Pending::Module => return Err(CompleteError::BadOutcome),
            Pending::Custom => {
                if self.vm.io.stdin_lease.is_some() { self.unmount_stdin(); }
                match o {
                    Outcome::CommandExit(n) => self.last_exit = self.finish_cmd_io(n),
                    Outcome::Denied => {
                        self.last_exit = 126;
                        self.finish_cmd_io(126);
                        self.write_out(Chan::Stderr, b"bash: permission denied\n")
                            .map_err(CompleteError::Fail)?;
                    }
                    Outcome::Failed(msg) => {
                        self.last_exit = 1;
                        self.finish_cmd_io(1);
                        self.write_out(Chan::Stderr, msg)
                            .map_err(CompleteError::Fail)?;
                    }
                    _ => return Err(CompleteError::BadOutcome),
                }
            }
            Pending::ResolveStat => return self.complete_resolve(o),
            Pending::Glob => return self.complete_glob(o).map_err(CompleteError::Fail),
            Pending::RedirRead | Pending::SourceRead | Pending::ScriptRead => self.complete_read(o).map_err(CompleteError::Fail)?,
            Pending::FdRead => {
                let result = self.complete_fd_input(o);
                self.vm.stream_limit = result.as_ref().is_err_and(|fail| fail.is_limit());
                return result.map_err(CompleteError::Fail);
            }
            Pending::Kernel | Pending::Redirect => return Err(CompleteError::BadOutcome),
            Pending::Test(code, aux) => {
                #[cfg(feature = "test-commands")]
                let o = match o {
                    Outcome::FetchReply(r) => Outcome::Fetched(r.head.status),
                    Outcome::FetchError(e) => Outcome::NetFailed(e.code),
                    other => other,
                };
                return self.complete_test(code, aux, o);
            }
        }
        Ok(None)
    }

    /// Stores a `ResolveStat` outcome in the stashed dispatch so the VM re-derives
    /// the same path and continues synchronously.
    fn complete_resolve(&mut self, o: Outcome<'_>) -> Result<Option<(Pending, HostReq)>, CompleteError> {
        let outcome = match o {
            Outcome::Fs(list) if list.len() == 1 => match list.at(0) {
                Some(Ok(BatchOk::Info(stat))) => ResolveOutcome::of_stat(stat),
                // An unreadable host path resolves as missing: resolution keeps the
                // kernel's fail-closed 127 / search-continue / registry-fallback shape.
                Some(Err(_)) => ResolveOutcome::Missing,
                _ => return Err(CompleteError::BadOutcome),
            },
            // A revoked mount reads as missing rather than dispatching a command.
            Outcome::Denied => ResolveOutcome::Missing,
            _ => return Err(CompleteError::BadOutcome),
        };
        let want = self.resolve_want.take().ok_or(CompleteError::BadOutcome)?;
        if self.vm.nested_resolve {
            // A nested command word's search is parked on the VM's frame, so the outcome waits for
            // the next slice to pick it up instead of landing in the current command's search.
            self.vm.nested_resolve = false;
            self.vm.nested_cache = Some((want, outcome));
            return Ok(None);
        }
        let simple = self.vm.simple.as_mut().ok_or(CompleteError::BadOutcome)?;
        simple.path.resolve_cache = Some((want, outcome));
        Ok(None)
    }

    #[inline(never)]
    fn end_fail(&mut self, fail: Fail) -> Step {
        let lim = self.shell.lim.vals;
        let mut text = Diagnostic::new();
        let runtime_depth = matches!(fail, Fail::SourceDepth(_) | Fail::EvalDepth { trap: false, .. });
        let label = match fail {
            Fail::Output => {
                text.push(b"bash: ");
                text.push(b"pipeline: total output size exceeded (>");
                text.push_u64(self.out_cap);
                text.push(b" bytes)");
                text.push(b", increase executionLimits.");
                text.push(b"maxOutputSize");
                text.push(b"\n");
                "maxOutputSize"
            }
            Fail::Input => {
                text.push_lim(b"stdin size", self.in_cap, b" bytes)");
                if lim[I_INPUT_BYTES] <= lim[I_STRING_LENGTH] { "maxInputBytes" } else { "maxStringLength" }
            }
            Fail::StringLength => {
                text.push_lim(b"word expansion: string length", lim[I_STRING_LENGTH], b" bytes)");
                "maxStringLength"
            }
            Fail::StreamCap { map, elements } => {
                if elements {
                    text.push_lim(b"mapfile: array element", lim[I_ARRAY_ELEMENTS], b")");
                    "maxArrayElements"
                } else {
                    let prefix = if map { &b"mapfile: string length"[..] } else { b"read: string length" };
                    text.push_lim(prefix, lim[I_STRING_LENGTH], b" bytes)");
                    "maxStringLength"
                }
            }
            Fail::TargetLength => {
                text.push_lim(b"redirection target: length", 1024, b" bytes)");
                "maxStringLength"
            }
            Fail::FdLimit(cap) => {
                text.push(b"bash: ");
                text.push(b"too many open file descriptors (max ");
                text.push_u64(cap);
                text.push(b")\n");
                "maxFileDescriptors"
            }
            Fail::SourceDepth(cap) | Fail::EvalDepth { cap, .. } => {
                text.push(b"bash: ");
                text.push(if matches!(fail, Fail::SourceDepth(_)) { b"source" } else { b"eval" });
                text.push(b": maximum nesting depth (");
                text.push_u64(cap);
                text.push(b") exceeded, increase executionLimits.maxSourceDepth\n");
                "maxSourceDepth"
            }
            Fail::ProgramLimit { name, index } => {
                text.push(b": ");
                if index == array::I_SOURCE_DEPTH {
                    text.push(b"maximum nesting depth (");
                    text.push_u64(lim[index]);
                    text.push(b") exceeded, increase executionLimits.maxSourceDepth\n");
                } else {
                    text.push(if index == I_STRING_LENGTH { b"string length" } else { b"script input size" });
                    text.push(b" limit exceeded (");
                    text.push_u64(lim[index]);
                    text.push(b" bytes)\n");
                }
                self.finish_msg(126, Status::LimitExceeded, Some(limits::name_of(limits::id_of_index(index))), false, &[b"bash: ", &name, text.bytes()]);
                return self.done_step();
            }
            Fail::SourceBytes(cap) => {
                text.push_lim(b"script input size", cap, b" bytes)");
                "maxSourceBytes"
            }
            Fail::LexerFatal { line, msg } => {
                text.push(b"bash: line ");
                text.push_u64(u64::from(line));
                text.push(b": ");
                self.finish_msg(2, Status::Completed, None, false, &[text.bytes(), &msg, b"\n"]);
                return self.done_step();
            }
            Fail::Elements | Fail::Arguments => {
                text.push_lim(
                    if matches!(fail, Fail::Elements) { b"array element" } else { b"expanded argument element" },
                    lim[I_ARRAY_ELEMENTS],
                    b")",
                );
                "maxArrayElements"
            }
            Fail::CommandCount => {
                text.push(b"bash: ");
                text.push(b"too many commands executed (>");
                text.push_u64(lim[I_COMMAND_COUNT]);
                text.push(b")");
                text.push(b", increase executionLimits.");
                text.push(b"maxCommandCount");
                text.push(b"\n");
                "maxCommandCount"
            }
            Fail::CallDepth(func) => {
                let func = core::str::from_utf8(&func).unwrap_or("?");
                let _ = (|| -> core::fmt::Result {
                    text.write_bytes(b"bash: ")?;
                    text.write_bytes(func.as_bytes())?;
                    text.write_bytes(b": maximum recursion depth (")?;
                    text.write_u64(lim[I_CALL_DEPTH])?;
                    text.write_bytes(b") exceeded")?;
                    text.write_bytes(b", increase executionLimits.")?;
                    text.write_bytes(b"maxCallDepth")?;
                    text.write_bytes(b"\n")
                })();
                "maxCallDepth"
            }
            Fail::ExecDepth => {
                text.push(b"bash: ");
                text.push(b"maximum nested execution depth (");
                text.push_u64(lim[I_EXEC_DEPTH]);
                text.push(b") exceeded");
                text.push(b"\n");
                "maxExecDepth"
            }
            Fail::Work => {
                text.push_lim(b"execution: aggregate work", lim[I_WORK_UNITS], b")");
                "maxWorkUnits"
            }
            Fail::LoopLimit(kind) => {
                let cap = limits::index_of("maxLoopIterations").and_then(|i| lim.get(i).copied()).unwrap_or(u64::MAX);
                text.push(b"bash: ");
                text.push(kind.as_bytes());
                text.push(b" loop: too many iterations (");
                text.push_u64(cap);
                text.push(b")");
                text.push(b", increase executionLimits.");
                text.push(b"maxLoopIterations");
                text.push(b"\n");
                "maxLoopIterations"
            }
            Fail::BraceLimit(cap) => {
                text.push_lim(b"brace expansion: brace_operations work", cap, b")");
                "maxBraceExpansionResults"
            }
            Fail::GlobLimit(cap) => {
                text.push_lim(b"Glob operation", cap, b")");
                "maxGlobOperations"
            }
            Fail::GlobStarsCap => {
                text.push(b"bash: ");
                text.push(b"Glob pattern has too many ** segments (max 5)\n");
                "maxGlobOperations"
            }
            Fail::SubstDepth { proc, cap } => {
                text.push(b"bash: ");
                text.push(if proc { b"Process" } else { b"Command" });
                text.push(b" substitution nesting");
                text.push(b" limit exceeded (");
                text.push_u64(cap);
                text.push(b")\n");
                "maxSubstitutionDepth"
            }
            Fail::ProcSubstCap(cap) => {
                text.push_lim(b"Process substitution", cap, b" concurrent)");
                "maxFileDescriptors"
            }
            Fail::Nounset(name) => {
                let name = core::str::from_utf8(&name).unwrap_or("?");
                let _ = self.env.set(b"?", b"1", false);
                self.finish_msg(1, Status::Completed, None, false, &[b"bash: ", name.as_bytes(), b": unbound variable\n"]);
                return self.done_step();
            }
            Fail::BadSubstitution(t) => {
                let t = core::str::from_utf8(&t).unwrap_or("?");
                self.finish_msg(1, Status::Completed, None, true, &[b"bash: ", t.as_bytes(), b": bad substitution\n"]);
                return self.done_step();
            }
            Fail::ParamExit(msg) => {
                let msg = core::str::from_utf8(&msg).unwrap_or("error");
                self.finish_msg(1, Status::Completed, None, true, &[b"bash: ", msg.as_bytes(), b"\n"]);
                return self.done_step();
            }
            Fail::DeferredSyntax(msg) => {
                self.stdout.clear();
                self.out_total = 0;
                let msg = core::str::from_utf8(&msg).unwrap_or("syntax error");
                self.finish_msg(2, Status::Completed, None, true, &[b"bash: syntax error: Parse error at 1:1: ", msg.as_bytes(), b"\n"]);
                return self.done_step();
            }
            Fail::SyntaxFatal(msg) => {
                self.stdout.clear();
                self.out_total = 0;
                let msg = core::str::from_utf8(&msg).unwrap_or("syntax error");
                self.finish_msg(2, Status::Completed, None, true, &[b"bash: syntax error: ", msg.as_bytes(), b"\n"]);
                return self.done_step();
            }
            Fail::Mem(MemError::Limit(id)) if id == limits::id_of_index(I_LIVE_BYTES) => {
                text.push_lim(b"execution: live byte", lim[I_LIVE_BYTES], b" bytes)");
                "maxLiveBytes"
            }
            Fail::Mem(MemError::Limit(id)) if id == limits::id_of_index(I_FS_BYTES) => {
                text.push_lim(b"filesystem size", lim[I_FS_BYTES], b" bytes)");
                "maxFileSystemBytes"
            }
            Fail::Readonly(var) => {
                let var = core::str::from_utf8(&var).unwrap_or("?");
                self.finish_msg(1, Status::Completed, None, true, &[b"bash: ", var.as_bytes(), b": readonly variable\n"]);
                return self.done_step();
            }
            Fail::PosixFatal { exit, msg } => {
                let msg = core::str::from_utf8(&msg).unwrap_or("posix fatal error\n");
                self.finish_msg(exit, Status::Completed, None, false, &[msg.as_bytes()]);
                return self.done_step();
            }
            Fail::Unsupported(msg) => {
                self.finish_msg(1, Status::Completed, None, true, &[b"bash: ", msg.as_bytes(), b"\n"]);
                return self.done_step();
            }
            #[cfg(feature = "split-loader")]
            Fail::Protocol => {
                self.finish_msg(1, Status::Completed, None, true, &[b"bash: internal module protocol error\n"]);
                return self.done_step();
            }
            Fail::GlobHost => {
                self.finish_msg(1, Status::Completed, None, true, &[b"bash: ", b"glob: host mount not supported in this context\n"]);
                return self.done_step();
            }
            Fail::CmdLimit { text: msg, limit } => {
                push_cmd_limit(&mut text, &msg, true);
                limit
            }
            Fail::RawLimit { text: msg, limit } => {
                push_cmd_limit(&mut text, &msg, false);
                limit
            }
            Fail::Mem(MemError::Limit(id)) => limits::name_of(id),
            _ => "memory-ceiling",
        };
        if text.len == 0 {
            text.push(b"bash: ");
            text.push(label.as_bytes());
            text.push(b" exceeded\n");
        }
        self.finish_msg(126, Status::LimitExceeded, Some(label), !runtime_depth && !self.vm.stream_limit, &[text.bytes()]);
        self.done_step()
    }

    #[inline(never)]
    fn finish_msg(&mut self, exit: i32, status: Status, limit: Option<&str>, early: bool, parts: &[&[u8]]) {
        self.finish(exit, status, limit, early, None);
        self.stderr_tail = reserve_scope(|| {
            let mut out = KBytes::new_in(&self.scratch);
            for p in parts {
                if out.try_extend_from_slice(p).is_err() { break; }
            }
            out
        });
    }

    #[inline(never)]
    fn finish_early(
        &mut self,
        exit: i32,
        status: Status,
        limit: Option<&str>,
        diagnostic: Option<core::fmt::Arguments<'_>>,
    ) {
        self.finish(exit, status, limit, true, diagnostic);
    }

    fn finish(
        &mut self,
        exit: i32,
        status: Status,
        limit: Option<&str>,
        early: bool,
        diagnostic: Option<core::fmt::Arguments<'_>>,
    ) {
        if self.vm.proc_fds != 0 {
            self.fd_sweep();
        }
        self.host_unwait();
        if early {
            self.release_parked_stdin();
        } else {
            self.unwind_scopes(exit);
        }
        let initial_env = !early && status == Status::Completed && self.vm.report_initial_env;
        let from_shell = initial_env && self.vm.initial_env_from_shell;
        // An early finish discards the VM (and its alias records) without
        // running `AliasPop`: finalize completed coverage rotations here so
        // the published order does not depend on earlier drains (B7).
        self.finish_coverage_reorders();
        self.vm = Vm::new(&self.live);
        self.fds = FdTable::new_in(&self.live);
        self.traps = Traps::new_in(&self.live);
        self.arrays = ArrayStore::new_in(&self.live);
        self.opts = ShellOpts::default();
        self.shopt = ShoptOpts::default();
        self.script = None;
        self.nested_deadline = None;
        self.release_frame();
        self.active = None;
        #[cfg(feature = "test-commands")]
        {
            self.active_test = None;
        }
        self.stdin.clear();
        self.fetch = None;
        self.response_cap = 0;
        self.body.clear();
        self.resolve_want = None;
        self.parked = None;
        #[cfg(feature = "test-commands")]
        {
            self.fs_write_data = None;
        }
        self.input_window = KBytes::new_in(&self.live);
        self.last_arg = None;
        self.params = KVec::new_in(&self.live);
        self.args = KVec::new_in(&self.live);
        self.kept = KVec::new_in(&self.live);
        self.call_env = None;
        self.stdin_error = None;
        self.failed = None;
        let mut env = core::mem::replace(&mut self.env, Env::new_in(&self.scratch));
        if early || from_shell {
            drop(env);
            env = reserve_scope(|| {
                let mut env = Env::new_in(&self.scratch);
                let _ = env.merge_shared(&self.shell.env);
                let _ = env.merge_shared(&self.overlay);
                env
            });
        }
        self.overlay = Env::new_in(&self.scratch);
        let limit_name = reserve_scope(|| {
            if let Some(message) = diagnostic {
                let mut text = Diagnostic::new();
                self.stderr_tail = if text.write_fmt(message).is_ok() {
                    bytes_in(text.bytes(), &self.scratch)
                        .unwrap_or_else(|_| KBytes::new_in(&self.scratch))
                } else {
                    fmt_in(&self.scratch, |buffer| buffer.write_fmt(message))
                        .map(|s| s.into_bytes())
                        .unwrap_or_else(|_| KBytes::new_in(&self.scratch))
                };
            }
            limit.and_then(|name| str_in(name, &self.scratch).ok())
        });
        self.last_exit = exit;
        if !initial_env || from_shell {
            if let Some(slot) = KRc::get_mut(&mut self.result.env) {
                *slot = env;
            } else if let Ok(replacement) = reserve_scope(|| KRc::try_new_in(env, &self.scratch)) {
                self.result.env = replacement;
            }
        }
        self.result.exit = exit;
        self.result.status = status;
        self.result.limit_name = limit_name;
        self.result.stdout_bytes = self.stdout_bytes;
        self.state = State::Done;
    }

    pub(crate) fn is_readonly(&self, name: &[u8]) -> bool {
        readonly(name) || self.arrays.has_attr(name, VarAttrs::READONLY)
    }

    pub(crate) fn sync_shellopts(&mut self) -> Result<(), Fail> {
        let mut buf = KBytes::new_in(&self.live);
        self.opts.format_shellopts(&mut buf)?;
        let exported = self.env.get(b"SHELLOPTS").is_some_and(|e| e.exported);
        self.env.set(b"SHELLOPTS", &buf, exported)?;
        Ok(())
    }

    pub(crate) fn sync_bashopts(&mut self) -> Result<(), Fail> {
        let mut buf = KBytes::new_in(&self.live);
        self.shopt.format_bashopts(&mut buf)?;
        let exported = self.env.get(b"BASHOPTS").is_some_and(|e| e.exported);
        self.env.set(b"BASHOPTS", &buf, exported)?;
        Ok(())
    }

    pub fn cancel(&mut self, reason: CancelReason) -> ExecResult {
        if !self.is_done() {
            let (status, exit, name) = match reason {
                CancelReason::Aborted => (Status::Aborted, 124, None),
                CancelReason::Deadline => (Status::Deadline, 124, None),
                CancelReason::Limit => (Status::LimitExceeded, 126, Some("limit")),
            };
            self.finish_msg(exit, status, name, true, &[b"bash: ", b"execution aborted\n"]);
        }
        self.done_result()
    }
}

static NEXT_FD_NS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);

#[inline(never)]
fn push_cmd_limit(text: &mut Diagnostic, msg: &[u8], bash_prefix: bool) {
    let msg = core::str::from_utf8(msg).unwrap_or("?");
    let msg = msg.get(..msg.floor_char_boundary(msg.len().min(128))).unwrap_or(msg);
    if bash_prefix {
        text.push(b"bash: ");
    }
    text.push(msg.as_bytes());
    text.push(b"\n");
}

fn first_chunk(buf: &KChunks, max: usize) -> &[u8] {
    let first = buf.chunks().next().unwrap_or_default();
    first.get(..first.len().min(max)).unwrap_or_default()
}

fn readonly(name: &[u8]) -> bool {
    matches!(name, b"SHELLOPTS" | b"BASHOPTS")
}

pub(crate) enum CompleteError {
    BadOutcome,
    Fail(Fail),
}

#[cfg(feature = "test-commands")]
mod testcmd;

mod complete;
mod completion;
mod file_pred;
mod getopts;
mod history;
mod let_builtin;
#[cfg(test)]
mod history_tests;
mod predicate;
mod test_builtin;
mod alias;

#[cfg(not(feature = "test-commands"))]
impl Fiber {
    fn complete_test(
        &mut self,
        _code: u8,
        _aux: u64,
        _o: Outcome<'_>,
    ) -> Result<Option<(Pending, HostReq)>, CompleteError> {
        Err(CompleteError::BadOutcome)
    }
}

#[cfg(test)]
mod tests;

#[cfg(feature = "bc2")]
mod bc2;

#[cfg(test)]
mod fetch_tests {
    use super::*;
    use crate::fs::Vfs;
    use crate::shell::{Config, G_NETWORK};

    fn setup(grants: u8) -> MemResult<Fiber> {
        let ceiling = 1 << 30;
        crate::mem::testing::reset(ceiling);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX)?;
        let root = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30))?, &meta).map_err(|(_, e)| e)?;
        let cfg = Config { grants, overrides: &[("maxStringLength", 32)], ..Config::default() };
        let sh = Shell::create(root, &cfg, ceiling).map_err(|_| MemError::Overflow)?;
        let shell = KRc::try_new_in(sh, &meta).map_err(|(_, e)| e)?;
        Fiber::spawn(shell, None, &Opts::default())
    }

    fn start(f: &mut Fiber, data: &[u8], value: &[u8]) -> MemResult<Step> {
        let b = f.live_budget();
        let mut body = KChunks::new_in(b);
        body.try_append(data)?;
        let mut r = FetchRequest::new(str_in("POST", b)?, str_in("http://x/", b)?, body);
        r.header(str_in("x", b)?, bytes_in(value, b)?)?;
        r.header(str_in("x", b)?, bytes_in(b"second", b)?)?;
        r.settings.max_response_bytes = 2;
        r.settings.follow_redirects = false;
        r.settings.max_redirects = Some(3);
        r.settings.timeout_ms = 42;
        Ok(match r.stage(f) {
            Ok(req) => f.host(Pending::Kernel, req),
            Err(e) => f.end_fail(e),
        })
    }

    #[test]
    fn fetch_requires_network_and_bounds_metadata_before_suspending() -> Result<(), &'static str> {
        for (grant, len, allowed) in [(0, 32, false), (G_NETWORK, 33, false), (G_NETWORK, 32, true)] {
            let mut f = setup(grant).map_err(|_| "spawn")?;
            match start(&mut f, b"hello", &vec![0xff; len]).map_err(|_| "start")? {
                Step::Done(r) if !allowed && r.exit == 126 && f.fetch.is_none() => {}
                Step::Host { req: HostReq::FetchCall { method, url, headers, settings: r }, .. } if allowed &&
                    method.as_slice() == b"POST" && url.as_slice() == b"http://x/" &&
                    r.input_len == 5 && f.fetch.as_ref().is_some_and(|b| b.len() == 5) && !r.follow_redirects &&
                    r.max_redirects == Some(3) && r.timeout_ms == 42 && r.max_response_bytes == 2 &&
                    headers.first().is_some_and(|(_, v)| v.as_slice() == [0xff; 32]) &&
                    headers.last().is_some_and(|(_, v)| v.as_slice() == b"second") => {}
                _ => return Err("unexpected fetch admission or wire fields"),
            }
        }
        Ok(())
    }

    #[test]
    fn fetch_isolates_upload_and_discards_cancelled_bytes() -> Result<(), &'static str> {
        let mut f = setup(G_NETWORK).map_err(|_| "spawn")?;
        f.write_stdin(b"stdin", true).map_err(|_| "stdin")?;
        let Step::Host { epoch, .. } = start(&mut f, b"\0\xffb", b"").map_err(|_| "start")?
            else { return Err("no suspension") };
        if !matches!(f.read_call_input(epoch + 1, 0, 3), Err(CallError::StaleEpoch))
            || !matches!(f.resume(epoch + 1, Outcome::Denied), Err(CallError::StaleEpoch))
            || f.read_call_input(epoch, 1, 3) != Ok(&b""[..])
            || f.read_call_input(epoch, 0, 2) != Ok(&b"\0\xff"[..])
            || f.read_call_input(epoch, 0, 2) != Ok(&b"b"[..])
            || f.read_call_input(epoch, 0, 2) != Ok(&b""[..])
            || first_chunk(&f.stdin, 10) != b"stdin" {
            return Err("wrong upload source or cursor");
        }
        if f.push_call_data(epoch, Chan::Stdout, b"x") != Err(CallError::Denied)
            || f.push_call_data(epoch, Chan::Body, b"ok").is_err()
            || f.cancel(CancelReason::Aborted).exit != 124 || f.fetch.is_some() || !f.body.is_empty()
            || !matches!(f.resume(epoch, Outcome::Denied), Err(CallError::BadState)) {
            return Err("cancel retained fetch state");
        }
        Ok(())
    }

    struct Heads;

    impl<'a> BatchList<'a, (&'a str, &'a [u8])> for Heads {
        fn len(&self) -> usize { 1 }
        fn at(&'a self, i: usize) -> Option<(&'a str, &'a [u8])> {
            (i == 0).then_some(("x", b"\xff"))
        }
    }

    impl<'a> BatchList<'a, ResponseHead<'a>> for Heads {
        fn len(&self) -> usize { 1 }
        fn at(&'a self, i: usize) -> Option<ResponseHead<'a>> {
            (i == 0).then_some(ResponseHead {
                status: 303, status_text: "See Other", url: "/before", headers: self,
            })
        }
    }

    struct Receiver;

    impl CmdFrame for Receiver {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, o: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            let ok = match o {
                Some(Outcome::FetchReply(r)) => {
                    r.head.status == 200 && r.head.status_text == "OK" && r.head.url == "/after"
                        && r.head.headers.at(0) == Some(("x", &b"\xff"[..]))
                        && r.redirect_chain.at(0).is_some_and(|h| h.status == 303 && h.url == "/before")
                        && first_chunk(&ctx.fiber.body, 2) == b"\0\xff"
                }
                Some(Outcome::FetchError(e)) => e.code == "timeout" && e.detail == b"\0late"
                    && ctx.fiber.body.is_empty(),
                _ => false,
            };
            if !ok { return Err(Fail::Unsupported("bad fetch result")); }
            Ok(CmdPoll::Yield)
        }
    }

    #[test]
    fn fetch_resume_borrows_heads_and_releases_each_stream() -> Result<(), &'static str> {
        let mut f = setup(G_NETWORK).map_err(|_| "spawn")?;
        let reply = FetchResponse {
            head: ResponseHead { status: 200, status_text: "OK", url: "/after", headers: &Heads },
            redirect_chain: &Heads,
        };
        let err = NetError { code: "timeout", detail: b"\0late" };
        for (i, outcome) in [Outcome::FetchReply(&reply), Outcome::FetchError(&err),
            Outcome::FetchReply(&reply)].into_iter().enumerate() {
            f.active = Some(crate::cmd::dyn_frame(KBox::try_new_in(Receiver, &f.live).map_err(|_| "frame")?));
            let Step::Host { epoch, .. } = start(&mut f, b"unread", b"value").map_err(|_| "start")?
                else { return Err("no suspension") };
            if !matches!(f.resume(epoch, Outcome::Completed), Err(CallError::BadState))
                || !matches!(f.push_call_data(epoch - 1, Chan::Body, b"x"), Err(CallError::StaleEpoch)) {
                return Err("unexpected epoch or outcome admitted");
            }
            f.push_call_data(epoch, Chan::Body, b"\0\xff").map_err(|_| "push")?;
            if i == 2 { f.push_call_data(epoch, Chan::Body, b"x").map_err(|_| "over cap")?; }
            match f.resume(epoch, outcome) {
                Ok(Step::OutOfFuel) if i < 2 => {}
                Ok(Step::Done(r)) if i == 2 && r.exit == 126 => {}
                _ => return Err("incorrect resume"),
            }
            if !f.body.is_empty() || f.fetch.is_some() || f.read_call_input(epoch, 0, 1).is_ok() {
                return Err("fetch survived resume");
            }
        }
        Ok(())
    }
}
