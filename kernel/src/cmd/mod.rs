//! Registered kernel commands and their resumable execution contract.
use crate::fiber::{Chan, Fail, Fiber, HostReq, Outcome, BYTE_CHUNK};
pub use crate::fiber::{FindTraceStats, TraceDetail, TraceEvent, TraceValue};
use crate::fs::{push_dec, BatchOk, BatchOp, Code, HostKind, HostStat, Kind, Ok_, Op, Stat, Vfs};
use crate::limits::Resolved;
use crate::mem::{Budget, KBox, KBytes, KChunks, KVec, MemError, MemResult};
use crate::util::bytes_in;
use crate::util::Env;

// Share the registered jq core with the format adapters without changing WASM layout.
pub(crate) use cmd_jq::jq_core;
pub(crate) mod sed_core;
pub(crate) mod support;
mod diff {
    pub(crate) mod edit;
    pub(crate) mod input;
    pub(crate) mod render;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CommandKind {
    Standard,
    Network,
}

pub enum CmdPoll {
    Done(i32),
    Yield,
    Host(HostReq),
    /// A same-fiber nested command (L9a-2 §3.1): the VM runs the argv in a child scope and resumes
    /// this frame with one status. The frame is parked on a VM continuation first.
    Request {
        /// Expanded argv; `argv[0]` is the command word and stays verbatim, so nothing is
        /// re-expanded or re-tokenized.
        argv: KVec<KBytes>,
        /// The nested scope's stdin policy (§3.2).
        stdin: NestedStdin,
    },
}

/// The nested scope's stdin policy (§3.2).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NestedStdin {
    /// Reuse the wrapper's effective stream, continuing at its current position.
    Forward,
    /// An empty stream (`find -exec`, `xargs`).
    Empty,
}

pub trait CmdFrame {
    fn resume(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail>;

    /// §4.1: hands the frame's buffers back before the fibre discards it. A frame that owns them
    /// through the ordinary drop glue needs nothing here; one that keeps them in `ManuallyDrop`
    /// to stay off the R10 drop-glue count overrides this, because a fibre that is reset,
    /// cancelled or dropped while the command is suspended never resumes the frame again.
    fn release(&mut self) {}
}

/// Unsizes a boxed frame to `dyn CmdFrame`, so `fiber` stays under `#![forbid(unsafe_code)]`.
pub(crate) fn dyn_frame<T: CmdFrame + 'static>(frame: KBox<T>) -> KBox<dyn CmdFrame> {
    crate::kbox_unsize!(frame, dyn CmdFrame)
}

/// Resumes `frame` once and suspends it boxed unless it is done: the tail
/// every resumable command start would otherwise repeat.
#[inline(never)]
pub(crate) fn finish_frame<T: CmdFrame + 'static>(
    ctx: &mut CmdCtx<'_>,
    mut frame: T,
) -> Result<CmdPoll, Fail> {
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        match KBox::try_new_in(frame, ctx.live_budget()) {
            Ok(boxed) => ctx.suspend(dyn_frame(boxed)),
            // §4.1: the first resume may already have taken stdin, a read cursor or input, and
            // the frame is dropped here instead of reaching `Fiber::active`, so the release hook
            // runs before the limit stops the command.
            Err((mut back, e)) => {
                back.release();
                return Err(Fail::Mem(e));
            }
        }
    }
    Ok(poll)
}

pub struct CommandSpec {
    pub name: &'static str,
    pub kind: CommandKind,
    pub flags: &'static [&'static str],
    pub start: fn(&mut CmdCtx<'_>, KVec<KBytes>) -> Result<CmdPoll, Fail>,
}

pub struct CmdCtx<'a> {
    pub(crate) fiber: &'a mut Fiber,
    pub xpg_echo: bool,
}

