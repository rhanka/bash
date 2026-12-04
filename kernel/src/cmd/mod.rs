//! Registered kernel commands and their resumable execution contract.
use crate::fiber::{Chan, Fail, Fiber, HostReq, Outcome};
pub use crate::fiber::{FindTraceStats, TraceDetail, TraceEvent, TraceValue};
use crate::fs::{Code, Kind, Stat, Vfs};
use crate::limits::Resolved;
use crate::mem::{Budget, KBox, KBytes, KChunks, KVec, MemError, MemResult};
use crate::util::bytes_in;
use crate::util::Env;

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
    Lazy(KBytes),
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
    wait: Wait,
}

/// Chunk size of host reads and writes.
const VFS_CHUNK: usize = 1 << 20;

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
        Ok(Self { req, a: absolute(ctx, a)?, b, data: bytes_in(data, budget)?, out: KChunks::new_in(budget), pos: 0, wait: Wait::Idle })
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

include!(concat!(env!("OUT_DIR"), "/registry.rs"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_is_sorted_and_unique() {
        assert!(ALL_COMMANDS
            .windows(2)
            .all(|pair| pair[0].name < pair[1].name));
        assert_eq!(COVERAGE_FEATURES.len(), 185);
        for (id, feature) in COVERAGE_FEATURES.iter().enumerate() {
            assert_eq!(coverage_id(feature), Some(id as u16));
        }
    }
}
