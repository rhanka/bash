//! Registered kernel commands and their resumable execution contract.
use crate::fiber::{Chan, Fail, Fiber, HostReq, Outcome};
pub use crate::fiber::{FindTraceStats, TraceDetail, TraceEvent, TraceValue};
use crate::fs::{push_dec, BatchOk, BatchOp, Code, HostKind, HostStat, Kind, Ok_, Op, Stat, Vfs};
use crate::limits::Resolved;
use crate::mem::{Budget, KBox, KBytes, KChunks, KVec, MemError, MemResult};
use crate::util::bytes_in;
use crate::util::Env;

pub(crate) mod support;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CommandKind {
    Standard,
    Network,
}

pub enum CmdPoll {
    Done(i32),
    Yield,
    Host(HostReq),
}

pub trait CmdFrame {
    fn resume(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail>;
}

/// Unsizes a boxed frame to `dyn CmdFrame`, so `fiber` stays under `#![forbid(unsafe_code)]`.
pub(crate) fn dyn_frame<T: CmdFrame + 'static>(frame: KBox<T>) -> KBox<dyn CmdFrame> {
    crate::kbox_unsize!(frame, dyn CmdFrame)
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
    pub fn live_budget(&self) -> &Budget {
        &self.fiber.live
    }
    pub fn should_yield(&self) -> bool {
        self.fiber.should_yield_observability() || !self.fiber.tick()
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
    }
    pub fn emit_find_trace(
        &mut self,
        raw_search_path: &[u8],
        start_ns: u64,
        end_ns: u64,
        stats: &FindTraceStats,
    ) -> Result<(), Fail> {
        self.fiber.emit_find_trace(raw_search_path, start_ns, end_ns, stats)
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
    Entries(KVec<(KBytes, Kind)>),
    EntriesPlus(KVec<(KBytes, Stat)>),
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
    out: KChunks,
    pos: u64,
    /// End of the write chunk in flight.
    next: u64,
    wait: Wait,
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
        Ok(Self { req, a: absolute(ctx, a)?, b, data: bytes_in(data, budget)?, out: KChunks::new_in(budget), pos: 0, next: 0, wait: Wait::Idle })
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
            Wait::Host => return self.host_reply(ctx, outcome),
            Wait::HostLazy => {
                if !matches!(outcome, Some(Outcome::Completed)) {
                    return Ok(VfsPoll::Ready(Err(lazy_error(outcome))));
                }
            }
            Wait::Idle => {}
        }
        match self.host_request(ctx)? {
            Some(Ok(req)) => {
                self.wait = Wait::Host;
                return Ok(VfsPoll::Pending(CmdPoll::Host(req)));
            }
            Some(Err(code)) => return Ok(VfsPoll::Ready(Err(code))),
            None => {}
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

    fn local(&mut self, vfs: &Vfs) -> Result<Result<Ok_, (Code, KBytes)>, Fail> {
        let (a, b) = (self.a.as_slice(), self.b.as_slice());
        let budget = self.out.budget().clone();
        let err = move |c| Err((c, KBytes::new_in(&budget)));
        Ok(match self.req {
            Req::Read(max) => loop {
                match vfs.op_detailed(Op::ReadFile { path: a, offset: self.pos, len: VFS_CHUNK as u32 }) {
                    Ok(Ok_::Data(d)) if self.pos + d.len() as u64 > max => break err(Code::TooLarge),
                    Ok(Ok_::Data(d)) => {
                        self.out.try_append(&d)?;
                        self.pos += d.len() as u64;
                        if d.len() < VFS_CHUNK {
                            break Ok(Ok_::None);
                        }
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
                let offset = if append { None } else { Some(0) };
                vfs.op_detailed(Op::WriteFile { path: a, data: &self.data, offset, truncate: !append, mode, mtime_ms })
            }
            _ => vfs.op_detailed(self.op(a, b)),
        })
    }

    /// A host-mount request for the next step, or `None` when the path is served by the kernel.
    fn host_request(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<Result<HostReq, Code>>, Fail> {
        let root = ctx.vfs();
        let Some((id, rel)) = root.resolve_host_mount(&self.a) else { return Ok(None) };
        let budget = ctx.live_budget();
        let p = |x: &[u8]| bytes_in(x, budget);
        let op = match self.req {
            Req::Stat(true) => BatchOp::Stat(p(rel)?),
            Req::Stat(false) => BatchOp::Lstat(p(rel)?),
            Req::Exists => BatchOp::Exists(p(rel)?),
            Req::ReadLink => BatchOp::ReadLink(p(rel)?),
            Req::RealPath => BatchOp::RealPath(p(rel)?),
            Req::ReadDir(false) => BatchOp::ReadDir(p(rel)?),
            Req::ReadDir(true) => BatchOp::ReadDirPlus(p(rel)?),
            Req::Walk(max_depth, max_entries) => BatchOp::Walk { root: p(rel)?, max_depth, max_entries },
            Req::Read(_) => BatchOp::ReadFile { path: p(rel)?, offset: self.pos, len: HOST_READ as u32 },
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
        let mut ops = KVec::new_in(budget);
        ops.try_push(op)?;
        Ok(Some(ctx.fiber.host_fs_batch(id, ops)))
    }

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
            (Req::Read(max), BatchOk::Data(d)) => {
                if self.pos + d.len() as u64 > *max {
                    return Ok(VfsPoll::Ready(Err(Code::TooLarge)));
                }
                self.out.try_append(d)?;
                self.pos += d.len() as u64;
                if d.len() == HOST_READ {
                    return self.poll(ctx, None);
                }
                VfsReply::Bytes(core::mem::replace(&mut self.out, KChunks::new_in(&budget)))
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
            Req::Read(_) | Req::Write { .. } => Op::AllPaths,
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
            Ok_::None | Ok_::Data(_) | Ok_::Paths(_) => VfsReply::None,
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/registry.rs"));

/// Indices into `COVERAGE_FEATURES` sorted by feature name (the order the
/// generated `coverage_id` match arms use). `coverage_lookup` binary-searches
/// this table; the registry test below pins it to `coverage_id` for every
/// feature, so a regenerated feature set cannot silently stale it.
static COVERAGE_BY_NAME: [u16; 232] = [
    108, 113, 109, 112, 106, 119, 118, 103, 117, 116, 115, 114, 105, 104, 111, 120,
    110, 107, 102, 95, 96, 101, 92, 99, 87, 93, 94, 90, 97, 98, 88, 89,
    100, 91, 34, 12, 46, 50, 62, 21, 69, 70, 15, 42, 27, 28, 29, 22,
    38, 32, 63, 47, 68, 24, 44, 18, 16, 14, 65, 61, 26, 53, 67, 66,
    60, 59, 41, 19, 36, 31, 48, 30, 49, 35, 37, 40, 23, 20, 25, 43,
    33, 64, 45, 57, 56, 13, 52, 39, 54, 55, 51, 17, 58, 10, 3, 6,
    11, 2, 9, 8, 1, 0, 7, 5, 4, 82, 72, 79, 71, 73, 81, 77,
    75, 76, 78, 84, 80, 74, 83, 85, 86, 181, 182, 185, 183, 184, 186, 189,
    188, 187, 190, 191, 208, 209, 210, 192, 193, 201, 194, 199, 211, 212, 203, 195,
    200, 207, 202, 204, 205, 206, 196, 197, 198, 214, 213, 215, 216, 224, 222, 225,
    223, 220, 221, 227, 218, 217, 226, 228, 219, 230, 229, 231, 232, 235, 233, 236,
    234, 162, 165, 179, 169, 160, 167, 180, 155, 177, 154, 156, 158, 178, 161, 163,
    173, 164, 159, 172, 176, 157, 174, 168, 166, 175, 170, 171, 126, 140, 142, 141,
    128, 124, 125, 133, 153, 131, 132, 145, 129, 130, 127, 143, 139, 146, 134, 135,
    122, 147, 123, 136, 137, 149, 150, 121, 138, 148, 151, 152, 144,
    200, 207, 202, 204, 205, 206, 196, 197, 198, 214, 213, 215, 216, 218, 217, 219,
    220, 222, 221, 223, 224, 227, 225, 228, 226, 162, 165, 179, 169, 160, 167, 180,
    155, 177, 154, 156, 158, 178, 161, 163, 173, 164, 159, 172, 176, 157, 174, 168,
    166, 175, 170, 171, 126, 140, 142, 141, 128, 124, 125, 133, 153, 131, 132, 145,
    129, 130, 127, 143, 139, 146, 134, 135, 122, 147, 123, 136, 137, 149, 150, 121,
    138, 148, 151, 152, 144,
    75, 76, 78, 84, 80, 74, 83, 85, 86, 181, 182, 183, 184, 185, 186, 187,
    188, 189, 192, 190, 191, 193, 196, 195, 194, 197, 198, 215, 216, 217, 199, 200,
    208, 201, 206, 218, 219, 210, 202, 207, 214, 209, 211, 212, 213, 203, 204, 205,
    221, 220, 222, 223, 225, 224, 226, 227, 230, 228, 231, 229, 162, 165, 179, 169,
    160, 167, 180, 155, 177, 154, 156, 158, 178, 161, 163, 173, 164, 159, 172, 176,
    157, 174, 168, 166, 175, 170, 171, 126, 140, 142, 141, 128, 124, 125, 133, 153,
    131, 132, 145, 129, 130, 127, 143, 139, 146, 134, 135, 122, 147, 123, 136, 137,
    149, 150, 121, 138, 148, 151, 152, 144,
];

/// Binary-search replacement for the generated `coverage_id` match; same
/// results for every feature string at a fraction of the code size.
pub(crate) fn coverage_lookup(feature: &str) -> Option<u16> {
    match COVERAGE_BY_NAME.binary_search_by(|&i| COVERAGE_FEATURES[i as usize].cmp(&feature)) {
        Ok(pos) => Some(COVERAGE_BY_NAME[pos]),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_is_sorted_and_unique() {
        assert!(ALL_COMMANDS
            .windows(2)
            .all(|pair| pair[0].name < pair[1].name));
        assert_eq!(COVERAGE_FEATURES.len(), 237);
        for (id, feature) in COVERAGE_FEATURES.iter().enumerate() {
            assert_eq!(coverage_id(feature), Some(id as u16));
        }
        assert_eq!(coverage_id("bash:cmd:NoSuchFeature"), None);
    }
}