impl CmdCtx<'_> {
    pub(crate) fn script_poll(
        &mut self,
        source: Option<KBytes>,
        sh: bool,
        argv: KVec<KBytes>,
    ) -> CmdPoll {
        self.fiber.script = source;
        self.fiber.script_mode = if sh { 2 } else { 1 };
        CmdPoll::Request { argv, stdin: NestedStdin::Forward }
    }
    /// Nested script with empty input and private stdout/stderr for AWK.
    pub(crate) fn capture_script(&mut self, source: KBytes) -> CmdPoll {
        self.fiber.script = Some(source);
        self.fiber.script_mode = 1;
        CmdPoll::Request { argv: KVec::new_in(self.live_budget()), stdin: NestedStdin::Empty }
    }
    pub(crate) fn env_poll(&mut self, env: Env, argv: KVec<KBytes>) -> CmdPoll {
        self.fiber.nested_env = Some(env);
        self.fiber.nested_cmd_hit = true;
        CmdPoll::Request { argv, stdin: NestedStdin::Forward }
    }
    pub(crate) fn timeout_poll(&mut self, duration_ms: u64, argv: KVec<KBytes>) -> CmdPoll {
        self.fiber.nested_deadline = Some(self.fiber.elapsed_ms.wrapping_add(duration_ms));
        CmdPoll::Request { argv, stdin: NestedStdin::Forward }
    }
    pub fn suspend(&mut self, frame: KBox<dyn CmdFrame>) {
        self.fiber.active = Some(frame);
    }
    pub fn stdin(&mut self) -> &mut KChunks {
        &mut self.fiber.stdin
    }
    pub fn stdout(&mut self, data: &[u8]) -> Result<(), Fail> {
        self.fiber.write_out(Chan::Stdout, data)
    }
    pub fn stderr(&mut self, data: &[u8]) -> Result<(), Fail> {
        self.fiber.write_out(Chan::Stderr, data)
    }
    pub fn cwd(&self) -> &[u8] {
        &self.fiber.cwd
    }
    pub fn env(&mut self) -> &mut Env {
        &mut self.fiber.env
    }
    pub fn vfs(&self) -> &Vfs {
        &self.fiber.shell.root
    }
    pub fn limits(&self) -> &Resolved {
        &self.fiber.shell.lim
    }
    pub fn grants(&self) -> u8 {
        self.fiber.shell.grants
    }
    pub fn charge_work(&mut self, units: u64) -> Result<(), Fail> {
        self.fiber.charge_work(units)
    }
    pub fn live_budget(&self) -> &Budget { &self.fiber.live }

    pub fn should_yield(&self) -> bool {
        #[cfg(feature = "bc2")] { self.fiber.bc_spent() }
        #[cfg(not(feature = "bc2"))] { self.fiber.should_yield_observability() || !self.fiber.tick() }
    }
    pub fn coverage_enabled(&self) -> bool {
        self.fiber.coverage_enabled()
    }
    pub fn hit_coverage(&mut self, feature: &str) -> Result<(), Fail> {
        self.fiber.hit_coverage(feature)
    }
    pub fn trace_enabled(&self) -> bool {
        self.fiber.trace_enabled()
    }
    pub fn trace_clock_req(&self) -> Option<HostReq> {
        self.fiber.trace_enabled().then_some(HostReq::TraceClock)
    }
    pub fn emit_trace(&mut self, event: TraceEvent) -> Result<(), Fail> {
        self.fiber.push_trace(event)
    }
    /// The shell's virtual clock in milliseconds (EVOL D9, S11): 0 at shell creation, advanced by
    /// `sleep` and by nothing else a script can observe. The `real-clock` granted path of §5.8 does
    /// not use this value when the host answers.
    pub fn virt_ms(&self) -> u64 { self.fiber.shell.virt_ms.get() }
    pub fn advance_virt_ms(&mut self, ms: u64) {
        self.fiber.shell.virt_ms.set(self.fiber.shell.virt_ms.get().saturating_add(ms));
        self.fiber.elapsed_ms = self.fiber.elapsed_ms.wrapping_add(ms);
    }
    /// The shell's deterministic generator (`Shell::next_random`, the `$RANDOM` xorshift64 on a fixed
    /// seed at shell creation). Draws advance the same sequence `$RANDOM` reads (§5.25).
    pub fn next_random(&self) -> u64 { self.fiber.shell.next_random() }
    pub fn emit_find_trace(
        &mut self,
        raw_search_path: &[u8],
        start_ns: u64,
        end_ns: u64,
        stats: &FindTraceStats,
    ) -> Result<(), Fail> {
        self.fiber.emit_find_trace(raw_search_path, start_ns, end_ns, stats)
    }
    /// The `find` frame variant of `emit_find_trace`: the path is the walk's display root, kept
    /// verbatim (§5.3).
    pub(crate) fn emit_find_trace_exact(
        &mut self,
        search_path: &[u8],
        start_ns: u64,
        end_ns: u64,
        stats: &FindTraceStats,
    ) -> Result<(), Fail> {
        self.fiber.emit_find_trace_exact(search_path, start_ns, end_ns, stats)
    }
}

// ------------------------------------------------------------------------------------- VfsAccess

/// One request of a resumable filesystem access.
enum Req {
    Stat(bool),
    Exists,
    ReadLink,
    RealPath,
    ReadDir(bool),
    Walk(u32, u32),
    Read(u64),
    ReadChunk(u64, u32),
    Write { append: bool, auto_parents: bool, mode: Option<u32>, mtime_ms: Option<i64> },
    Excl(u32, bool),
    Mkdir(bool, Option<u32>),
    Remove(bool, bool),
    Copy(bool),
    Rename,
    Symlink,
    HardLink,
    Chmod(u32),
    Utimes(i64, i64),
}

enum Wait {
    Idle,
    Host,
    /// A stub on this shell's volume or a kernel mount: the host streams the body back.
    Lazy(KBytes),
    /// Metered copy of a streamed lazy body onto the destination volume's budget.
    LazyCopy { token: KBytes, staged: KChunks, off: u64 },
    /// A stub on a kernel volume behind a host mount: published there by the host, then requested again.
    HostLazy,
}

pub enum VfsPoll<T> {
    Pending(CmdPoll),
    Ready(Result<T, Code>),
}

pub enum VfsReply {
    None,
    Flag(bool),
    Info(Stat),
    Path(KBytes),
    Bytes(KChunks),
    Chunk(KBytes, bool),
    Entries(KVec<(KBytes, Kind)>),
    EntriesPlus(KVec<(KBytes, Stat)>),
}

enum AccessMode {
    Plain,
    Metered,
    Redirect,
    /// The path, format, command, report and initial clock occupy a, b, data, report and pos; `next`
    /// resumes a report that yielded and `code` keeps the timed status across that yield.
    Time { format_mode: u8, append: bool, code: i32 },
    /// Retains the child status while a report write is suspended.
    TimeWrite(i32),
}

/// A filesystem operation that runs on the shell's volume, its kernel mounts, its host mounts (in
/// chunks of at most 1 MiB) and unmaterialized lazy files, suspending the command when the host must act.
pub struct VfsAccess {
    req: Req,
    /// The caller path, absolute and normalized.
    a: KBytes,
    /// The second path (or a link's stored target).
    b: KBytes,
    data: KBytes,
    /// The report of a `time` access, rendered in bounded steps.
    report: KBytes,
    out: KChunks,
    pos: u64,
    /// End of the write chunk in flight, or requested read size in metered mode.
    next: u64,
    wait: Wait,
    mode: AccessMode,
}

// The boxed command continuations that use this access share its drop glue.
impl CmdFrame for VfsAccess {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.mode {
            AccessMode::Time { format_mode, append, code } => cmd_time::finish_report(self, ctx, outcome, format_mode, append, code),
            AccessMode::TimeWrite(status) => cmd_time::poll_report_write(self, ctx, outcome, status),
            _ => self.resume_which(ctx, outcome),
        }
    }
}

/// The error of a lazy file the host did not publish: refused, over the cap (`failed("ENOSPC")`), failed.
fn lazy_error(outcome: Option<Outcome<'_>>) -> Code {
    match outcome {
        Some(Outcome::Denied) => Code::Permission,
        Some(Outcome::Failed(b"ENOSPC")) => Code::NoSpace,
        _ => Code::Io,
    }
}

/// Chunk size of local reads, and the bound of one encoded host batch.
const VFS_CHUNK: usize = 1 << 20;
/// Fixed encoded sizes of one host request and one result record, outside their payloads.
const HOST_REQ_FIXED: usize = 72;
const HOST_RES_FIXED: usize = 16;
/// A host read asks for what fits one result record in a 1 MiB batch.
const HOST_READ: usize = VFS_CHUNK - HOST_RES_FIXED;

fn absolute(ctx: &CmdCtx<'_>, path: &[u8]) -> MemResult<KBytes> {
    let p = ctx.vfs().resolve(ctx.cwd(), path).map_err(|_| MemError::Ceiling)?;
    bytes_in(&p, ctx.live_budget())
}

impl VfsAccess {
    fn new(ctx: &CmdCtx<'_>, req: Req, a: &[u8], b: Option<&[u8]>, data: &[u8]) -> MemResult<Self> {
        let budget = ctx.live_budget();
        let b = match (&req, b) {
            (Req::Symlink, Some(t)) => bytes_in(t, budget)?,
            (_, Some(b)) => absolute(ctx, b)?,
            (_, None) => KBytes::new_in(budget),
        };
        Ok(Self { req, a: absolute(ctx, a)?, b, data: bytes_in(data, budget)?, report: KBytes::new_in(budget), out: KChunks::new_in(budget), pos: 0, next: 0, wait: Wait::Idle, mode: AccessMode::Plain })
    }
    pub fn stat(ctx: &CmdCtx<'_>, path: &[u8], follow: bool) -> MemResult<Self> { Self::new(ctx, Req::Stat(follow), path, None, b"") }
    pub fn exists(ctx: &CmdCtx<'_>, path: &[u8]) -> MemResult<Self> { Self::new(ctx, Req::Exists, path, None, b"") }
    pub fn read_link(ctx: &CmdCtx<'_>, path: &[u8]) -> MemResult<Self> { Self::new(ctx, Req::ReadLink, path, None, b"") }
    pub fn real_path(ctx: &CmdCtx<'_>, path: &[u8]) -> MemResult<Self> { Self::new(ctx, Req::RealPath, path, None, b"") }
    pub fn read_dir(ctx: &CmdCtx<'_>, path: &[u8], plus: bool) -> MemResult<Self> { Self::new(ctx, Req::ReadDir(plus), path, None, b"") }
    pub fn walk(ctx: &CmdCtx<'_>, root: &[u8], max_depth: u32, max_entries: u32) -> MemResult<Self> {
        Self::new(ctx, Req::Walk(max_depth, max_entries), root, None, b"")
    }
    pub fn read_all(ctx: &CmdCtx<'_>, path: &[u8], max_bytes: u64) -> MemResult<Self> { Self::new(ctx, Req::Read(max_bytes), path, None, b"") }
    /// Opt-in metered read (spec L14a §4.2): bounds local and host reads to `BYTE_CHUNK`, charges work,
    /// checks `should_yield`, and meters lazy body publication.
    pub fn read_all_metered(ctx: &CmdCtx<'_>, path: &[u8], max_bytes: u64) -> MemResult<Self> {
        let mut access = Self::new(ctx, Req::Read(max_bytes), path, None, b"")?;
        access.mode = AccessMode::Metered;
        Ok(access)
    }
    pub fn read_chunk(ctx: &CmdCtx<'_>, path: &[u8], max_bytes: u64, chunk_len: u32) -> MemResult<Self> {
        Self::new(ctx, Req::ReadChunk(max_bytes, chunk_len), path, None, b"")
    }
    pub fn write_all(
        ctx: &CmdCtx<'_>, path: &[u8], data: &[u8], append: bool, auto_parents: bool, mode: Option<u32>, mtime_ms: Option<i64>,
    ) -> MemResult<Self> {
        Self::new(ctx, Req::Write { append, auto_parents, mode, mtime_ms }, path, None, data)
    }
    pub fn create_exclusive(ctx: &CmdCtx<'_>, path: &[u8], mode: u32, directory: bool) -> MemResult<Self> {
        Self::new(ctx, Req::Excl(mode, directory), path, None, b"")
    }
    pub fn mkdir(ctx: &CmdCtx<'_>, path: &[u8], recursive: bool, mode: Option<u32>) -> MemResult<Self> {
        Self::new(ctx, Req::Mkdir(recursive, mode), path, None, b"")
    }
    pub fn remove(ctx: &CmdCtx<'_>, path: &[u8], recursive: bool, force: bool) -> MemResult<Self> {
        Self::new(ctx, Req::Remove(recursive, force), path, None, b"")
    }
    pub fn copy(ctx: &CmdCtx<'_>, source: &[u8], target: &[u8], recursive: bool) -> MemResult<Self> {
        Self::new(ctx, Req::Copy(recursive), source, Some(target), b"")
    }
    pub fn rename(ctx: &CmdCtx<'_>, source: &[u8], target: &[u8]) -> MemResult<Self> { Self::new(ctx, Req::Rename, source, Some(target), b"") }
    pub fn symlink(ctx: &CmdCtx<'_>, link_target: &[u8], link_path: &[u8]) -> MemResult<Self> {
        Self::new(ctx, Req::Symlink, link_path, Some(link_target), b"")
    }
    pub fn hard_link(ctx: &CmdCtx<'_>, existing_path: &[u8], new_path: &[u8]) -> MemResult<Self> {
        Self::new(ctx, Req::HardLink, existing_path, Some(new_path), b"")
    }
    pub fn chmod(ctx: &CmdCtx<'_>, path: &[u8], mode: u32) -> MemResult<Self> { Self::new(ctx, Req::Chmod(mode), path, None, b"") }
    pub fn utimes(ctx: &CmdCtx<'_>, path: &[u8], atime_ms: i64, mtime_ms: i64) -> MemResult<Self> {
        Self::new(ctx, Req::Utimes(atime_ms, mtime_ms), path, None, b"")
    }
}

impl VfsAccess {
    /// Advances the access: `Pending` carries the host request to forward, whose outcome is passed back.
    pub fn poll(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<VfsPoll<VfsReply>, Fail> {
        match core::mem::replace(&mut self.wait, Wait::Idle) {
            Wait::Lazy(token) => {
                if matches!(self.mode, AccessMode::Metered) && matches!(outcome, Some(Outcome::Completed)) {
                    let len = ctx.fiber.body.len();
                    match ctx.fiber.shell.root.lazy_budget_routed(&token, len) {
                        Ok(vfs_budget) => {
                            self.wait = Wait::LazyCopy { token, staged: KChunks::new_in(&vfs_budget), off: 0 };
                            return self.poll(ctx, None);
                        }
                        Err(c) => {
                            ctx.fiber.body.clear();
                            return Ok(VfsPoll::Ready(Err(c)));
                        }
                    }
                }
                let fiber = &mut *ctx.fiber;
                let r = match outcome {
                    Some(Outcome::Completed) => fiber.shell.root.materialize_routed(&token, &mut fiber.body),
                    o => Err(lazy_error(o)),
                };
                fiber.body.clear();
                if let Err(c) = r {
                    return Ok(VfsPoll::Ready(Err(c)));
                }
            }
            Wait::LazyCopy { token, mut staged, mut off } => {
                if let Some(poll) = self.lazy_copy_step(ctx, token, &mut staged, &mut off)? {
                    return Ok(poll);
                }
            }
            Wait::Host => return self.host_reply(ctx, outcome),
            Wait::HostLazy => {
                if !matches!(outcome, Some(Outcome::Completed)) {
                    return Ok(VfsPoll::Ready(Err(lazy_error(outcome))));
                }
            }
            Wait::Idle => {}
        }
        if matches!(self.mode, AccessMode::Metered) && ctx.should_yield() {
            return Ok(VfsPoll::Pending(CmdPoll::Yield));
        }
        match self.host_request(ctx)? {
            Some(Ok(req)) => {
                self.wait = Wait::Host;
                return Ok(VfsPoll::Pending(CmdPoll::Host(req)));
            }
            Some(Err(code)) => return Ok(VfsPoll::Ready(Err(code))),
            None => {}
        }
        if matches!(self.mode, AccessMode::Metered) {
            if let Req::Read(max) = self.req {
                return self.local_metered(ctx, max);
            }
        }
        let r = self.local(ctx.vfs())?;
        match r {
            Err((Code::Unsupported, token)) if !token.is_empty() => {
                ctx.fiber.body.clear();
                let req = HostReq::LazyFile(bytes_in(&token, ctx.live_budget())?);
                self.wait = Wait::Lazy(token);
                Ok(VfsPoll::Pending(CmdPoll::Host(req)))
            }
            Err((c, _)) => Ok(VfsPoll::Ready(Err(c))),
            Ok(ok) => Ok(VfsPoll::Ready(Ok(self.reply(ok)))),
        }
    }

    #[inline(never)]
    fn lazy_copy_step(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        token: KBytes,
        staged: &mut KChunks,
        off: &mut u64,
    ) -> Result<Option<VfsPoll<VfsReply>>, Fail> {
        let mut buf = [0u8; BYTE_CHUNK];
        loop {
            if ctx.should_yield() {
                let budget = staged.budget().clone();
                let owned = core::mem::replace(staged, KChunks::new_in(&budget));
                self.wait = Wait::LazyCopy { token, staged: owned, off: *off };
                return Ok(Some(VfsPoll::Pending(CmdPoll::Yield)));
            }
            if let Err(e) = ctx.charge_work(1) {
                ctx.fiber.body.clear();
                return Err(e);
            }
            let n = ctx.fiber.body.read_at(*off, &mut buf);
            if n > 0 {
                if staged.try_append(&buf[..n]).is_err() {
                    ctx.fiber.body.clear();
                    return Ok(Some(VfsPoll::Ready(Err(Code::NoSpace))));
                }
                *off = off.saturating_add(n as u64);
            }
            if *off >= ctx.fiber.body.len() || n == 0 {
                ctx.fiber.body.clear();
                if let Err(c) = ctx.fiber.shell.root.commit_lazy_routed(&token, staged) {
                    return Ok(Some(VfsPoll::Ready(Err(c))));
                }
                return Ok(None);
            }
        }
    }

    #[inline(never)]
    fn local_metered(&mut self, ctx: &mut CmdCtx<'_>, max: u64) -> Result<VfsPoll<VfsReply>, Fail> {
        loop {
            if ctx.should_yield() {
                return Ok(VfsPoll::Pending(CmdPoll::Yield));
            }
            ctx.charge_work(1)?;
            let ask = max.saturating_sub(self.pos).saturating_add(1).min(BYTE_CHUNK as u64) as u32;
            match ctx.vfs().op_detailed(Op::ReadFile { path: self.a.as_slice(), offset: self.pos, len: ask }) {
                Ok(Ok_::Data(d)) => {
                    if self.pos.saturating_add(d.len() as u64) > max {
                        return Ok(VfsPoll::Ready(Err(Code::TooLarge)));
                    }
                    self.out.try_append(&d)?;
                    self.pos += d.len() as u64;
                    if d.len() < ask as usize {
                        return Ok(VfsPoll::Ready(Ok(self.reply(Ok_::None))));
                    }
                }
                Ok(_) => return Ok(VfsPoll::Ready(Err(Code::Io))),
                Err((Code::Unsupported, token)) if !token.is_empty() => {
                    ctx.fiber.body.clear();
                    let req = HostReq::LazyFile(bytes_in(&token, ctx.live_budget())?);
                    self.wait = Wait::Lazy(token);
                    return Ok(VfsPoll::Pending(CmdPoll::Host(req)));
                }
                Err((c, _)) => return Ok(VfsPoll::Ready(Err(c))),
            }
        }
    }

    #[inline(never)]
    fn local(&mut self, vfs: &Vfs) -> Result<Result<Ok_, (Code, KBytes)>, Fail> {
        let (a, b) = (self.a.as_slice(), self.b.as_slice());
        let budget = self.out.budget().clone();
        let err = move |c| Err((c, KBytes::new_in(&budget)));
        Ok(match self.req {
            Req::Read(max) | Req::ReadChunk(max, _) => loop {
                let want = match self.req { Req::ReadChunk(_, c) => c.clamp(1, VFS_CHUNK as u32), _ => VFS_CHUNK as u32 };
                match vfs.op_detailed(Op::ReadFile { path: a, offset: self.pos, len: want }) {
                    Ok(Ok_::Data(d)) if d.len() as u64 > max.saturating_sub(self.pos) => break err(Code::TooLarge),
                    Ok(Ok_::Data(d)) => {
                        self.pos = self.pos.saturating_add(d.len() as u64);
                        let done = d.len() < want as usize;
                        if matches!(self.req, Req::ReadChunk(_, _)) {
                            self.next = u64::from(done);
                            break Ok(Ok_::Data(d));
                        }
                        self.out.try_append(&d)?;
                        if done { break Ok(Ok_::None); }
                    }
                    Ok(_) => break err(Code::Io),
                    Err(e) => break Err(e),
                }
            },
            Req::Write { append, auto_parents, mode, mtime_ms } => {
                let parent = &a[..a.iter().rposition(|&c| c == b'/').unwrap_or(0).max(1)];
                if !auto_parents && matches!(vfs.op(Op::Exists(parent)), Ok(Ok_::Flag(false))) {
                    return Ok(err(Code::NotFound));
                }
                // Only explicit whole writes can replace a directory. AWK redirects omit the offset.
                let offset = (!append && !matches!(self.mode, AccessMode::Redirect)).then_some(0);
                vfs.op_detailed(Op::WriteFile { path: a, data: &self.data, offset, truncate: !append, mode, mtime_ms })
            }
            _ => vfs.op_detailed(self.op(a, b)),
        })
    }

    /// A host-mount request for the next step, or `None` when the path is served by the kernel.
    #[inline(never)]
    fn host_request(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<Result<HostReq, Code>>, Fail> {
        let root = ctx.vfs();
        let Some((id, rel)) = root.resolve_host_mount(&self.a) else { return Ok(None) };
        let budget = ctx.live_budget().clone();
        let p = |x: &[u8]| bytes_in(x, &budget);
        let op = match self.req {
            Req::Stat(true) => BatchOp::Stat(p(rel)?),
            Req::Stat(false) => BatchOp::Lstat(p(rel)?),
            Req::Exists => BatchOp::Exists(p(rel)?),
            Req::ReadLink => BatchOp::ReadLink(p(rel)?),
            Req::RealPath => BatchOp::RealPath(p(rel)?),
            Req::ReadDir(false) => BatchOp::ReadDir(p(rel)?),
            Req::ReadDir(true) => BatchOp::ReadDirPlus(p(rel)?),
            Req::Walk(max_depth, max_entries) => BatchOp::Walk { root: p(rel)?, max_depth, max_entries },
            Req::Read(max) | Req::ReadChunk(max, _) => {
                let len = if let Req::ReadChunk(_, c) = self.req {
                    c.clamp(1, HOST_READ as u32)
                } else if matches!(self.mode, AccessMode::Metered) {
                    ctx.charge_work(1)?;
                    let ask = max.saturating_sub(self.pos).saturating_add(1).min(BYTE_CHUNK as u64);
                    self.next = ask;
                    ask as u32
                } else {
                    HOST_READ as u32
                };
                BatchOp::ReadFile { path: p(rel)?, offset: self.pos, len }
            }
            Req::Write { append, mode, mtime_ms, .. } => {
                let start = self.pos as usize;
                let end = (start + VFS_CHUNK - HOST_REQ_FIXED - rel.len()).min(self.data.len());
                self.next = end as u64;
                let offset = if append { None } else { Some(self.pos) };
                BatchOp::WriteFile { path: p(rel)?, data: p(&self.data[start..end])?, offset, truncate: !append && start == 0, mode, mtime_ms }
            }
            Req::Excl(mode, directory) => BatchOp::CreateExclusive { path: p(rel)?, mode, directory },
            Req::Mkdir(recursive, mode) => BatchOp::Mkdir { path: p(rel)?, recursive, mode },
            Req::Remove(recursive, force) => BatchOp::Remove { path: p(rel)?, recursive, force },
            Req::Symlink => BatchOp::Symlink { source: p(&self.b)?, target: p(rel)? },
            Req::Chmod(mode) => BatchOp::Chmod { path: p(rel)?, mode },
            Req::Utimes(atime_ms, mtime_ms) => BatchOp::Utimes { path: p(rel)?, atime_ms, mtime_ms },
            Req::Copy(_) | Req::Rename | Req::HardLink => {
                let target = match root.resolve_host_mount(&self.b) {
                    Some((other, rest)) if other == id => p(rest)?,
                    _ => return Ok(Some(Err(Code::CrossDevice))),
                };
                let source = p(rel)?;
                match self.req {
                    Req::Copy(recursive) => BatchOp::Copy { source, target, recursive },
                    Req::Rename => BatchOp::Rename { source, target },
                    _ => BatchOp::HardLink { source, target },
                }
            }
        };
        let mut ops = KVec::new_in(&budget);
        ops.try_push(op)?;
        Ok(Some(ctx.fiber.host_fs_batch(id, ops)))
    }

    #[inline(never)]
    fn host_reply(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<VfsPoll<VfsReply>, Fail> {
        let first = match outcome {
            Some(Outcome::Fs(list)) if list.len() == 1 => list.at(0),
            Some(Outcome::Denied) => return Ok(VfsPoll::Ready(Err(Code::Permission))),
            _ => None,
        };
        let ok = match first {
            Some(Ok(ok)) => ok,
            // A kernel volume behind a host mount reports a lazy stub by its token (spec 5.4.1): ask the
            // host to publish it, prefixing the mount id that names the responding volume.
            Some(Err((Code::Unsupported, token))) if token.contains(&0) => {
                let mut req = KBytes::new_in(ctx.live_budget());
                let id = ctx.vfs().resolve_host_mount(&self.a).map_or(0, |(id, _)| id);
                push_dec(&mut req, u64::from(id)).map_err(|_| Fail::Mem(MemError::Ceiling))?;
                req.try_push(0)?;
                req.try_extend_from_slice(token)?;
                self.wait = Wait::HostLazy;
                return Ok(VfsPoll::Pending(CmdPoll::Host(HostReq::LazyFile(req))));
            }
            Some(Err((code, _))) => return Ok(VfsPoll::Ready(Err(code))),
            None => return Ok(VfsPoll::Ready(Err(Code::Io))),
        };
        let budget = ctx.live_budget().clone();
        let stat = |s: &HostStat| Stat {
            kind: match s.kind { HostKind::File => Kind::File, HostKind::Directory => Kind::Dir, HostKind::Symlink => Kind::Symlink },
            size: s.size, mode: s.mode, mtime_ms: s.mtime_ms, dev: s.dev, ino: s.ino,
        };
        let reply = match (&self.req, ok) {
            (Req::Read(max) | Req::ReadChunk(max, _), BatchOk::Data(d)) => {
                let want = match self.req {
                    Req::ReadChunk(_, c) => c.clamp(1, HOST_READ as u32) as u64,
                    _ => if matches!(self.mode, AccessMode::Metered) { self.next } else { HOST_READ as u64 },
                };
                // A reply past the requested chunk breaks the per-poll bound the bounded read promises:
                // refuse it before the copy and before the cursor moves.
                if d.len() as u64 > want {
                    return Ok(VfsPoll::Ready(Err(Code::Io)));
                }
                if self.pos.saturating_add(d.len() as u64) > *max {
                    return Ok(VfsPoll::Ready(Err(Code::TooLarge)));
                }
                self.pos = self.pos.saturating_add(d.len() as u64);
                let done = (d.len() as u64) < want;
                if matches!(self.req, Req::ReadChunk(_, _)) {
                    VfsReply::Chunk(bytes_in(d, &budget)?, done)
                } else {
                    self.out.try_append(d)?;
                    if !done { return self.poll(ctx, None); }
                    VfsReply::Bytes(core::mem::replace(&mut self.out, KChunks::new_in(&budget)))
                }
            }
            (Req::Write { .. }, BatchOk::None) => {
                self.pos = self.next;
                if self.pos < self.data.len() as u64 {
                    return self.poll(ctx, None);
                }
                VfsReply::None
            }
            (_, BatchOk::None) => VfsReply::None,
            (_, BatchOk::Flag(f)) => VfsReply::Flag(f),
            (_, BatchOk::Info(s)) => VfsReply::Info(stat(&s)),
            (_, BatchOk::Path(p)) => VfsReply::Path(bytes_in(p, &budget)?),
            (_, BatchOk::Entries(list)) => {
                let mut out = KVec::new_in(&budget);
                for (name, kind) in (0..list.len()).filter_map(|i| list.at(i)) {
                    let kind = match kind { HostKind::File => Kind::File, HostKind::Directory => Kind::Dir, HostKind::Symlink => Kind::Symlink };
                    out.try_push((bytes_in(name, &budget)?, kind))?;
                }
                VfsReply::Entries(out)
            }
            (_, BatchOk::EntriesPlus(list)) => {
                let mut out = KVec::new_in(&budget);
                for (path, s) in (0..list.len()).filter_map(|i| list.at(i)) {
                    out.try_push((bytes_in(path, &budget)?, stat(&s)))?;
                }
                VfsReply::EntriesPlus(out)
            }
            (_, BatchOk::Data(_) | BatchOk::Paths(_)) => return Ok(VfsPoll::Ready(Err(Code::Io))),
        };
        Ok(VfsPoll::Ready(Ok(reply)))
    }

    /// The single operation of every request but chunked reads and writes.
    fn op<'s>(&self, a: &'s [u8], b: &'s [u8]) -> Op<'s> {
        match self.req {
            Req::Stat(true) => Op::Stat(a),
            Req::Stat(false) => Op::Lstat(a),
            Req::Exists => Op::Exists(a),
            Req::ReadLink => Op::ReadLink(a),
            Req::RealPath => Op::RealPath(a),
            Req::ReadDir(false) => Op::ReadDir(a),
            Req::ReadDir(true) => Op::ReadDirPlus(a),
            Req::Walk(max_depth, max_entries) => Op::Walk { root: a, max_depth, max_entries },
            Req::Excl(mode, directory) => Op::CreateExclusive { path: a, mode, directory },
            Req::Mkdir(recursive, mode) => Op::Mkdir { path: a, recursive, mode },
            Req::Remove(recursive, force) => Op::Remove { path: a, recursive, force },
            Req::Copy(recursive) => Op::Copy { source: a, target: b, recursive },
            Req::Rename => Op::Rename { source: a, target: b },
            Req::Symlink => Op::Symlink { source: b, target: a },
            Req::HardLink => Op::HardLink { source: a, target: b },
            Req::Chmod(mode) => Op::Chmod { path: a, mode },
            Req::Utimes(atime_ms, mtime_ms) => Op::Utimes { path: a, atime_ms, mtime_ms },
            Req::Read(_) | Req::ReadChunk(_, _) | Req::Write { .. } => Op::AllPaths,
        }
    }

    fn reply(&mut self, ok: Ok_) -> VfsReply {
        match ok {
            _ if matches!(self.req, Req::Read(_)) => {
                let budget = self.out.budget().clone();
                VfsReply::Bytes(core::mem::replace(&mut self.out, KChunks::new_in(&budget)))
            }
            Ok_::Flag(f) => VfsReply::Flag(f),
            Ok_::Info(s) => VfsReply::Info(s),
            Ok_::Path(p) => VfsReply::Path(p),
            Ok_::Entries(e) => VfsReply::Entries(e),
            Ok_::EntriesPlus(e) => VfsReply::EntriesPlus(e),
            Ok_::Data(d) if matches!(self.req, Req::ReadChunk(_, _)) => VfsReply::Chunk(d, self.next != 0),
            Ok_::None | Ok_::Data(_) | Ok_::Paths(_) => VfsReply::None,
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/registry.rs"));

#[cfg(test)]
mod tests {
    use super::diff::input::tests::fiber_with;
    use super::*;
    use crate::fs::{BatchList, BatchResult};
    use crate::shell::G_HOST_FS;
    use std::{format, string::String};

    #[test]
    fn registry_is_sorted_and_unique() {
        assert!(ALL_COMMANDS
            .windows(2)
            .all(|pair| pair[0].name < pair[1].name));
        let flag_count: usize = ALL_COMMANDS.iter().map(|spec| spec.flags.len()).sum();
        assert_eq!(COVERAGE_FEATURES.len(), 181 + flag_count + 1);
        for (id, feature) in COVERAGE_FEATURES.iter().enumerate() {
            assert_eq!(coverage_id(feature), Some(id as u16));
        }
        assert_eq!(coverage_id("bash:cmd:NoSuchFeature"), None);
    }

    #[test]
    fn read_all_metered_local_mount_host_and_lazy() -> Result<(), String> {
        use crate::fiber::{Fiber, Opts, Status, Step};
        use crate::fs::{BatchList, BatchOk, BatchResult};
        use crate::mem::{KRc, LimitId};
        use crate::shell::{Config, Shell, G_HOST_FS};
        struct DummyList<'a>(&'a [u8]);
        impl<'a> BatchList<'a, BatchResult<'a>> for DummyList<'a> {
            fn len(&self) -> usize { 1 }
            fn at(&self, i: usize) -> Option<BatchResult<'a>> {
                (i == 0).then(|| Ok(BatchOk::Data(self.0)))
            }
        }
        struct Probe { acc: Option<VfsAccess>, out: Option<Result<usize, Code>> }
        impl CmdFrame for Probe {
            fn resume(&mut self, ctx: &mut CmdCtx<'_>, o: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
                let Some(a) = self.acc.as_mut() else { return Ok(CmdPoll::Done(0)); };
                match a.poll(ctx, o)? {
                    VfsPoll::Pending(p) => Ok(p),
                    VfsPoll::Ready(r) => { self.out = Some(r.map(|rep| match rep { VfsReply::Bytes(c) => c.len() as usize, _ => 0 })); Ok(CmdPoll::Done(0)) }
                }
            }
        }
        crate::mem::testing::reset(1 << 30);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| format!("{e:?}"))?;
        let sub = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| format!("{e:?}"))?, &meta).map_err(|(_, e)| format!("{e:?}"))?;
        let payload = [b'x'; 700];
        sub.op(Op::WriteFile { path: b"/m.txt", data: &payload, offset: Some(0), truncate: true, mode: None, mtime_ms: None }).map_err(|e| format!("{e:?}"))?;
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| format!("{e:?}"))?, &meta).map_err(|(_, e)| format!("{e:?}"))?;
        vfs.op(Op::WriteFile { path: b"/a.txt", data: &payload, offset: Some(0), truncate: true, mode: None, mtime_ms: None }).map_err(|e| format!("{e:?}"))?;
        vfs.op(Op::WriteLazy { path: b"/lz.txt", mode: 0o644, mtime_ms: None }).map_err(|e| format!("{e:?}"))?;
        vfs.mount_vfs(b"/mnt", sub).map_err(|e| format!("{e:?}"))?;
        vfs.mount_host(b"/host", 1).map_err(|e| format!("{e:?}"))?;
        let cfg = Config { profile: 1, overrides: &[], grants: G_HOST_FS, ..Config::default() };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, 1 << 30).map_err(|e| format!("{e:?}"))?, &meta).map_err(|(_, e)| format!("{e:?}"))?;
        let run_case = |path: &[u8], max: u64, fuel: u64, lazy: Option<&[u8]>, chunks: &[&[u8]]| -> Result<(Option<Result<usize, Code>>, usize), String> {
            let mut f = Fiber::spawn(sh.clone(), None, &Opts { script: b":", ..Opts::default() }).map_err(|e| format!("{e:?}"))?;
            let acc = VfsAccess::read_all_metered(&CmdCtx { fiber: &mut f, xpg_echo: false }, path, max).map_err(|e| format!("{e:?}"))?;
            let out_rc = KRc::try_new_in(core::cell::Cell::new(None), &meta).map_err(|(_, e)| format!("{e:?}"))?;
            struct Shared { p: Probe, out: KRc<core::cell::Cell<Option<Result<usize, Code>>>> }
            impl CmdFrame for Shared {
                fn resume(&mut self, ctx: &mut CmdCtx<'_>, o: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
                    let r = self.p.resume(ctx, o)?;
                    if let Some(v) = self.p.out.take() { self.out.set(Some(v)); }
                    Ok(r)
                }
            }
            f.active = Some(dyn_frame(KBox::try_new_in(Shared { p: Probe { acc: Some(acc), out: None }, out: out_rc.clone() }, f.live_budget()).map_err(|(_, e)| format!("{e:?}"))?));
            let (mut yields, mut hi, mut step) = (0usize, 0usize, f.run(fuel));
            loop {
                match step {
                    Step::OutOfFuel => { yields += 1; step = f.run(fuel); }
                    Step::Done(_) => return Ok((out_rc.get(), yields)),
                    Step::Host { epoch, req: HostReq::LazyFile(_) } => {
                        if let Some(b) = lazy { f.body.try_append(b).map_err(|e| format!("{e:?}"))?; }
                        step = f.resume(epoch, Outcome::Completed).map_err(|e| format!("{e:?}"))?;
                    }
                    Step::Host { epoch, req: HostReq::FsBatch { .. } } => {
                        let c = chunks.get(hi).copied().unwrap_or(b"");
                        hi += 1;
                        let dl = DummyList(c);
                        step = f.resume(epoch, Outcome::Fs(&dl)).map_err(|e| format!("{e:?}"))?;
                    }
                    Step::Host { .. } => return Err("unexpected host req".into()),
                }
            }
        };
        if run_case(b"/a.txt", 700, 1, None, &[])?.0 != Some(Ok(700)) { return Err("local exact".into()); }
        if run_case(b"/a.txt", 699, 10, None, &[])?.0 != Some(Err(Code::TooLarge)) { return Err("local over".into()); }
        if run_case(b"/mnt/m.txt", 700, 10, None, &[])?.0 != Some(Ok(700)) { return Err("mnt".into()); }
        if run_case(b"/host/h.txt", 300, 10, None, &[&[b'a'; 256], &[b'b'; 10]])?.0 != Some(Ok(266)) { return Err("host short".into()); }
        if run_case(b"/host/h.txt", 260, 10, None, &[&[b'a'; 256], &[b'b'; 5]])?.0 != Some(Err(Code::TooLarge)) { return Err("host over".into()); }
        let (lz, y) = run_case(b"/lz.txt", 700, 1, Some(&payload), &[])?;
        if lz != Some(Ok(700)) || y == 0 { return Err(format!("lazy: {lz:?} y={y}")); }
        let mut f = Fiber::spawn(sh, None, &Opts { script: b":", ..Opts::default() }).map_err(|e| format!("{e:?}"))?;
        struct RawProbe;
        impl CmdFrame for RawProbe {
            fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
                Err(Fail::RawLimit { text: bytes_in(b"awk: record limit exceeded (3)", ctx.live_budget())?, limit: "maxAwkIterations" })
            }
        }
        f.active = Some(dyn_frame(KBox::try_new_in(RawProbe, f.live_budget()).map_err(|(_, e)| format!("{e:?}"))?));
        let Step::Done(res) = f.run(10) else { return Err("expected Done".into()); };
        if (res.exit, res.status, res.limit_name.as_deref()) != (126, Status::LimitExceeded, Some("maxAwkIterations")) { return Err("raw limit".into()); }
        Ok(())
    }

    /// r2 B2: a host reply past the requested chunk is refused before the copy and the cursor move.
    #[test]
    fn host_read_refuses_a_reply_over_the_requested_chunk() -> Result<(), String> {
        struct Reply(&'static [u8]);
        impl<'a> BatchList<'a, BatchResult<'a>> for Reply {
            fn len(&self) -> usize { 1 }
            fn at(&'a self, i: usize) -> Option<BatchResult<'a>> { (i == 0).then_some(Ok(BatchOk::Data(self.0))) }
        }
        static OVER: [u8; 17] = [b'x'; 17];
        static TAIL: [u8; 3] = [b'y'; 3];
        let mut f = fiber_with(G_HOST_FS, &[], |v| v.mount_host(b"/m", 1))?;
        let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut acc = VfsAccess::read_chunk(&ctx, b"/m/f", u64::MAX, 16).map_err(|e| format!("{e:?}"))?;
        if !matches!(acc.poll(&mut ctx, None), Ok(VfsPoll::Pending(_))) {
            return Err("the chunked read must reach the host".into());
        }
        let over = Reply(&OVER);
        if !matches!(acc.poll(&mut ctx, Some(Outcome::Fs(&over))), Ok(VfsPoll::Ready(Err(Code::Io)))) {
            return Err("a 17-byte reply to a 16-byte chunk must be refused".into());
        }
        if acc.pos != 0 {
            return Err("the refused reply must not advance the cursor".into());
        }
        if !matches!(acc.poll(&mut ctx, None), Ok(VfsPoll::Pending(_))) {
            return Err("the refusal must leave the read resumable".into());
        }
        let tail = Reply(&TAIL);
        let Ok(VfsPoll::Ready(Ok(VfsReply::Chunk(chunk, true)))) = acc.poll(&mut ctx, Some(Outcome::Fs(&tail))) else {
            return Err("an in-bound reply must end the chunked read".into());
        };
        if chunk.as_slice() != TAIL.as_slice() {
            return Err("an in-bound reply is returned whole".into());
        }
        Ok(())
    }
}
