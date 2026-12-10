//! First slice of the filesystem (spec section 6): an in-memory tree keyed by normalized absolute paths.
//! Content is charged to the volume budget (`maxFileSystemBytes`). Every operation outside the slice is
//! `unsupported` and belongs to L7a.
use crate::mem::{Budget, KChunks, KBytes, KMap, KRc, KVec, TryClone, LimitId, MemError, MemResult};
use crate::util::{bytes_in, parse_u64};
use core::cell::{Cell, RefCell};
use core::ops::ControlFlow;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Dir,
    Symlink,
}

/// Hop count at which a single component chain returns `Code::LinkLoop`.
pub const MAX_SYMLINK_DEPTH: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Code {
    NotFound,
    Exists,
    NotDirectory,
    IsDirectory,
    NotEmpty,
    Permission,
    Invalid,
    LinkLoop,
    TooLarge,
    NoSpace,
    Busy,
    CrossDevice,
    ReadOnly,
    Unsupported,
    Io,
}

impl Code {
    pub fn name(self) -> &'static str {
        match self {
            Self::NotFound => "not-found",
            Self::Exists => "exists",
            Self::NotDirectory => "not-directory",
            Self::IsDirectory => "is-directory",
            Self::NotEmpty => "not-empty",
            Self::Permission => "permission",
            Self::Invalid => "invalid",
            Self::LinkLoop => "link-loop",
            Self::TooLarge => "too-large",
            Self::NoSpace => "no-space",
            Self::Busy => "busy",
            Self::CrossDevice => "cross-device",
            Self::ReadOnly => "read-only",
            Self::Unsupported => "unsupported",
            Self::Io => "io",
        }
    }
}

/// Owned operations in a request to a single host mount.
pub enum BatchOp {
    Stat(KBytes),
    Lstat(KBytes),
    Exists(KBytes),
    ReadLink(KBytes),
    RealPath(KBytes),
    ReadDir(KBytes),
    ReadDirPlus(KBytes),
    Walk { root: KBytes, max_depth: u32, max_entries: u32 },
    AllPaths,
    ReadFile { path: KBytes, offset: u64, len: u32 },
    WriteFile { path: KBytes, data: KBytes, offset: Option<u64>, truncate: bool, mode: Option<u32>, mtime_ms: Option<i64> },
    WriteLazy { path: KBytes, mode: u32, mtime_ms: Option<i64> },
    CreateExclusive { path: KBytes, mode: u32, directory: bool },
    Mkdir { path: KBytes, recursive: bool, mode: Option<u32> },
    Remove { path: KBytes, recursive: bool, force: bool },
    Copy { source: KBytes, target: KBytes, recursive: bool },
    Rename { source: KBytes, target: KBytes },
    Symlink { source: KBytes, target: KBytes },
    HardLink { source: KBytes, target: KBytes },
    Chmod { path: KBytes, mode: u32 },
    Utimes { path: KBytes, atime_ms: i64, mtime_ms: i64 },
}

pub enum HostKind { File, Directory, Symlink }

pub struct HostStat {
    pub kind: HostKind,
    pub size: u64,
    pub mode: u32,
    pub mtime_ms: i64,
    pub dev: u64,
    pub ino: u64,
}

/// Read one record at a time from a lifted list without allocating a second copy.
pub trait BatchList<'a, T> {
    fn len(&self) -> usize;
    fn at(&'a self, index: usize) -> Option<T>;
}

pub enum BatchOk<'a> {
    None,
    Flag(bool),
    Info(HostStat),
    Path(&'a [u8]),
    Data(&'a [u8]),
    Paths(&'a dyn BatchList<'a, &'a [u8]>),
    Entries(&'a dyn BatchList<'a, (&'a [u8], HostKind)>),
    EntriesPlus(&'a dyn BatchList<'a, (&'a [u8], HostStat)>),
}

impl BatchOk<'_> {
    pub fn name(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Flag(_) => "flag",
            Self::Info(_) => "info",
            Self::Path(_) => "path",
            Self::Data(_) => "data",
            Self::Paths(_) => "paths",
            Self::Entries(_) => "entries",
            Self::EntriesPlus(_) => "entries-plus",
        }
    }
}

pub type BatchResult<'a> = Result<BatchOk<'a>, (Code, &'a [u8])>;

#[derive(Clone, Copy, Debug)]
pub struct Stat {
    pub kind: Kind,
    pub size: u64,
    pub mode: u32,
    pub mtime_ms: i64,
    pub dev: u64,
    pub ino: u64,
}

/// A request, borrowed from the caller.
pub enum Op<'a> {
    Stat(&'a [u8]),
    Lstat(&'a [u8]),
    Exists(&'a [u8]),
    ReadLink(&'a [u8]),
    RealPath(&'a [u8]),
    ReadDir(&'a [u8]),
    ReadDirPlus(&'a [u8]),
    Walk { root: &'a [u8], max_depth: u32, max_entries: u32 },
    AllPaths,
    ReadFile { path: &'a [u8], offset: u64, len: u32 },
    WriteFile { path: &'a [u8], data: &'a [u8], offset: Option<u64>, truncate: bool, mode: Option<u32>, mtime_ms: Option<i64> },
    WriteLazy { path: &'a [u8], mode: u32, mtime_ms: Option<i64> },
    CreateExclusive { path: &'a [u8], mode: u32, directory: bool },
    Mkdir { path: &'a [u8], recursive: bool, mode: Option<u32> },
    Remove { path: &'a [u8], recursive: bool, force: bool },
    Copy { source: &'a [u8], target: &'a [u8], recursive: bool },
    Rename { source: &'a [u8], target: &'a [u8] },
    /// `source` is the stored link target; `target` is the link path created (WIT `pair-req`).
    Symlink { source: &'a [u8], target: &'a [u8] },
    /// `source` is the existing path; `target` is the new path.
    HardLink { source: &'a [u8], target: &'a [u8] },
    Chmod { path: &'a [u8], mode: u32 },
    Utimes { path: &'a [u8], atime_ms: i64, mtime_ms: i64 },
}

pub enum Ok_ {
    None,
    Flag(bool),
    Info(Stat),
    Path(KBytes),
    Data(KBytes),
    Paths(KVec<KBytes>),
    Entries(KVec<(KBytes, Kind)>),
    EntriesPlus(KVec<(KBytes, Stat)>),
}

/// File bytes, shared by hard links until the first content write.
type Body = KRc<RefCell<KChunks>>;

enum Content {
    Dir,
    File(Body),
    /// The stored link target, verbatim.
    Link(KBytes),
    /// An unmaterialized lazy file: its opaque origin (provider registration).
    Lazy(KBytes),
}

struct Node {
    content: Content,
    mode: u32,
    mtime_ms: i64,
    ino: u64,
}

impl Node {
    fn kind(&self) -> Kind {
        match self.content {
            Content::Dir => Kind::Dir,
            Content::Link(_) => Kind::Symlink,
            Content::File(_) | Content::Lazy(_) => Kind::File,
        }
    }

    fn size(&self) -> u64 {
        match &self.content {
            Content::File(b) => b.borrow().len(),
            Content::Link(t) => utf16_units(t),
            Content::Dir | Content::Lazy(_) => 0,
        }
    }
}

/// UTF-16 code units of UTF-8 bytes (a link size, as the reference reports it).
fn utf16_units(s: &[u8]) -> u64 {
    s.iter().map(|&c| match c { 0x80..=0xbf => 0, 0xf0..=0xff => 2, _ => 1 }).sum()
}

/// Copies an entry between volumes with the cross-mount rules (spec 5.1, 5.5): file bytes and mode
/// replace any entry but a directory's descendants; a link needs an absent name; a directory merges.
fn cross_copy(sv: &Vfs, sp: &[u8], dv: &Vfs, dp: &[u8], recursive: bool) -> Result<(), Code> {
    let Ok_::Info(st) = sv.op(Op::Lstat(sp))? else { return Err(Code::Io) };
    let dst = match dv.op(Op::Lstat(dp)) {
        Ok(Ok_::Info(s)) => Some(s.kind),
        Err(Code::NotFound) => None,
        Err(e) => return Err(e),
        Ok(_) => return Err(Code::Io),
    };
    match st.kind {
        Kind::File => {
            let len = u32::try_from(st.size).map_err(|_| Code::TooLarge)?;
            let Ok_::Data(data) = sv.op(Op::ReadFile { path: sp, offset: 0, len })? else { return Err(Code::Io) };
            if dst == Some(Kind::Symlink) {
                dv.op(Op::Remove { path: dp, recursive: false, force: false })?;
            }
            dv.op(Op::WriteFile { path: dp, data: &data, offset: Some(0), truncate: true, mode: Some(st.mode), mtime_ms: None })?;
        }
        Kind::Symlink => {
            if dst.is_some() {
                return Err(Code::Exists);
            }
            let Ok_::Path(target) = sv.op(Op::ReadLink(sp))? else { return Err(Code::Io) };
            dv.op(Op::Symlink { source: &target, target: dp })?;
        }
        Kind::Dir => {
            if !recursive {
                return Err(Code::IsDirectory);
            }
            dv.op(Op::Mkdir { path: dp, recursive: true, mode: None })?;
            let Ok_::Entries(list) = sv.op(Op::ReadDir(sp))? else { return Err(Code::Io) };
            for (name, _) in list.iter() {
                let join = |base: &[u8]| -> Result<KBytes, Code> {
                    let mut p = bytes_in(base, &sv.scratch).map_err(map_mem)?;
                    if base != b"/" {
                        p.try_push(b'/').map_err(map_mem)?;
                    }
                    p.try_extend_from_slice(name).map_err(map_mem)?;
                    Ok(p)
                };
                cross_copy(sv, &join(sp)?, dv, &join(dp)?, true)?;
            }
        }
    }
    Ok(())
}

/// Whether `p` lies strictly beneath `dir`.
fn under(p: &[u8], dir: &[u8]) -> bool {
    p.len() > dir.len() && p.starts_with(dir) && (dir == b"/" || p[dir.len()] == b'/')
}

/// The caller paths of an operation (a link's stored target is data, not a path).
fn op_paths<'a>(op: &Op<'a>) -> (Option<&'a [u8]>, Option<&'a [u8]>) {
    match *op {
        Op::Stat(p) | Op::Lstat(p) | Op::Exists(p) | Op::ReadLink(p) | Op::RealPath(p) | Op::ReadDir(p) | Op::ReadDirPlus(p) => (Some(p), None),
        Op::Walk { root: p, .. } | Op::ReadFile { path: p, .. } | Op::WriteFile { path: p, .. } | Op::WriteLazy { path: p, .. } => (Some(p), None),
        Op::CreateExclusive { path: p, .. } | Op::Mkdir { path: p, .. } | Op::Remove { path: p, .. } => (Some(p), None),
        Op::Chmod { path: p, .. } | Op::Utimes { path: p, .. } | Op::Symlink { target: p, .. } => (Some(p), None),
        Op::Copy { source, target, .. } | Op::Rename { source, target } | Op::HardLink { source, target } => (Some(source), Some(target)),
        Op::AllPaths => (None, None),
    }
}

/// The operation with its caller paths replaced by `a` and `b`.
fn remap<'c>(op: &Op<'c>, a: &'c [u8], b: &'c [u8]) -> Op<'c> {
    match *op {
        Op::Stat(_) => Op::Stat(a),
        Op::Lstat(_) => Op::Lstat(a),
        Op::Exists(_) => Op::Exists(a),
        Op::ReadLink(_) => Op::ReadLink(a),
        Op::RealPath(_) => Op::RealPath(a),
        Op::ReadDir(_) => Op::ReadDir(a),
        Op::ReadDirPlus(_) => Op::ReadDirPlus(a),
        Op::Walk { max_depth, max_entries, .. } => Op::Walk { root: a, max_depth, max_entries },
        Op::AllPaths => Op::AllPaths,
        Op::ReadFile { offset, len, .. } => Op::ReadFile { path: a, offset, len },
        Op::WriteFile { data, offset, truncate, mode, mtime_ms, .. } => Op::WriteFile { path: a, data, offset, truncate, mode, mtime_ms },
        Op::WriteLazy { mode, mtime_ms, .. } => Op::WriteLazy { path: a, mode, mtime_ms },
        Op::CreateExclusive { mode, directory, .. } => Op::CreateExclusive { path: a, mode, directory },
        Op::Mkdir { recursive, mode, .. } => Op::Mkdir { path: a, recursive, mode },
        Op::Remove { recursive, force, .. } => Op::Remove { path: a, recursive, force },
        Op::Copy { recursive, .. } => Op::Copy { source: a, target: b, recursive },
        Op::Rename { .. } => Op::Rename { source: a, target: b },
        Op::Symlink { source, .. } => Op::Symlink { source, target: a },
        Op::HardLink { .. } => Op::HardLink { source: a, target: b },
        Op::Chmod { mode, .. } => Op::Chmod { path: a, mode },
        Op::Utimes { atime_ms, mtime_ms, .. } => Op::Utimes { path: a, atime_ms, mtime_ms },
    }
}

/// Uncounts the bytes of a dropped entry when it held the last handle on its body.
fn release(content: &mut u64, gone: Option<Node>) {
    if let Some(n) = gone {
        release_content(content, n.content);
    }
}

fn release_content(content: &mut u64, gone: Content) {
    if let Content::File(b) = gone {
        if KRc::strong_count(&b) == 1 {
            *content -= b.borrow().len();
        }
    }
}

/// Test kernels only: the next nonempty `take-dirty` lowering is refused once (spec L7a §8 gate 5).
#[cfg(feature = "test-commands")]
pub static REFUSE_DIRTY_LOWERING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub(crate) fn push_dec(out: &mut KBytes, mut n: u64) -> Result<(), Code> {
    let mut digits = [0u8; 20];
    let mut i = digits.len();
    loop {
        i -= 1;
        digits[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.try_extend_from_slice(&digits[i..]).map_err(map_mem)
}

fn new_body(budget: &Budget) -> Result<Body, Code> {
    KRc::try_new_in(RefCell::new(KChunks::new_in(budget)), budget).map_err(|(_, e)| map_mem(e))
}

struct Inner {
    map: KMap<KBytes, Node>,
    next_ino: u64,
    /// Retained file bytes, each shared body counted once.
    content: u64,
}

/// A volume.
pub struct Vfs {
    dev: u64,
    budget: Budget,
    scratch: Budget,
    inner: RefCell<Inner>,
    mounts: RefCell<KVec<(KBytes, u32)>>,
    /// Intra-kernel mounts of other volumes (`mount_vfs`), never nested.
    vmounts: RefCell<KVec<(KBytes, KRc<Vfs>)>>,
    /// Cap on retained file bytes (`maxTotalBytes`), beside the heap budget.
    content_cap: Cell<u64>,
    /// Final size of a chunked write (`reserve_write`), checked against the cap before its first chunk.
    write_total: Cell<u64>,
    /// Lazy registrations made by this volume (the second field of an origin).
    next_lazy: Cell<u64>,
    /// Token of the last lazy stub an operation reached (read by `op_detailed`).
    lazy_hit: RefCell<Option<KBytes>>,
    /// The running fiber's private `/dev/fd` namespace and its live fd bits (`0`: host view).
    fd_ns: Cell<(u32, u64)>,
    /// Fibers suspended in a custom command: their count, and the ones recorded with their live
    /// fd bits (a failed record still counts, so it can only hide a view). See `host_view`.
    host_waits: Cell<u32>,
    host_fd: RefCell<KVec<(u32, u64)>>,
    /// Changed paths since the last drain: `true` when removed.
    dirty: RefCell<KMap<KBytes, bool>>,
    /// Link hops taken since `limit_link_hops`, each one work unit, and their cap.
    link_hops: Cell<u64>,
    link_budget: Cell<u64>,
    /// Set when a resolution was refused because the cap was reached.
    link_exhausted: Cell<bool>,
    /// Set while `untracked` runs: the changed set is not recorded.
    quiet: Cell<bool>,
}

pub struct ChangedEntry {
    pub path: KBytes,
    pub removed: bool,
}

/// Volume ids, unique per kernel instance and assigned from 1 without host clock or entropy.
static NEXT_DEV: AtomicU64 = AtomicU64::new(1);

fn map_mem(e: MemError) -> Code {
    let _ = e;
    Code::NoSpace
}

/// The `/dev/fd` namespace host-API calls see. The host API carries no fiber identity, so it is
/// the waiter's only when exactly one fiber of the volume waits on a custom command and that
/// fiber has live entries; otherwise none (`ENOENT`).
fn host_view(waits: u32, recorded: &[(u32, u64)]) -> (u32, u64) {
    match (waits, recorded) {
        (1, [(ns, live)]) if *live != 0 => (*ns, *live),
        _ => (0, 0),
    }
}

impl Vfs {
    /// An empty volume holding only `/`. `fs_limit` is the id reported when the budget refuses.
    pub fn create(max_bytes: u64, fs_limit: LimitId) -> MemResult<Vfs> {
        let budget = Budget::root(fs_limit, max_bytes)?;
        let scratch = Budget::root(LimitId::HEADROOM, u64::MAX)?;
        let mut map = KMap::new_in(&budget);
        let root = bytes_in(b"/", &budget)?;
        map.try_insert(root, Node { content: Content::Dir, mode: 0o755, mtime_ms: 0, ino: 1 })?;
        let mounts = RefCell::new(KVec::new_in(&budget));
        let vmounts = RefCell::new(KVec::new_in(&budget));
        let dev = NEXT_DEV.fetch_add(1, Relaxed);
        let dirty = RefCell::new(KMap::new_in(&scratch));
        let host_fd = RefCell::new(KVec::new_in(&scratch));
        Ok(Vfs { dev, budget, scratch, inner: RefCell::new(Inner { map, next_ino: 2, content: 0 }), mounts, vmounts, content_cap: Cell::new(u64::MAX),
            write_total: Cell::new(u64::MAX), next_lazy: Cell::new(1), lazy_hit: RefCell::new(None), dirty,
            link_hops: Cell::new(0), link_budget: Cell::new(u64::MAX), link_exhausted: Cell::new(false), fd_ns: Cell::new((0, 0)), host_waits: Cell::new(0), host_fd, quiet: Cell::new(false) })
    }

    pub fn used_bytes(&self) -> u64 {
        self.budget.used()
    }

    /// Records a change, coalesced per path.
    fn mark(&self, path: &[u8], removed: bool) -> Result<(), Code> {
        if self.quiet.get() {
            return Ok(());
        }
        let mut dirty = self.dirty.borrow_mut();
        if let Some(r) = dirty.get_mut(path) {
            *r = removed;
            return Ok(());
        }
        let key = bytes_in(path, &self.scratch).map_err(map_mem)?;
        dirty.try_insert(key, removed).map(drop).map_err(map_mem)
    }

    /// Runs `f` without recording the changed set: for a fresh volume whose layout dirt is cleared at
    /// the end, so the marks would only be built to be dropped. `mark_all` rebuilds that dirt.
    pub(crate) fn untracked<R>(&self, f: impl FnOnce() -> R) -> R {
        let was = self.quiet.replace(true);
        let r = f();
        self.quiet.set(was);
        r
    }

    /// Marks every entry but the root as new: the dirt `untracked` did not record. Best effort, like
    /// the marks it restores.
    pub(crate) fn mark_all(&self) {
        let inner = self.inner.borrow();
        for k in inner.map.keys() {
            if k.as_slice() != b"/".as_slice() {
                let _ = self.mark(k.as_slice(), false);
            }
        }
    }

    /// A copy of the changed paths; the set stays pending until `clear_dirty`.
    pub fn peek_dirty(&self) -> MemResult<KVec<ChangedEntry>> {
        let dirty = self.dirty.borrow();
        let mut out = KVec::new_in(&self.scratch);
        for (path, removed) in dirty.iter() {
            out.try_push(ChangedEntry { path: bytes_in(path, &self.scratch)?, removed: *removed })?;
        }
        Ok(out)
    }

    pub fn take_dirty(&self) -> MemResult<KVec<ChangedEntry>> {
        let out = self.peek_dirty()?;
        self.clear_dirty();
        Ok(out)
    }

    pub fn clear_dirty(&self) {
        self.dirty.borrow_mut().clear();
    }

    /// Only the root, with nothing pending: a fresh volume whose layout dirt can be cleared.
    pub fn is_pristine(&self) -> bool {
        self.inner.borrow().map.len() == 1 && self.dirty.borrow().is_empty()
    }

    /// The single entry is the root directory, with nothing pending. Stricter than `is_pristine`: a
    /// volume whose root was renamed away and whose dirt was then drained counts one entry too, and
    /// only a bare root proves a layout creates every entry it will be asked to account for.
    pub(crate) fn only_root(&self) -> bool {
        let inner = self.inner.borrow();
        inner.map.len() == 1
            && matches!(inner.map.get(b"/".as_slice()), Some(n) if n.kind() == Kind::Dir)
            && self.dirty.borrow().is_empty()
    }

    /// Exact sum of unique materialized file bytes.
    pub fn retained_content_bytes(&self) -> u64 {
        self.inner.borrow().content
    }

    /// Caps retained file bytes (`maxTotalBytes`); writes past it give `NoSpace`.
    pub fn set_content_cap(&self, cap: u64) {
        self.content_cap.set(cap);
    }

    /// Announces that the next whole write or append carries `total` bytes in all (`u64::MAX` clears it):
    /// that write checks the final size against the cap first, so a chunked write that cannot fit
    /// fails on its first chunk and leaves the prior bytes (spec 5.2.2, 5.4.3).
    pub fn reserve_write(&self, total: u64) {
        self.write_total.set(total);
    }

    /// Normalizes a path: absolute, `.` and `..` collapsed, never above `/`.
    pub(crate) fn resolve(&self, cwd: &[u8], path: &[u8]) -> Result<KBytes, Code> {
        if path.starts_with(b"/") {
            return self.norm(path);
        }
        let mut full = bytes_in(cwd, &self.scratch).map_err(map_mem)?;
        full.try_push(b'/').map_err(map_mem)?;
        full.try_extend_from_slice(path).map_err(map_mem)?;
        self.norm(&full)
    }

    pub(crate) fn norm(&self, path: &[u8]) -> Result<KBytes, Code> {
        let mut out = KBytes::new_in(&self.scratch);
        for comp in path.split(|&c| c == b'/') {
            if comp.is_empty() || comp == b"." {
                continue;
            }
            if comp == b".." {
                if let Some(p) = out.iter().rposition(|&c| c == b'/') {
                    out.truncate(p);
                }
                continue;
            }
            out.try_push(b'/').map_err(map_mem)?;
            out.try_extend_from_slice(comp).map_err(map_mem)?;
        }
        if out.is_empty() {
            out.try_push(b'/').map_err(map_mem)?;
        }
        self.fd_private(&mut out)?;
        Ok(out)
    }

    /// Process substitutions (L4-3, BR06-EX3): a fiber's `/dev/fd` is the key `/dev/fd\0<ns>`. No
    /// path holding a NUL reaches the volume from a script, so other fibers cannot name it.
    pub fn set_fd_ns(&self, ns: u32, live: u64) {
        self.fd_ns.set((ns, live));
    }

    /// A fiber starts (`fresh`) or keeps waiting on a custom command, whatever its live fds.
    pub fn host_wait(&self, ns: u32, live: u64, fresh: bool) {
        let mut waiting = self.host_fd.borrow_mut();
        if fresh {
            self.host_waits.set(self.host_waits.get().saturating_add(1));
            // A failed record leaves the count above the records: `host_view` shows nothing.
            let _ = waiting.try_push((ns, live));
        } else if let Some(e) = waiting.iter_mut().find(|e| e.0 == ns) {
            e.1 = live;
        }
    }

    /// A fiber that `host_wait` counted stops waiting (resumed, finished or dropped).
    pub fn host_release(&self, ns: u32) {
        self.host_waits.set(self.host_waits.get().saturating_sub(1));
        let mut waiting = self.host_fd.borrow_mut();
        if let Some(i) = waiting.iter().position(|e| e.0 == ns) {
            waiting.remove(i);
        }
    }

    fn fd_view(&self) -> (u32, u64) {
        let run = self.fd_ns.get();
        if run.0 != 0 { run } else { host_view(self.host_waits.get(), &self.host_fd.borrow()) }
    }

    fn fd_private(&self, key: &mut KBytes) -> Result<(), Code> {
        // With no live entry the shared, empty `/dev/fd` directory shows (`local_path` refuses
        // anything below it).
        let (ns, live) = self.fd_view();
        if ns == 0 || live == 0 || !(key.as_slice() == b"/dev/fd" || key.starts_with(b"/dev/fd/")) {
            return Ok(());
        }
        let mut out = bytes_in(b"/dev/fd\0", &self.scratch).map_err(map_mem)?;
        push_dec(&mut out, u64::from(ns))?;
        out.try_extend_from_slice(&key[7..]).map_err(map_mem)?;
        *key = out;
        Ok(())
    }

    /// The part of `key` below the running fiber's `/dev/fd` namespace.
    fn own_fd<'a>(&self, key: &'a [u8]) -> Option<&'a [u8]> {
        let ns = self.fd_view().0;
        let mut rest = key.strip_prefix(b"/dev/fd\0").filter(|_| ns != 0)?;
        let mut n = 0u64;
        while let Some((&d, tail)) = rest.split_first().filter(|(d, _)| d.is_ascii_digit()) {
            n = n.saturating_mul(10).saturating_add(u64::from(d - b'0'));
            rest = tail;
        }
        (n == u64::from(ns) && (rest.is_empty() || rest.starts_with(b"/")) && !rest.contains(&0)).then_some(rest)
    }

    fn mount_path(&self, path: &[u8]) -> Result<KBytes, Code> {
        if !path.starts_with(b"/") || path.contains(&0) {
            return Err(Code::Invalid);
        }
        self.norm(path)
    }

    pub fn mount_host(&self, path: &[u8], mount_id: u32) -> Result<(), Code> {
        let path = self.mount_path(path)?;
        let mut mounts = self.mounts.borrow_mut();
        if mounts.iter().any(|(p, _)| p.as_slice() == path.as_slice()) {
            return Err(Code::Exists);
        }
        let stored = bytes_in(&path, &self.budget).map_err(map_mem)?;
        mounts.try_push((stored, mount_id)).map_err(map_mem)
    }

    /// Attaches another kernel volume at `path`. The root, a mount nested in or containing another
    /// one and any cycle give `Invalid`; mounting again at the same path replaces the volume.
    pub fn mount_vfs(&self, path: &[u8], source: KRc<Vfs>) -> Result<(), Code> {
        let path = self.mount_path(path)?;
        if path.as_slice() == b"/" || source.reaches(self) {
            return Err(Code::Invalid);
        }
        let mut vm = self.vmounts.borrow_mut();
        if vm.iter().any(|(mp, _)| under(&path, mp) || under(mp, &path)) {
            return Err(Code::Invalid);
        }
        if let Some(slot) = vm.iter_mut().find(|(mp, _)| mp.as_slice() == path.as_slice()) {
            slot.1 = source;
            return Ok(());
        }
        let stored = bytes_in(&path, &self.budget).map_err(map_mem)?;
        vm.try_push((stored, source)).map_err(map_mem)
    }

    /// Whether `target` is this volume or a volume mounted (transitively) beneath it.
    fn reaches(&self, target: &Vfs) -> bool {
        core::ptr::eq(self, target) || self.vmounts.borrow().iter().any(|(_, v)| v.reaches(target))
    }

    /// The intra-kernel mount owning a normalized path, with the path relative to its root.
    fn route<'p>(&self, p: &'p [u8]) -> Option<(KRc<Vfs>, &'p [u8])> {
        self.vmounts.borrow().iter().find_map(|(mp, v)| match p.strip_prefix(mp.as_slice()) {
            Some([]) => Some((v.clone(), &b"/"[..])),
            Some(rest) if rest.starts_with(b"/") => Some((v.clone(), rest)),
            _ => None,
        })
    }

    /// Runs an operation on the mounted volume that owns its paths. Removing or renaming a mount
    /// point, or removing its ancestor, gives `Busy`; a hard link across volumes `CrossDevice`.
    fn routed(&self, op: &Op<'_>) -> Result<Option<Result<Ok_, Code>>, Code> {
        let (Some(a), b) = op_paths(op) else { return Ok(None) };
        let a = self.norm(a)?;
        let busy = |p: &[u8]| self.vmounts.borrow().iter().any(|(mp, _)| mp.as_slice() == p || under(mp, p));
        if matches!(op, Op::Remove { .. } | Op::Rename { .. }) && busy(&a) {
            return Err(Code::Busy);
        }
        let ra = self.route(&a);
        let Some(b) = b else {
            let Some((v, rel)) = ra else { return Ok(None) };
            return Ok(Some(self.adopt(&v, v.op(remap(op, rel, b"")))));
        };
        let b = self.norm(b)?;
        match (ra, self.route(&b)) {
            (None, None) => Ok(None),
            (Some((v, x)), Some((w, y))) if KRc::ptr_eq(&v, &w) => Ok(Some(self.adopt(&v, v.op(remap(op, x, y))))),
            (ra, rb) if matches!(op, Op::Copy { .. } | Op::Rename { .. }) => {
                let (sv, sp): (&Vfs, &[u8]) = match &ra { Some((v, x)) => (v, x), None => (self, &a) };
                let (dv, dp): (&Vfs, &[u8]) = match &rb { Some((v, y)) => (v, y), None => (self, &b) };
                let mv = matches!(op, Op::Rename { .. });
                let recursive = mv || matches!(op, Op::Copy { recursive: true, .. });
                // A following stat of the source first; a move removes it after the whole copy.
                let r = sv.op(Op::Stat(sp))
                    .and_then(|_| cross_copy(sv, sp, dv, dp, recursive))
                    .and_then(|()| if mv { sv.op(Op::Remove { path: sp, recursive: true, force: false }) } else { Ok(Ok_::None) });
                Ok(Some(self.adopt(sv, r.map(|_| Ok_::None))))
            }
            _ => Err(Code::CrossDevice),
        }
    }

    /// Carries a mounted volume's lazy hit over to this one.
    fn adopt(&self, v: &Vfs, r: Result<Ok_, Code>) -> Result<Ok_, Code> {
        if r.is_err() {
            *self.lazy_hit.borrow_mut() = v.lazy_hit.borrow_mut().take();
        }
        r
    }

    pub fn unmount(&self, path: &[u8]) -> Result<(), Code> {
        let path = self.mount_path(path)?;
        let mut vm = self.vmounts.borrow_mut();
        if let Some(i) = vm.iter().position(|(mp, _)| mp.as_slice() == path.as_slice()) {
            vm.swap_remove(i);
            return Ok(());
        }
        let mut mounts = self.mounts.borrow_mut();
        let index = mounts.iter().position(|(p, _)| p.as_slice() == path.as_slice()).ok_or(Code::NotFound)?;
        mounts.swap_remove(index);
        Ok(())
    }

    pub fn resolve_host_mount<'a>(&self, normalized_path: &'a [u8]) -> Option<(u32, &'a [u8])> {
        // A fiber's `/dev/fd` stays in the kernel volume, even under a read-only host mount.
        if self.own_fd(normalized_path).is_some() || normalized_path.starts_with(b"/dev/fd/") {
            return None;
        }
        self.mounts.borrow().iter().filter_map(|(mount, id)| {
            let rest = normalized_path.strip_prefix(mount.as_slice())?;
            if mount.as_slice() == b"/" {
                Some((mount.len(), *id, normalized_path))
            } else if rest.is_empty() || rest.starts_with(b"/") {
                Some((mount.len(), *id, if rest.is_empty() { b"/" } else { rest }))
            } else {
                None
            }
        }).max_by_key(|(len, _, _)| *len).map(|(_, id, rest)| (id, rest))
    }

    fn local_path(&self, path: &[u8]) -> Result<KBytes, Code> {
        if path.contains(&0) && self.own_fd(path).is_none() {
            return Err(Code::NotFound);
        }
        let p = self.norm(path)?;
        if let Some(rest) = self.own_fd(&p) {
            // Only the namespace directory and its live `/dev/fd/<n>` entries exist.
            let live = rest.strip_prefix(b"/").and_then(|n| core::str::from_utf8(n).ok()?.parse::<u32>().ok());
            if rest.is_empty() || live.is_some_and(|n| n < 64 && self.fd_view().1 & (1u64 << n) != 0) {
                return Ok(p);
            }
            return Err(Code::NotFound);
        }
        // Nothing exists below the shared `/dev/fd`: no script and no host call can stage data
        // there for another shell.
        if p.starts_with(b"/dev/fd/") {
            return Err(Code::NotFound);
        }
        if self.resolve_host_mount(&p).is_some() {
            return Err(Code::Unsupported);
        }
        Ok(p)
    }

    /// Key named by the link stored at `link`: absolute targets start at the volume root, relative ones
    /// at the link's parent; `..` is clamped at the root.
    fn link_key(&self, link: &[u8], target: &[u8]) -> Result<KBytes, Code> {
        if target.starts_with(b"/") {
            return self.norm(target);
        }
        let mut full = bytes_in(self.parent(link).unwrap_or(b"/"), &self.scratch).map_err(map_mem)?;
        full.try_push(b'/').map_err(map_mem)?;
        full.try_extend_from_slice(target).map_err(map_mem)?;
        self.norm(&full)
    }

    /// Starts a work window: later link hops count from zero, and a hop past `budget` is refused.
    pub(crate) fn limit_link_hops(&self, budget: u64) {
        self.link_hops.set(0);
        self.link_budget.set(budget);
        self.link_exhausted.set(false);
    }

    /// Hops taken in the window, and whether one was refused; the window becomes unbounded.
    pub(crate) fn take_link_hops(&self) -> (u64, bool) {
        let taken = (self.link_hops.get(), self.link_exhausted.get());
        self.limit_link_hops(u64::MAX);
        taken
    }

    pub(crate) fn link_exhausted(&self) -> bool {
        self.link_exhausted.get()
    }

    /// Charges one link lookup, or refuses it with `TooLarge` once the window is spent.
    fn hop(&self) -> Result<(), Code> {
        let n = self.link_hops.get() + 1;
        if n > self.link_budget.get() {
            self.link_exhausted.set(true);
            return Err(Code::TooLarge);
        }
        self.link_hops.set(n);
        Ok(())
    }

    /// Follows links component by component (spec 5.1.4), the leaf only when `leaf` is set. A link
    /// target is looked up as a whole key; the remaining caller components are then appended to it.
    fn walk_links(&self, inner: &Inner, path: &[u8], leaf: bool) -> Result<KBytes, Code> {
        let mut cur = KBytes::new_in(&self.scratch);
        // One ordered set per lookup: a repeat ends it, so its hops never exceed its distinct links.
        let mut seen: KMap<KBytes, ()> = KMap::new_in(&self.scratch);
        let mut comps = path.split(|&c| c == b'/').filter(|c| !c.is_empty()).peekable();
        while let Some(comp) = comps.next() {
            cur.try_push(b'/').map_err(map_mem)?;
            cur.try_extend_from_slice(comp).map_err(map_mem)?;
            if comps.peek().is_none() && !leaf {
                break;
            }
            let mut hops = 0;
            while let Some(Node { content: Content::Link(t), .. }) = inner.map.get(cur.as_slice()) {
                hops += 1;
                self.hop()?;
                if hops >= MAX_SYMLINK_DEPTH || seen.contains_key(cur.as_slice()) {
                    return Err(Code::LinkLoop);
                }
                let next = self.link_key(&cur, t)?;
                seen.try_insert(core::mem::replace(&mut cur, next), ()).map_err(map_mem)?;
            }
        }
        if cur.is_empty() {
            cur.try_push(b'/').map_err(map_mem)?;
        }
        Ok(cur)
    }

    /// A directory listing looks up the literal key, then follows a leaf chain until a repeat. The
    /// chain has no depth cap (spec 5.1.5: a 42-link acyclic chain lists); each hop is charged.
    fn dir_key(&self, inner: &Inner, path: &[u8]) -> Result<KBytes, Code> {
        let mut cur = bytes_in(path, &self.scratch).map_err(map_mem)?;
        let mut seen: KMap<KBytes, ()> = KMap::new_in(&self.scratch);
        while let Some(Node { content: Content::Link(t), .. }) = inner.map.get(cur.as_slice()) {
            self.hop()?;
            if seen.contains_key(cur.as_slice()) {
                return Err(Code::LinkLoop);
            }
            let next = self.link_key(&cur, t)?;
            seen.try_insert(core::mem::replace(&mut cur, next), ()).map_err(map_mem)?;
        }
        Ok(cur)
    }

    /// Creates the missing ancestors of `p` (mode `0o755`) down from the nearest existing entry.
    fn make_parents(&self, inner: &mut Inner, p: &[u8]) -> Result<(), Code> {
        let mut chain: KVec<usize> = KVec::new_in(&self.scratch);
        let mut cur = p;
        while let Some(parent) = self.parent(cur) {
            if inner.map.contains_key(parent) {
                break;
            }
            chain.try_push(parent.len()).map_err(map_mem)?;
            cur = parent;
        }
        while let Some(len) = chain.pop() {
            self.insert_dir(inner, &p[..len], 0o755)?;
        }
        Ok(())
    }

    /// `Unsupported` on a lazy stub, recording its token: origin, destination volume, ino and path,
    /// joined by NUL (spec 5.4.1).
    fn materialized(&self, n: &Node, path: &[u8]) -> Result<(), Code> {
        let Content::Lazy(origin) = &n.content else {
            return Ok(());
        };
        let mut t = bytes_in(origin, &self.scratch).map_err(map_mem)?;
        for (field, last) in [(self.dev, false), (n.ino, true)] {
            t.try_push(0).map_err(map_mem)?;
            push_dec(&mut t, field)?;
            if last {
                t.try_push(0).map_err(map_mem)?;
            }
        }
        t.try_extend_from_slice(path).map_err(map_mem)?;
        *self.lazy_hit.borrow_mut() = Some(t);
        Err(Code::Unsupported)
    }

    /// Descendants of a directory in key order, at most `max_depth` levels below it; more than
    /// `max_entries` gives `TooLarge`. Lazy files materialize so sizes are exact.
    fn walk(&self, root: &[u8], max_depth: u32, max_entries: u32) -> Result<Ok_, Code> {
        let p = self.local_path(root)?;
        let inner = self.inner.borrow();
        let key = self.dir_key(&inner, &p)?;
        if inner.map.get(key.as_slice()).ok_or(Code::NotFound)?.kind() != Kind::Dir {
            return Err(Code::NotDirectory);
        }
        let prefix = Self::prefix_of(&key, &self.scratch)?;
        let mut out = KVec::new_in(&self.scratch);
        for (k, n) in inner.map.iter_from(Some(prefix.as_slice())) {
            let Some(rest) = k.strip_prefix(prefix.as_slice()) else { break };
            if rest.is_empty() || rest.contains(&0) || rest.iter().filter(|&&c| c == b'/').count() as u64 >= u64::from(max_depth) {
                continue;
            }
            if out.len() >= max_entries as usize {
                return Err(Code::TooLarge);
            }
            self.materialized(n, k)?;
            out.try_push((bytes_in(k, &self.scratch).map_err(map_mem)?, stat_of(n, self.dev))).map_err(map_mem)?;
        }
        Ok(Ok_::EntriesPlus(out))
    }

    /// Like `op`; a lazy hit carries its token, any other error an empty path.
    pub fn op_detailed(&self, op: Op<'_>) -> Result<Ok_, (Code, KBytes)> {
        self.lazy_hit.borrow_mut().take();
        self.op(op).map_err(|c| {
            let token = self.lazy_hit.borrow_mut().take().filter(|_| c == Code::Unsupported);
            (c, token.unwrap_or_else(|| KBytes::new_in(&self.scratch)))
        })
    }

    /// Installs a lazy stub through links (V15) and returns its token. A directory or file entry is
    /// replaced without calling an earlier provider.
    fn write_lazy(&self, path: &[u8], mode: u32, mtime_ms: Option<i64>) -> Result<Ok_, Code> {
        let p = self.local_path(path)?;
        let mut guard = self.inner.borrow_mut();
        let inner = &mut *guard;
        let key = self.walk_links(inner, &p, true)?;
        if key.as_slice() == b"/" {
            return Err(Code::IsDirectory);
        }
        let mut origin = KBytes::new_in(&self.budget);
        push_dec(&mut origin, self.dev)?;
        origin.try_push(0).map_err(map_mem)?;
        push_dec(&mut origin, self.next_lazy.get())?;
        self.make_parents(inner, &key)?;
        let k = bytes_in(&key, &self.budget).map_err(map_mem)?;
        let node = Node { content: Content::Lazy(origin), mode, mtime_ms: mtime_ms.unwrap_or(0), ino: inner.next_ino };
        let old = inner.map.try_insert(k, node).map_err(map_mem)?;
        release(&mut inner.content, old);
        inner.next_ino += 1;
        self.next_lazy.set(self.next_lazy.get() + 1);
        self.mark(&key, false)?;
        let n = inner.map.get(key.as_slice()).ok_or(Code::Io)?;
        match self.materialized(n, &key) {
            Err(Code::Unsupported) => self.lazy_hit.borrow_mut().take().map(Ok_::Path).ok_or(Code::Io),
            r => r.map(|()| Ok_::None),
        }
    }

    /// Publishes provider bytes at the destination captured by `token`, keeping the metadata of the
    /// entry there (or the token's ino when it is gone). Atomic on `NoSpace`; drains `body`.
    pub(crate) fn materialize_lazy(&self, token: &[u8], body: &mut KChunks) -> Result<(), Code> {
        let mut fields = token.splitn(5, |&c| c == 0).skip(2);
        let (Some(dev), Some(ino), Some(path)) = (fields.next(), fields.next(), fields.next()) else {
            return Err(Code::Invalid);
        };
        let ino = parse_u64(ino).ok_or(Code::Invalid)?;
        if parse_u64(dev) != Some(self.dev) || !path.starts_with(b"/") {
            return Err(Code::Invalid);
        }
        let mut guard = self.inner.borrow_mut();
        let inner = &mut *guard;
        let len = body.len();
        let credit = match inner.map.get(path).map(|n| &n.content) {
            Some(Content::File(b)) if KRc::strong_count(b) == 1 => b.borrow().len(),
            _ => 0,
        };
        if inner.content - credit + len > self.content_cap.get() {
            return Err(Code::NoSpace);
        }
        let data = new_body(&self.budget)?;
        for chunk in body.chunks() {
            data.borrow_mut().try_append(chunk).map_err(map_mem)?;
        }
        if let Some(n) = inner.map.get_mut(path) {
            let old = core::mem::replace(&mut n.content, Content::File(data));
            release_content(&mut inner.content, old);
        } else {
            self.make_parents(inner, path)?;
            let key = bytes_in(path, &self.budget).map_err(map_mem)?;
            inner.map.try_insert(key, Node { content: Content::File(data), mode: 0o644, mtime_ms: 0, ino }).map_err(map_mem)?;
        }
        inner.content += len;
        body.clear();
        self.mark(path, false)?;
        Ok(())
    }

    /// Publishes a lazy result on this volume or the kernel mount whose volume the token names.
    pub(crate) fn materialize_routed(&self, token: &[u8], body: &mut KChunks) -> Result<(), Code> {
        match self.materialize_lazy(token, body) {
            Err(Code::Invalid) => {}
            r => return r,
        }
        for (_, v) in self.vmounts.borrow().iter() {
            match v.materialize_routed(token, body) {
                Err(Code::Invalid) => {}
                r => return r,
            }
        }
        Err(Code::Invalid)
    }

    /// Parent of a normalized path (`/` for top-level entries). `None` for `/` itself.
    fn parent<'a>(&self, p: &'a [u8]) -> Option<&'a [u8]> {
        if p == b"/" {
            return None;
        }
        let i = p.iter().rposition(|&c| c == b'/')?;
        Some(if i == 0 { &p[..1] } else { &p[..i] })
    }

    fn prefix_of(p: &[u8], scratch: &Budget) -> Result<KBytes, Code> {
        let mut k = KBytes::new_in(scratch);
        k.try_extend_from_slice(p).map_err(map_mem)?;
        if p != b"/" {
            k.try_push(b'/').map_err(map_mem)?;
        }
        Ok(k)
    }

    pub(crate) fn stat_normalized(&self, path: &[u8]) -> Result<Stat, Code> {
        self.inner.borrow().map.get(path).map(|n| stat_of(n, self.dev)).ok_or(Code::NotFound)
    }

    pub fn op(&self, op: Op<'_>) -> Result<Ok_, Code> {
        if !self.vmounts.borrow().is_empty() {
            // Mounted volumes resolve within what is left of this window and charge it.
            let left = self.link_budget.get() - self.link_hops.get();
            self.vmounts.borrow().iter().for_each(|(_, v)| v.limit_link_hops(left));
            let r = self.routed(&op);
            for (_, v) in self.vmounts.borrow().iter() {
                let (n, refused) = v.take_link_hops();
                self.link_hops.set(self.link_hops.get().saturating_add(n).min(self.link_budget.get()));
                self.link_exhausted.set(self.link_exhausted.get() | refused);
            }
            if let Some(r) = r? {
                return r;
            }
        }
        match op {
            Op::Stat(p) | Op::Lstat(p) => {
                let leaf = matches!(op, Op::Stat(_));
                let p = self.local_path(p)?;
                let inner = self.inner.borrow();
                let key = self.walk_links(&inner, &p, leaf)?;
                let n = inner.map.get(key.as_slice()).ok_or(Code::NotFound)?;
                self.materialized(n, &key)?;
                Ok(Ok_::Info(stat_of(n, self.dev)))
            }
            Op::Exists(p) => {
                let p = match self.local_path(p) {
                    Err(Code::NotFound) => return Ok(Ok_::Flag(false)),
                    p => p?,
                };
                let inner = self.inner.borrow();
                let found = self.walk_links(&inner, &p, true).is_ok_and(|k| inner.map.contains_key(k.as_slice()));
                Ok(Ok_::Flag(found))
            }
            Op::ReadLink(p) => {
                let p = self.local_path(p)?;
                match &self.inner.borrow().map.get(p.as_slice()).ok_or(Code::NotFound)?.content {
                    Content::Link(t) => Ok(Ok_::Path(bytes_in(t, &self.scratch).map_err(map_mem)?)),
                    _ => Err(Code::Invalid),
                }
            }
            Op::RealPath(p) => {
                let p = self.local_path(p)?;
                let inner = self.inner.borrow();
                let key = self.walk_links(&inner, &p, true)?;
                if inner.map.contains_key(key.as_slice()) { Ok(Ok_::Path(key)) } else { Err(Code::NotFound) }
            }
            Op::Symlink { source, target } => self.symlink(source, target),
            Op::HardLink { source, target } => self.hard_link(source, target),
            Op::WriteLazy { path, mode, mtime_ms } => self.write_lazy(path, mode, mtime_ms),
            Op::ReadDirPlus(p) => {
                let p = self.local_path(p)?;
                let mut out = KVec::new_in(&self.scratch);
                self.scan_dir(&p, None, |key, entry| {
                    if let Some((name, _)) = entry {
                        let inner = self.inner.borrow();
                        let n = inner.map.get(key).ok_or(Code::Io)?;
                        self.materialized(n, key)?;
                        let name = bytes_in(name, &self.scratch).map_err(map_mem)?;
                        out.try_push((name, stat_of(n, self.dev))).map_err(map_mem)?;
                    }
                    Ok::<_, Code>(ControlFlow::Continue(()))
                })?;
                Ok(Ok_::EntriesPlus(out))
            }
            Op::Walk { root, max_depth, max_entries } => self.walk(root, max_depth, max_entries),
            Op::Copy { source, target, recursive } => self.transfer(source, target, recursive, false),
            Op::Rename { source, target } => self.transfer(source, target, true, true),
            Op::CreateExclusive { path, mode, directory } => self.create_exclusive(path, mode, directory),
            Op::Chmod { path, mode } => self.set_meta(path, Some(mode), None),
            Op::Utimes { path, mtime_ms, .. } => self.set_meta(path, None, Some(mtime_ms)),
            Op::ReadDir(p) => self.read_dir(p, |_| Ok(())),
            Op::AllPaths => {
                if self.resolve_host_mount(b"/").is_some() {
                    return Err(Code::Unsupported);
                }
                let inner = self.inner.borrow();
                let mut out = KVec::new_in(&self.scratch);
                for k in inner.map.keys() {
                    out.try_push(bytes_in(k, &self.scratch).map_err(map_mem)?).map_err(map_mem)?;
                }
                // Mounted volumes under their mount point, with virtual ancestors.
                for (mp, v) in self.vmounts.borrow().iter() {
                    for i in (1..=mp.len()).filter(|&i| i == mp.len() || mp[i] == b'/') {
                        if !out.iter().any(|p| p.as_slice() == &mp[..i]) {
                            out.try_push(bytes_in(&mp[..i], &self.scratch).map_err(map_mem)?).map_err(map_mem)?;
                        }
                    }
                    let Ok_::Paths(sub) = v.op(Op::AllPaths)? else { return Err(Code::Io) };
                    for p in sub.iter().filter(|p| p.as_slice() != b"/") {
                        let mut full = bytes_in(mp, &self.scratch).map_err(map_mem)?;
                        full.try_extend_from_slice(p).map_err(map_mem)?;
                        out.try_push(full).map_err(map_mem)?;
                    }
                }
                Ok(Ok_::Paths(out))
            }
            Op::ReadFile { path, offset, len } => {
                let p = self.local_path(path)?;
                let inner = self.inner.borrow();
                let key = self.walk_links(&inner, &p, true)?;
                let n = inner.map.get(key.as_slice()).ok_or(Code::NotFound)?;
                self.materialized(n, &key)?;
                let Content::File(body) = &n.content else {
                    return Err(if n.kind() == Kind::Dir { Code::IsDirectory } else { Code::Unsupported });
                };
                let data = body.borrow();
                let len = (data.len().saturating_sub(offset)).min(len as u64) as usize;
                let mut bytes = KBytes::new_in(&self.scratch);
                bytes.try_resize(len, 0).map_err(map_mem)?;
                data.read_at(offset, bytes.as_mut_slice());
                Ok(Ok_::Data(bytes))
            }
            Op::WriteFile { path, data, offset, truncate, mode, mtime_ms } => self.write_file(path, data, offset, truncate, mode, mtime_ms),
            Op::Mkdir { path, recursive, mode } => self.mkdir(path, recursive, mode.unwrap_or(0o755)),
            Op::Remove { path, recursive, force } => self.remove(path, recursive, force),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn read_dir_bounded(
        &self, path: &[u8], work: u64, mut entries: u64,
    ) -> (Result<Ok_, Code>, u64, bool) {
        let mut visited = 0;
        let mut entries_exceeded = false;
        // Link hops of the listing lookup share the traversal work.
        self.limit_link_hops(work);
        let result = self.read_dir(path, |is_entry| {
            if is_entry {
                let Some(left) = entries.checked_sub(1) else {
                    entries_exceeded = true;
                    return Err(Code::TooLarge);
                };
                entries = left;
            }
            visited += 1;
            if visited + self.link_hops.get() > work { Err(Code::TooLarge) } else { Ok(()) }
        });
        (result, visited + self.take_link_hops().0, entries_exceeded)
    }

    /// Check each visited key before copying an immediate entry into the listing.
    pub(crate) fn read_dir<E: From<Code>>(
        &self,
        p: &[u8],
        mut check: impl FnMut(bool) -> Result<(), E>,
    ) -> Result<Ok_, E> {
        let p = self.local_path(p)?;
        let mut out = KVec::new_in(&self.scratch);
        self.scan_dir(&p, None, |_, entry| {
            check(entry.is_some())?;
            if let Some((name, kind)) = entry {
                let name = bytes_in(name, &self.scratch).map_err(map_mem)?;
                out.try_push((name, kind)).map_err(map_mem)?;
            }
            Ok::<_, E>(ControlFlow::Continue(()))
        })?;
        Ok(Ok_::Entries(out))
    }

    /// Visit volume keys from an inclusive cursor, with names for immediate entries.
    /// The directory path must already be normalized and local.
    pub(crate) fn scan_dir<E: From<Code>>(
        &self,
        path: &[u8],
        start: Option<&[u8]>,
        mut visit: impl FnMut(&[u8], Option<(&[u8], Kind)>) -> Result<ControlFlow<()>, E>,
    ) -> Result<(), E> {
        let inner = self.inner.borrow();
        let key = self.dir_key(&inner, path)?;
        let path = key.as_slice();
        if inner.map.get(path).ok_or(Code::NotFound)?.kind() != Kind::Dir {
            return Err(Code::NotDirectory.into());
        }
        for (key, node) in inner.map.iter_from(start) {
            let entry = key.strip_prefix(path)
                .and_then(|rest| if path == b"/" { Some(rest) } else { rest.strip_prefix(b"/") })
                .filter(|rest| !rest.is_empty() && !rest.contains(&b'/') && !rest.contains(&0))
                .map(|name| (name, node.kind()));
            if visit(key, entry)?.is_break() {
                break;
            }
        }
        Ok(())
    }

    /// Writes through links (V15). A whole write (`truncate` from 0) replaces a directory entry, a lazy stub
    /// or a shared body; an append or patch of a shared body copies it first (copy-on-write).
    fn write_file(&self, path: &[u8], bytes: &[u8], offset: Option<u64>, truncate: bool, mode: Option<u32>, mtime_ms: Option<i64>) -> Result<Ok_, Code> {
        let p = self.local_path(path)?;
        let mut guard = self.inner.borrow_mut();
        let inner = &mut *guard;
        let key = self.walk_links(inner, &p, true)?;
        if key.as_slice() == b"/" {
            return Err(Code::IsDirectory);
        }
        let whole = truncate && offset.unwrap_or(0) == 0;
        let append = !truncate && offset.is_none();
        let (old, exists) = match inner.map.get(key.as_slice()) {
            None => (None, false),
            Some(n) => match &n.content {
                Content::File(b) => (Some(b.clone()), true),
                // Only a public whole write (explicit offset) replaces a directory; redirections refuse it.
                Content::Dir if whole && offset.is_some() => (None, true),
                Content::Lazy(_) if whole => (None, true),
                Content::Dir => return Err(Code::IsDirectory),
                _ => return Err(self.materialized(n, &key).err().unwrap_or(Code::Unsupported)),
            },
        };
        let old_len = old.as_ref().map_or(0, |b| b.borrow().len());
        // `old` holds one extra handle while it is inspected.
        let shared = old.as_ref().is_some_and(|b| KRc::strong_count(b) > 2);
        let total = self.write_total.replace(u64::MAX);
        if total != u64::MAX && (whole || append) {
            let fin = if whole { total } else { old_len.saturating_add(total) };
            let base = if shared { inner.content } else { inner.content - old_len };
            if base.saturating_add(fin) > self.content_cap.get() {
                return Err(Code::NoSpace);
            }
        }
        let start = match offset { Some(o) => o, None if truncate => 0, None => old_len };
        let end = start.checked_add(bytes.len() as u64).ok_or(Code::NoSpace)?;
        let new_len = if truncate { end } else { end.max(old_len) };
        let retained = if shared { inner.content + new_len } else { inner.content - old_len + new_len };
        if retained > self.content_cap.get() {
            return Err(Code::NoSpace);
        }
        let write = |d: &mut KChunks| -> Result<(), Code> {
            d.try_write_at(start, bytes).map_err(map_mem)?;
            if truncate {
                d.truncate(end);
            }
            Ok(())
        };
        match old {
            Some(b) if !shared => write(&mut b.borrow_mut())?,
            old => {
                let body = new_body(&self.budget)?;
                if let Some(b) = old.filter(|_| !whole) {
                    *body.borrow_mut() = b.borrow().try_clone().map_err(map_mem)?;
                }
                write(&mut body.borrow_mut())?;
                if exists {
                    inner.map.get_mut(key.as_slice()).ok_or(Code::Io)?.content = Content::File(body);
                } else {
                    self.make_parents(inner, &key)?;
                    let k = bytes_in(&key, &self.budget).map_err(map_mem)?;
                    inner.map.try_insert(k, Node { content: Content::File(body), mode: 0o644, mtime_ms: 0, ino: 0 }).map_err(map_mem)?;
                }
            }
        }
        inner.content = retained;
        let ino = inner.next_ino;
        let n = inner.map.get_mut(key.as_slice()).ok_or(Code::Io)?;
        if whole {
            n.mode = mode.unwrap_or(0o644);
        } else if let Some(m) = mode {
            n.mode = m;
        }
        if let Some(t) = mtime_ms {
            n.mtime_ms = t;
        }
        // A standalone write or a copy-on-write split gives the entry a new identity.
        if whole || append || shared || !exists {
            n.ino = ino;
            inner.next_ino += 1;
        }
        self.mark(&key, false)?;
        Ok(Ok_::None)
    }

    #[cfg(feature = "test-commands")]
    pub(crate) fn allocate_file(&self, path: &[u8], len: u64) -> MemResult<bool> {
        let path = self.norm(path).map_err(|_| MemError::Ceiling)?;
        let mut inner = self.inner.borrow_mut();
        if inner.map.get(path.as_slice()).is_some_and(|n| n.kind() == Kind::Dir) {
            return Ok(false);
        }
        if len > self.budget.cap().saturating_sub(self.budget.used()) {
            return Err(MemError::Limit(self.budget.limit()));
        }
        let path = bytes_in(&path, &self.budget)?;
        let ino = inner.next_ino;
        let body = new_body(&self.budget).map_err(|_| MemError::Limit(self.budget.limit()))?;
        // Extending an empty sequence zero-fills its chunks after the allocation succeeds.
        body.borrow_mut().try_write_at(len, &[])?;
        inner.map.try_insert(path, Node { content: Content::File(body), mode: 0o644, mtime_ms: 0, ino })?;
        inner.next_ino += 1;
        Ok(true)
    }

    fn symlink(&self, target: &[u8], link: &[u8]) -> Result<Ok_, Code> {
        let p = self.local_path(link)?;
        let mut inner = self.inner.borrow_mut();
        if inner.map.contains_key(p.as_slice()) {
            return Err(Code::Exists);
        }
        let stored = bytes_in(target, &self.budget).map_err(map_mem)?;
        self.make_parents(&mut inner, &p)?;
        self.insert(&mut inner, &p, Content::Link(stored), 0o777, 0)
    }

    /// Literal path. An existing parent entry of any kind suffices; `recursive` supplies missing ones.
    fn mkdir(&self, path: &[u8], recursive: bool, mode: u32) -> Result<Ok_, Code> {
        let p = self.local_path(path)?;
        self.mkdir_key(&p, recursive, mode)
    }

    /// `mkdir` at a key `local_path` has already given (or would give unchanged, see `create_new_dir`).
    fn mkdir_key(&self, p: &[u8], recursive: bool, mode: u32) -> Result<Ok_, Code> {
        let mut inner = self.inner.borrow_mut();
        if let Some(n) = inner.map.get(p) {
            return if recursive && n.kind() != Kind::File { Ok(Ok_::None) } else { Err(Code::Exists) };
        }
        if self.parent(p).is_some_and(|parent| !inner.map.contains_key(parent)) {
            if !recursive {
                return Err(Code::NotFound);
            }
            self.make_parents(&mut inner, p)?;
        }
        self.insert_dir(&mut inner, p, mode)?;
        Ok(Ok_::None)
    }

    /// The parent path is resolved, never the leaf: any entry there, even a dangling link, exists.
    fn create_exclusive(&self, path: &[u8], mode: u32, directory: bool) -> Result<Ok_, Code> {
        let p = self.local_path(path)?;
        let mut inner = self.inner.borrow_mut();
        let key = self.walk_links(&inner, &p, false)?;
        if inner.map.contains_key(key.as_slice()) {
            return Err(Code::Exists);
        }
        match self.parent(&key).filter(|q| *q != b"/").map(|q| inner.map.get(q)) {
            Some(None) => return Err(Code::NotFound),
            Some(Some(n)) if n.kind() != Kind::Dir => return Err(Code::NotDirectory),
            _ => {}
        }
        let content = if directory { Content::Dir } else { Content::File(new_body(&self.budget)?) };
        self.insert(&mut inner, &key, content, mode, 0)
    }

    fn insert(&self, inner: &mut Inner, path: &[u8], content: Content, mode: u32, mtime_ms: i64) -> Result<Ok_, Code> {
        let key = bytes_in(path, &self.budget).map_err(map_mem)?;
        let ino = inner.next_ino;
        inner.map.try_insert(key, Node { content, mode, mtime_ms, ino }).map_err(map_mem)?;
        inner.next_ino += 1;
        self.mark(path, false)?;
        Ok(Ok_::None)
    }

    /// Direct copy or move on literal keys (spec 5.1 tables). Entries are visited in key order, so a
    /// directory precedes its descendants; a failure keeps the changes already made.
    fn transfer(&self, src: &[u8], dst: &[u8], recursive: bool, mv: bool) -> Result<Ok_, Code> {
        let (s, d) = (self.local_path(src)?, self.local_path(dst)?);
        if mv && s == d {
            return Ok(Ok_::None);
        }
        let mut guard = self.inner.borrow_mut();
        let inner = &mut *guard;
        let is_dir = inner.map.get(s.as_slice()).ok_or(Code::NotFound)?.kind() == Kind::Dir;
        let prefix = Self::prefix_of(&s, &self.scratch)?;
        if is_dir && !mv && !recursive {
            return Err(Code::IsDirectory);
        }
        if is_dir && (d == s || d.starts_with(prefix.as_slice())) {
            return Err(Code::Invalid);
        }
        let mut keys: KVec<KBytes> = KVec::new_in(&self.scratch);
        keys.try_push(bytes_in(&s, &self.scratch).map_err(map_mem)?).map_err(map_mem)?;
        if is_dir {
            for k in inner.map.keys().filter(|k| k.starts_with(prefix.as_slice())) {
                keys.try_push(bytes_in(k, &self.scratch).map_err(map_mem)?).map_err(map_mem)?;
            }
        }
        self.make_parents(inner, &d)?;
        for k in keys.iter() {
            let mut to = bytes_in(&d, &self.budget).map_err(map_mem)?;
            to.try_extend_from_slice(&k[s.len()..]).map_err(map_mem)?;
            self.place(inner, k, to, mv)?;
        }
        if mv {
            for k in keys.iter().rev() {
                if inner.map.get(k.as_slice()).is_some_and(|n| n.kind() == Kind::Dir) {
                    inner.map.remove(k.as_slice());
                    self.mark(k, true)?;
                }
            }
        }
        Ok(Ok_::None)
    }

    /// One entry of a transfer. A directory merges into a directory or a link and collides with a file;
    /// any other entry replaces the destination entry (whose descendants stay).
    fn place(&self, inner: &mut Inner, from: &[u8], to: KBytes, mv: bool) -> Result<(), Code> {
        let src = inner.map.get(from).ok_or(Code::NotFound)?;
        let dst = inner.map.get(to.as_slice());
        if src.kind() == Kind::Dir {
            return match dst.map(Node::kind) {
                None => self.insert(inner, &to, Content::Dir, 0o755, 0).map(drop),
                Some(Kind::File) => Err(Code::Exists),
                Some(_) => Ok(()),
            };
        }
        let node = if mv {
            self.mark(from, true)?;
            inner.map.remove(from).ok_or(Code::Io)?
        } else {
            let content = match &src.content {
                Content::File(b) => {
                    let len = b.borrow().len();
                    let credit = match dst.map(|n| &n.content) {
                        Some(Content::File(o)) if KRc::strong_count(o) == 1 => o.borrow().len(),
                        _ => 0,
                    };
                    if inner.content - credit + len > self.content_cap.get() {
                        return Err(Code::NoSpace);
                    }
                    let body = new_body(&self.budget)?;
                    *body.borrow_mut() = b.borrow().try_clone().map_err(map_mem)?;
                    inner.content += len;
                    Content::File(body)
                }
                Content::Link(t) => Content::Link(bytes_in(t, &self.budget).map_err(map_mem)?),
                Content::Lazy(t) => Content::Lazy(bytes_in(t, &self.budget).map_err(map_mem)?),
                Content::Dir => return Err(Code::Io),
            };
            let node = Node { content, mode: src.mode, mtime_ms: src.mtime_ms, ino: inner.next_ino };
            inner.next_ino += 1;
            node
        };
        self.mark(&to, false)?;
        let old = inner.map.try_insert(to, node).map_err(map_mem)?;
        release(&mut inner.content, old);
        Ok(())
    }

    /// Literal paths. The new entry shares the body, mode, mtime and identity of a regular file.
    fn hard_link(&self, existing: &[u8], new: &[u8]) -> Result<Ok_, Code> {
        let (src, dst) = (self.local_path(existing)?, self.local_path(new)?);
        let mut inner = self.inner.borrow_mut();
        let n = inner.map.get(src.as_slice()).ok_or(Code::NotFound)?;
        let (body, mode, mtime_ms, ino) = match &n.content {
            Content::File(b) => (b.clone(), n.mode, n.mtime_ms, n.ino),
            Content::Lazy(_) => return Err(self.materialized(n, &src).err().unwrap_or(Code::Io)),
            Content::Dir | Content::Link(_) => return Err(Code::Permission),
        };
        if inner.map.contains_key(dst.as_slice()) {
            return Err(Code::Exists);
        }
        self.make_parents(&mut inner, &dst)?;
        let key = bytes_in(&dst, &self.budget).map_err(map_mem)?;
        inner.map.try_insert(key, Node { content: Content::File(body), mode, mtime_ms, ino }).map_err(map_mem)?;
        self.mark(&dst, false)?;
        Ok(Ok_::None)
    }

    /// Follows links (V15 for `chmod`); updates the target's mode or mtime.
    fn set_meta(&self, path: &[u8], mode: Option<u32>, mtime_ms: Option<i64>) -> Result<Ok_, Code> {
        let p = self.local_path(path)?;
        let mut inner = self.inner.borrow_mut();
        let key = self.walk_links(&inner, &p, true)?;
        let n = inner.map.get_mut(key.as_slice()).ok_or(Code::NotFound)?;
        n.mode = mode.unwrap_or(n.mode);
        n.mtime_ms = mtime_ms.unwrap_or(n.mtime_ms);
        self.mark(&key, false)?;
        Ok(Ok_::None)
    }

    /// A whole write of `data` at `key` that creates a new file, taken without the ordinary path's
    /// normalization and link walk. It applies only when that walk is the identity: `key` is a
    /// normalized absolute key on a volume with no mount, no pending write total, no entry at `key`
    /// and a directory at its parent. The result is then the ordinary write's: the same node, inode,
    /// mode, content account and mark. `None` otherwise, and the caller takes the ordinary write.
    pub fn create_new_file(&self, key: &[u8], data: &[u8]) -> Option<Result<(), Code>> {
        if !self.mounts.borrow().is_empty() || !self.vmounts.borrow().is_empty() || self.write_total.get() != u64::MAX {
            return None;
        }
        let parent = self.parent(key).filter(|_| key.len() > 1 && !key.ends_with(b"/"))?;
        let mut inner = self.inner.borrow_mut();
        if inner.map.contains_key(key) || !inner.map.get(parent).is_some_and(|n| n.kind() == Kind::Dir) {
            return None;
        }
        Some((|| {
            let retained = inner.content + data.len() as u64;
            if retained > self.content_cap.get() {
                return Err(Code::NoSpace);
            }
            let body = new_body(&self.budget)?;
            body.borrow_mut().try_write_at(0, data).map_err(map_mem)?;
            let k = bytes_in(key, &self.budget).map_err(map_mem)?;
            let ino = inner.next_ino;
            inner.map.try_insert(k, Node { content: Content::File(body), mode: 0o644, mtime_ms: 0, ino }).map_err(map_mem)?;
            inner.next_ino += 1;
            inner.content = retained;
            drop(inner);
            self.mark(key, false)
        })())
    }

    /// A directory at `key` created without the ordinary call's normalization and mount resolution. It
    /// applies only when `local_path(key)` is `key` itself: a normalized absolute key (no empty, `.` or
    /// `..` component, no trailing slash, no NUL, nothing below the shared `/dev/fd`) on a volume with
    /// no mount and no `/dev/fd` namespace. It then runs the ordinary recursive `mkdir`'s own body at
    /// that key, so nodes, inodes, mode, marks and every error are the ordinary call's. `None`
    /// otherwise, and the caller takes the ordinary call.
    pub fn create_new_dir(&self, key: &[u8], mode: u32) -> Option<Result<(), Code>> {
        if !self.mounts.borrow().is_empty() || !self.vmounts.borrow().is_empty() || self.fd_view().0 != 0 {
            return None;
        }
        if key.len() < 2 || !key.starts_with(b"/") || key.ends_with(b"/") || key.contains(&0)
            || key.starts_with(b"/dev/fd/")
        {
            return None;
        }
        if key.split(|&c| c == b'/').skip(1).any(|c| c.is_empty() || c == b"." || c == b"..") {
            return None;
        }
        Some(self.mkdir_key(key, true, mode).map(|_| ()))
    }

    fn insert_dir(&self, inner: &mut Inner, path: &[u8], mode: u32) -> Result<(), Code> {
        let key = bytes_in(path, &self.budget).map_err(map_mem)?;
        let ino = inner.next_ino;
        inner.map.try_insert(key, Node { content: Content::Dir, mode, mtime_ms: 0, ino }).map_err(map_mem)?;
        inner.next_ino += 1;
        self.mark(path, false)
    }

    fn remove(&self, path: &[u8], recursive: bool, force: bool) -> Result<Ok_, Code> {
        let p = self.local_path(path)?;
        let mut inner = self.inner.borrow_mut();
        let Some(n) = inner.map.get(p.as_slice()) else {
            return if force { Ok(Ok_::None) } else { Err(Code::NotFound) };
        };
        if n.kind() == Kind::Dir {
            let prefix = Self::prefix_of(&p, &self.scratch)?;
            let mut doomed: KVec<KBytes> = KVec::new_in(&self.scratch);
            for k in inner.map.keys() {
                if k.starts_with(prefix.as_slice()) {
                    if !recursive {
                        return Err(Code::NotEmpty);
                    }
                    doomed.try_push(bytes_in(k, &self.scratch).map_err(map_mem)?).map_err(map_mem)?;
                }
            }
            for k in doomed.iter() {
                let gone = inner.map.remove(k.as_slice());
                release(&mut inner.content, gone);
                self.mark(k, true)?;
            }
        }
        let gone = inner.map.remove(p.as_slice());
        release(&mut inner.content, gone);
        self.mark(&p, true)?;
        Ok(Ok_::None)
    }
}

fn stat_of(n: &Node, dev: u64) -> Stat {
    Stat { kind: n.kind(), size: n.size(), mode: n.mode, mtime_ms: n.mtime_ms, dev, ino: n.ino }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The one place test unwraps panic: `expect_ok` fails the test with the error shown.
    trait ExpectOk<T> {
        fn expect_ok(self) -> T;
    }
    impl<T, E: std::fmt::Debug> ExpectOk<T> for Result<T, E> {
        fn expect_ok(self) -> T {
            match self {
                Ok(v) => v,
                Err(e) => panic!("{e:?}"),
            }
        }
    }
    impl<T> ExpectOk<T> for Option<T> {
        fn expect_ok(self) -> T {
            match self {
                Some(v) => v,
                None => panic!("none"),
            }
        }
    }

    fn vol(max: u64) -> Vfs {
        crate::mem::testing::reset(1 << 30);
        Vfs::create(max, LimitId(30)).expect_ok()
    }

    fn write(v: &Vfs, p: &[u8], d: &[u8]) -> Result<Ok_, Code> {
        v.op(Op::WriteFile { path: p, data: d, offset: Some(0), truncate: true, mode: None, mtime_ms: None })
    }

    /// Every observable of a volume: each entry with its kind, inode, mode, mtime and bytes, the
    /// content account, the next inode and the changed set.
    fn state(v: &Vfs) -> std::vec::Vec<std::vec::Vec<u8>> {
        let inner = v.inner.borrow();
        let mut out = std::vec::Vec::new();
        for (k, n) in inner.map.iter() {
            let mut row = k.as_slice().to_vec();
            row.extend(format!(" {:?} {} {:o} {}", n.kind(), n.ino, n.mode, n.mtime_ms).bytes());
            if let Content::File(b) = &n.content {
                let b = b.borrow();
                let mut buf = std::vec![0u8; b.len() as usize];
                b.read_at(0, &mut buf);
                row.push(b' ');
                row.extend(buf);
            }
            out.push(row);
        }
        out.push(format!("content {} next {}", inner.content, inner.next_ino).into_bytes());
        drop(inner);
        for e in v.peek_dirty().expect_ok().iter() {
            out.push([b"dirty ".as_slice(), e.path.as_slice(), if e.removed { b" -" } else { b" +" }].concat());
        }
        out
    }

    #[test]
    fn create_new_file_matches_the_ordinary_whole_write() {
        let setup = |v: &Vfs| {
            v.op(Op::Mkdir { path: b"/bin", recursive: true, mode: Some(0o755) }).expect_ok();
            v.op(Op::Mkdir { path: b"/usr/bin", recursive: true, mode: Some(0o755) }).expect_ok();
        };
        let files: [(&[u8], &[u8]); 4] = [(b"/bin/ls", b"#!/bin/bash\nls\n"), (b"/usr/bin/ls", b"x"), (b"/bin/empty", b""), (b"/top", b"t")];
        let (fast, slow) = (vol(1 << 20), vol(1 << 20));
        setup(&fast);
        setup(&slow);
        let mut results = std::vec::Vec::new();
        for (path, data) in files {
            results.push(fast.create_new_file(path, data));
            write(&slow, path, data).expect_ok();
        }
        assert_eq!(results, [Some(Ok(())); 4]);
        assert_eq!(state(&fast), state(&slow));
    }

    #[test]
    fn create_new_dir_is_the_ordinary_recursive_mkdir_where_it_applies() {
        let (fast, slow) = (vol(1 << 20), vol(1 << 20));
        write(&fast, b"/f", b"x").expect_ok();
        write(&slow, b"/f", b"x").expect_ok();
        let mut fast_out = std::vec::Vec::new();
        let mut slow_out = std::vec::Vec::new();
        for key in [b"/a/b/c".as_slice(), b"/usr/bin", b"/a", b"/f", b"/f/x"] {
            fast_out.push(fast.create_new_dir(key, 0o755));
            slow_out.push(Some(slow.op(Op::Mkdir { path: key, recursive: true, mode: Some(0o755) }).map(|_| ())));
        }
        // A missing chain, a missing single directory, an existing directory, a file, and a child of a
        // file: the ordinary recursive call's answers, error for error.
        assert_eq!(fast_out, [Some(Ok(())), Some(Ok(())), Some(Ok(())), Some(Err(Code::Exists)), Some(Ok(()))]);
        assert_eq!(fast_out, slow_out);
        assert_eq!(state(&fast), state(&slow));
        // A key whose ordinary walk is not the identity takes the ordinary call: a relative key, an
        // empty, `.` or `..` component, the root, a trailing slash, a NUL, a place below `/dev/fd`.
        let v = vol(1 << 20);
        for key in [b"".as_slice(), b"d", b"/", b"/d/", b"/a\0b", b"/a//b", b"/a/./b", b"/a/../b", b"/.", b"/..", b"/dev/fd/3"] {
            assert_eq!(v.create_new_dir(key, 0o755), None, "{:?}", String::from_utf8_lossy(key));
        }
        // `/dev/fd` itself and a directory below a link parent stay the ordinary call's answers: the
        // ordinary `mkdir` is literal, so a link parent does not redirect it.
        let (fast2, slow2) = (vol(1 << 20), vol(1 << 20));
        for v in [&fast2, &slow2] {
            v.op(Op::Symlink { source: b"/x", target: b"/l" }).expect_ok();
        }
        for key in [b"/dev/fd".as_slice(), b"/l/sub", b"/l"] {
            assert_eq!(
                fast2.create_new_dir(key, 0o755),
                Some(slow2.op(Op::Mkdir { path: key, recursive: true, mode: Some(0o755) }).map(|_| ())),
                "{:?}", String::from_utf8_lossy(key)
            );
        }
        assert_eq!(state(&fast2), state(&slow2));
        // A namespace makes `/dev/fd/<n>` other than the walk's identity, and a mount makes the walk resolve.
        v.set_fd_ns(3, 1);
        assert_eq!(v.create_new_dir(b"/d", 0o755), None);
        v.set_fd_ns(0, 0);
        v.mount_host(b"/m", 1).expect_ok();
        assert_eq!(v.create_new_dir(b"/d", 0o755), None);
    }

    #[test]
    fn create_new_file_declines_every_case_the_path_walk_could_change() {
        let v = vol(1 << 20);
        v.op(Op::Mkdir { path: b"/d", recursive: true, mode: None }).expect_ok();
        write(&v, b"/f", b"f").expect_ok();
        v.op(Op::Symlink { source: b"/d", target: b"/l" }).expect_ok();
        // An existing entry, a missing parent, a file parent, a link parent, the root, a trailing slash.
        for key in [b"/f".as_slice(), b"/missing/x", b"/f/x", b"/l/x", b"/", b"/d/"] {
            assert_eq!(v.create_new_file(key, b"y"), None, "{}", String::from_utf8_lossy(key));
        }
        // A pending write total belongs to the ordinary write that consumes it.
        v.write_total.set(1);
        let mut declined = std::vec![v.create_new_file(b"/d/x", b"y")];
        v.write_total.set(u64::MAX);
        // A mount anywhere, a kernel volume mount or a host mount, declines: the ordinary walk resolves it.
        let k = vol(1 << 20);
        k.op(Op::Mkdir { path: b"/d", recursive: true, mode: None }).expect_ok();
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).expect_ok();
        k.mount_vfs(b"/k", KRc::try_new_in(vol(1 << 20), &meta).ok().expect_ok()).expect_ok();
        declined.push(k.create_new_file(b"/d/x", b"y"));
        v.mount_host(b"/m", 1).expect_ok();
        declined.push(v.create_new_file(b"/d/x", b"y"));
        assert_eq!(declined, [None, None, None]);
        // The content cap still binds on the fast path.
        let small = vol(1 << 20);
        small.content_cap.set(4);
        small.op(Op::Mkdir { path: b"/d", recursive: true, mode: None }).expect_ok();
        assert_eq!(
            (small.create_new_file(b"/d/x", b"12345"), write(&small, b"/d/x", b"12345").err()),
            (Some(Err(Code::NoSpace)), Some(Code::NoSpace))
        );
    }

    /// The default shell configuration of `__restore_default`, for the layout tests below.
    fn default_cfg() -> crate::shell::Config<'static> {
        crate::shell::Config {
            profile: 1, grants: crate::shell::G_CUSTOM, default_layout: true, cwd: Some(b"/home/user"),
            ..Default::default()
        }
    }

    /// The ordinary calls `Shell::create` issues for the default layout, in its order: the reference the
    /// fast default layout must reproduce entry for entry, inode for inode, byte for byte.
    fn ordinary_default_layout(v: &Vfs, commands: &[&str]) {
        let mkdir = |p: &[u8]| v.op(Op::Mkdir { path: p, recursive: true, mode: Some(0o755) }).expect_ok();
        mkdir(b"/bin");
        mkdir(b"/usr/bin");
        mkdir(b"/home/user");
        mkdir(b"/tmp");
        mkdir(b"/dev/fd");
        for p in [b"/dev/null".as_slice(), b"/dev/zero", b"/dev/stdin", b"/dev/stdout", b"/dev/stderr"] {
            write(v, p, b"").expect_ok();
        }
        mkdir(b"/proc/self/fd");
        for (p, d) in [
            (b"/proc/version".as_slice(), b"Linux version 5.15.0-generic (just-bash) #1 SMP PREEMPT\n".as_slice()),
            (b"/proc/self/exe", b"/bin/bash"),
            (b"/proc/self/cmdline", b"bash\0"),
            (b"/proc/self/comm", b"bash\n"),
            (b"/proc/self/status", b"Name:\tbash\nState:\tR (running)\nPid:\t1\nPPid:\t0\nUid:\t1000\t1000\t1000\t1000\nGid:\t1000\t1000\t1000\t1000\n"),
            (b"/proc/self/fd/0", b"/dev/stdin"),
            (b"/proc/self/fd/1", b"/dev/stdout"),
            (b"/proc/self/fd/2", b"/dev/stderr"),
        ] {
            write(v, p, d).expect_ok();
        }
        for name in commands {
            let body = format!("#!/bin/bash\n# Built-in command: {name}\n");
            for dir in ["/bin", "/usr/bin"] {
                write(v, format!("{dir}/{name}").as_bytes(), body.as_bytes()).expect_ok();
            }
        }
        // `Shell::create` clears the layout dirt of a volume that started pristine.
        v.clear_dirty();
    }

    #[test]
    fn the_default_layout_matches_the_ordinary_call_sequence() {
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).expect_ok();
        let fast = KRc::try_new_in(vol(1 << 20), &meta).ok().expect_ok();
        let ordinary = vol(1 << 20);
        let shell = crate::shell::Shell::create(fast.clone(), &default_cfg(), 1 << 40).expect_ok();
        let names: std::vec::Vec<&str> = shell.commands.iter().map(|c| c.name).collect();
        ordinary_default_layout(&ordinary, &names);
        assert_eq!(state(&fast), state(&ordinary));
    }

    /// The recorded form of the default layout, stopped at its first refusal and with no dirt cleared:
    /// the state a layout refused part-way must leave, changed set included. The stubs stay best effort
    /// and run only once every step before them held, as in `Shell::layout`.
    fn recorded_default_layout(v: &Vfs, commands: &[&str]) {
        let steps = || -> Result<(), Code> {
            let mkdir = |p: &[u8]| v.op(Op::Mkdir { path: p, recursive: true, mode: Some(0o755) }).map(drop);
            mkdir(b"/bin")?;
            mkdir(b"/usr/bin")?;
            mkdir(b"/home/user")?;
            mkdir(b"/tmp")?;
            mkdir(b"/dev/fd")?;
            for p in [b"/dev/null".as_slice(), b"/dev/zero", b"/dev/stdin", b"/dev/stdout", b"/dev/stderr"] {
                write(v, p, b"")?;
            }
            mkdir(b"/proc/self/fd")?;
            for (p, d) in [
                (b"/proc/version".as_slice(), b"Linux version 5.15.0-generic (just-bash) #1 SMP PREEMPT\n".as_slice()),
                (b"/proc/self/exe", b"/bin/bash"),
                (b"/proc/self/cmdline", b"bash\0"),
                (b"/proc/self/comm", b"bash\n"),
                (b"/proc/self/status", b"Name:\tbash\nState:\tR (running)\nPid:\t1\nPPid:\t0\nUid:\t1000\t1000\t1000\t1000\nGid:\t1000\t1000\t1000\t1000\n"),
                (b"/proc/self/fd/0", b"/dev/stdin"),
                (b"/proc/self/fd/1", b"/dev/stdout"),
                (b"/proc/self/fd/2", b"/dev/stderr"),
            ] {
                write(v, p, d)?;
            }
            Ok(())
        };
        if steps().is_err() {
            return;
        }
        for name in commands {
            let body = format!("#!/bin/bash\n# Built-in command: {name}\n");
            for dir in ["/bin", "/usr/bin"] {
                let _ = write(v, format!("{dir}/{name}").as_bytes(), body.as_bytes());
            }
        }
    }

    #[test]
    fn a_refused_default_layout_matches_the_recorded_call_sequence() {
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).expect_ok();
        let big = KRc::try_new_in(vol(1 << 20), &meta).ok().expect_ok();
        let shell = crate::shell::Shell::create(big, &default_cfg(), 1 << 40).expect_ok();
        let names: std::vec::Vec<&str> = shell.commands.iter().map(|c| c.name).collect();
        let fast = KRc::try_new_in(vol(4096), &meta).ok().expect_ok();
        assert!(crate::shell::Shell::create(fast.clone(), &default_cfg(), 1 << 40).is_err());
        let recorded = vol(4096);
        recorded_default_layout(&recorded, &names);
        // Entries, inodes, the content account and the changed set of the refused fast layout are the
        // recorded sequence's, dirty path for dirty path.
        assert_eq!(state(&fast), state(&recorded));
    }

    #[test]
    fn a_single_entry_volume_that_is_not_the_root_keeps_the_recorded_layout() {
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).expect_ok();
        let v = KRc::try_new_in(vol(1 << 20), &meta).ok().expect_ok();
        {
            let mut inner = v.inner.borrow_mut();
            inner.map.remove(b"/".as_slice());
            let body = new_body(&v.budget).expect_ok();
            let key = bytes_in(b"/bin", &v.budget).expect_ok();
            inner.map.try_insert(key, Node { content: Content::File(body), mode: 0o644, mtime_ms: 0, ino: 2 }).expect_ok();
            inner.next_ino = 3;
        }
        // One entry and nothing pending, so `is_pristine`, but the entry is a file where a system
        // directory belongs: the probes and the recorded marks of the ordinary layout still apply.
        assert!(v.is_pristine() && !v.only_root());
        let before = state(&v);
        let err = crate::shell::Shell::create(v.clone(), &default_cfg(), 1 << 40).err().expect_ok();
        assert!(format!("{err:?}").contains("system directory is a file"), "{err:?}");
        assert_eq!(state(&v), before);
    }

    #[test]
    fn a_refused_default_layout_records_the_dirt_it_created() {
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).expect_ok();
        let v = KRc::try_new_in(vol(4096), &meta).ok().expect_ok();
        assert!(crate::shell::Shell::create(v.clone(), &default_cfg(), 1 << 40).is_err());
        let created: std::vec::Vec<std::vec::Vec<u8>> =
            v.inner.borrow().map.keys().map(|k| k.as_slice().to_vec()).filter(|k| k != b"/").collect();
        let dirt: std::vec::Vec<std::vec::Vec<u8>> =
            v.peek_dirty().expect_ok().iter().map(|e| e.path.as_slice().to_vec()).collect();
        assert!(created.len() < 40 && !created.is_empty(), "{} entries", created.len());
        assert_eq!(dirt, created);
    }

    #[test]
    fn host_view_needs_exactly_one_waiter_with_live_fds() {
        let (a, b, c) = ((3, 1u64 << 63), (4, 1u64 << 62), (5, 0u64));
        let pairs: std::vec::Vec<_> = [[a, b], [a, c], [c, a], [c, c]].iter().map(|two| host_view(2, two)).collect();
        assert_eq!(
            [host_view(0, &[]), host_view(1, &[a]), host_view(1, &[c]), host_view(1, &[]), host_view(2, &[a]), host_view(3, &[a, b, c])],
            [(0, 0), a, (0, 0), (0, 0), (0, 0), (0, 0)]
        );
        assert_eq!(pairs, [(0, 0); 4]);
    }

    #[test]
    fn dev_fd_is_private_to_its_namespace() {
        let v = vol(1 << 20);
        v.set_fd_ns(3, 1 << 63);
        v.op(Op::Mkdir { path: b"/dev/fd", recursive: true, mode: None }).expect_ok();
        write(&v, b"/dev/fd/63", b"A").expect_ok();
        assert!(matches!(write(&v, b"/dev/fd/a", b"x"), Err(Code::NotFound)));
        assert_eq!(read(&v, b"/dev/fd/63").expect_ok(), b"A");
        v.set_fd_ns(4, 1 << 63);
        assert_eq!(read(&v, b"/dev/fd/63"), Err(Code::NotFound));
        assert_eq!(read(&v, b"/dev/fd\x003/63"), Err(Code::NotFound));
        let list = entries(&v, Op::ReadDir(b"/dev")).expect_ok();
        assert!(list.iter().all(|(n, _)| !n.contains(&0)));
        // Between slices only a fiber waiting on a custom command lends its view to host calls.
        v.set_fd_ns(0, 0);
        v.host_wait(3, 1 << 63, true);
        assert_eq!(read(&v, b"/dev/fd/63").expect_ok(), b"A");
        // A second waiter, even one without live fds, hides it from every host call.
        v.host_wait(4, 0, true);
        assert_eq!(read(&v, b"/dev/fd/63"), Err(Code::NotFound));
        v.host_release(4);
        assert_eq!(read(&v, b"/dev/fd/63").expect_ok(), b"A");
        v.host_release(3);
        assert_eq!(read(&v, b"/dev/fd/63"), Err(Code::NotFound));
        v.op(Op::Mkdir { path: b"/dev/fd", recursive: true, mode: None }).expect_ok();
        // With no live entry a fiber sees the shared, empty `/dev/fd` and nothing below it.
        v.set_fd_ns(4, 0);
        assert!(matches!(v.op(Op::ReadDir(b"/dev/fd")), Ok(Ok_::Entries(l)) if l.is_empty()));
        assert!(matches!(write(&v, b"/dev/fd/x", b"x"), Err(Code::NotFound)));
    }

    fn read(v: &Vfs, p: &[u8]) -> Result<std::vec::Vec<u8>, Code> {
        match v.op(Op::ReadFile { path: p, offset: 0, len: 1 << 20 })? {
            Ok_::Data(d) => Ok(d.as_slice().to_vec()),
            _ => unreachable!(),
        }
    }

    fn info(v: &Vfs, op: Op<'_>) -> Result<Stat, Code> {
        match v.op(op)? {
            Ok_::Info(s) => Ok(s),
            _ => unreachable!(),
        }
    }

    fn path_of(v: &Vfs, op: Op<'_>) -> Result<std::vec::Vec<u8>, Code> {
        match v.op(op)? {
            Ok_::Path(p) => Ok(p.as_slice().to_vec()),
            _ => unreachable!(),
        }
    }

    fn entries(v: &Vfs, op: Op<'_>) -> Result<KVec<(KBytes, Kind)>, Code> {
        match v.op(op)? {
            Ok_::Entries(e) => Ok(e),
            _ => unreachable!(),
        }
    }

    fn entries_plus(v: &Vfs, op: Op<'_>) -> Result<KVec<(KBytes, Stat)>, Code> {
        match v.op(op)? {
            Ok_::EntriesPlus(e) => Ok(e),
            _ => unreachable!(),
        }
    }

    fn all_paths(v: &Vfs) -> Result<KVec<KBytes>, Code> {
        match v.op(Op::AllPaths)? {
            Ok_::Paths(p) => Ok(p),
            _ => unreachable!(),
        }
    }

    fn link(v: &Vfs, target: &[u8], at: &[u8]) -> Result<Ok_, Code> {
        v.op(Op::Symlink { source: target, target: at })
    }

    #[test]
    fn symlinks_resolve_per_component_and_by_whole_key() {
        let v = vol(1 << 20);
        write(&v, b"/dir/target.txt", b"hello").expect_ok();
        link(&v, b"target.txt", b"/dir/rel.txt").expect_ok();
        link(&v, b"/dir/rel.txt", b"/abs.txt").expect_ok();
        assert_eq!(read(&v, b"/abs.txt").expect_ok(), b"hello");
        assert_eq!(info(&v, Op::Lstat(b"/abs.txt")).expect_ok().size, 12);
        assert_eq!(info(&v, Op::Lstat(b"/abs.txt")).expect_ok().kind, Kind::Symlink);
        assert_eq!(path_of(&v, Op::RealPath(b"/abs.txt")).expect_ok(), b"/dir/target.txt");
        assert_eq!(path_of(&v, Op::ReadLink(b"/dir/rel.txt")).expect_ok(), b"target.txt");
        assert!(matches!(v.op(Op::ReadLink(b"/dir")), Err(Code::Invalid)));
        link(&v, b"/nope", b"/dangling").expect_ok();
        assert!(matches!(v.op(Op::Exists(b"/dangling")), Ok(Ok_::Flag(false))));
        assert!(matches!(link(&v, b"/x", b"/dangling"), Err(Code::Exists)));
        assert!(matches!(v.op(Op::Exists(b"/bad\0")), Ok(Ok_::Flag(false))));
        // A parent alias resolves for reads but not for a literal directory listing.
        link(&v, b"dir", b"/alias").expect_ok();
        assert_eq!(read(&v, b"/alias/target.txt").expect_ok(), b"hello");
        assert!(matches!(v.op(Op::ReadDir(b"/alias")), Ok(Ok_::Entries(_))));
        // A link to the root makes child lookups miss (strict case 006).
        link(&v, b"/", b"/r").expect_ok();
        write(&v, b"/f", b"present").expect_ok();
        assert!(matches!(v.op(Op::Exists(b"/r/f")), Ok(Ok_::Flag(false))));
        assert!(matches!(v.op(Op::Lstat(b"/r/f")), Err(Code::NotFound)));
    }

    #[test]
    fn link_loops_and_depth() {
        let v = vol(1 << 20);
        link(&v, b"/b", b"/a").expect_ok();
        link(&v, b"/a", b"/b").expect_ok();
        assert!(matches!(v.op(Op::Stat(b"/a")), Err(Code::LinkLoop)));
        assert!(matches!(v.op(Op::ReadDir(b"/a")), Err(Code::LinkLoop)));
        assert!(matches!(v.op(Op::Lstat(b"/a/child")), Err(Code::LinkLoop)));
        assert!(matches!(v.op(Op::Exists(b"/a")), Ok(Ok_::Flag(false))));
        write(&v, b"/end", b"ok").expect_ok();
        for i in 0..42 {
            let next = if i == 41 { std::string::String::from("/end") } else { std::format!("/s{}", i + 1) };
            link(&v, next.as_bytes(), std::format!("/s{i}").as_bytes()).expect_ok();
        }
        assert_eq!(read(&v, b"/s3").expect_ok(), b"ok");
        assert!(matches!(v.op(Op::ReadFile { path: b"/s2", offset: 0, len: 9 }), Err(Code::LinkLoop)));
    }

    /// Every lookup is one work unit; `limit_link_hops` caps a window and `take_link_hops` reads it.
    #[test]
    fn link_resolution_is_bounded_and_charged() {
        let fmt = |p: &str, i: usize| std::format!("{p}{i}");
        let v = vol(1 << 22);
        let start = |v: &Vfs, cap| v.limit_link_hops(cap);
        // Deep chain: 39 hops resolve, the 40th of one component gives ELOOP.
        write(&v, b"/end", b"ok").expect_ok();
        for i in 0..42 {
            let next = if i == 41 { "/end".into() } else { fmt("/s", i + 1) };
            link(&v, next.as_bytes(), fmt("/s", i).as_bytes()).expect_ok();
        }
        start(&v, u64::MAX);
        assert_eq!(read(&v, b"/s3").expect_ok(), b"ok");
        assert_eq!(v.take_link_hops(), (39, false));
        assert!(matches!(v.op(Op::ReadFile { path: b"/s2", offset: 0, len: 9 }), Err(Code::LinkLoop)));
        assert_eq!(v.take_link_hops(), (40, false));
        // A listing follows a 42-link acyclic chain (no depth cap), within the window.
        v.op(Op::Mkdir { path: b"/dir", recursive: false, mode: None }).expect_ok();
        for i in 0..42 {
            let next = if i == 41 { "/dir".into() } else { fmt("/d", i + 1) };
            link(&v, next.as_bytes(), fmt("/d", i).as_bytes()).expect_ok();
        }
        start(&v, u64::MAX);
        assert!(matches!(v.op(Op::ReadDir(b"/d0")), Ok(Ok_::Entries(_))));
        assert_eq!(v.take_link_hops(), (42, false));
        start(&v, 10);
        assert!(matches!(v.op(Op::ReadDir(b"/d0")), Err(Code::TooLarge)));
        assert_eq!(v.take_link_hops(), (10, true));
        // Long path: three components of 39 hops each resolve (117 units); a 100-unit window refuses.
        for (j, (from, to)) in [("/a", "/A"), ("/A/b", "/B"), ("/B/c", "/C")].into_iter().enumerate() {
            if j < 2 {
                v.op(Op::Mkdir { path: to.as_bytes(), recursive: false, mode: None }).expect_ok();
            }
            for i in 0..39 {
                let next = if i == 38 { to.into() } else { fmt(from, i + 1) };
                link(&v, next.as_bytes(), fmt(from, i).as_bytes()).expect_ok();
            }
        }
        write(&v, b"/C", b"ok").expect_ok();
        start(&v, u64::MAX);
        assert_eq!(read(&v, b"/a0/b0/c0").expect_ok(), b"ok");
        assert_eq!(v.take_link_hops(), (117, false));
        start(&v, 100);
        assert!(matches!(v.op(Op::Stat(b"/a0/b0/c0")), Err(Code::TooLarge)));
        assert_eq!(v.take_link_hops(), (100, true));
        // A 1000-component path through a link back to its parent repeats at once: ELOOP in 2 hops.
        link(&v, b"/dir", b"/dir/l").expect_ok();
        let long = std::format!("/dir{}", "/l".repeat(1000));
        start(&v, u64::MAX);
        assert!(matches!(v.op(Op::Stat(long.as_bytes())), Err(Code::LinkLoop)));
        assert_eq!(v.take_link_hops(), (2, false));
        // Loop: the repeat is the third lookup, for resolution and for listings alike.
        link(&v, b"/y", b"/x").expect_ok();
        link(&v, b"/x", b"/y").expect_ok();
        for op in [Op::Stat(b"/x"), Op::ReadDir(b"/x")] {
            start(&v, u64::MAX);
            assert!(matches!(v.op(op), Err(Code::LinkLoop)));
            assert_eq!(v.take_link_hops(), (3, false));
        }
        // A kernel mount charges its hops to the volume that routed the operation.
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).expect_ok();
        let w = vol(1 << 20);
        w.mount_vfs(b"/m", KRc::try_new_in(v, &meta).ok().expect_ok()).expect_ok();
        start(&w, u64::MAX);
        assert!(matches!(w.op(Op::Stat(b"/m/x")), Err(Code::LinkLoop)));
        assert_eq!(w.take_link_hops(), (3, false));
    }

    #[test]
    fn a_reserved_write_checks_its_final_size_first() {
        let v = vol(1 << 20);
        v.set_content_cap(12);
        // A reserved chunked write that cannot fit fails on its first chunk and keeps the prior bytes.
        write(&v, b"/r", b"prior").expect_ok();
        v.reserve_write(13);
        assert!(matches!(write(&v, b"/r", b"1234"), Err(Code::NoSpace)));
        v.reserve_write(8);
        let append = Op::WriteFile { path: b"/r", data: b"+", offset: None, truncate: false, mode: None, mtime_ms: None };
        assert!(matches!(v.op(append), Err(Code::NoSpace)));
        assert_eq!(read(&v, b"/r").expect_ok(), b"prior");
        v.reserve_write(12);
        write(&v, b"/r", b"123").expect_ok();
        assert_eq!(v.retained_content_bytes(), 3);
    }

    #[test]
    fn hard_links_share_until_written_and_count_once() {
        let v = vol(1 << 20);
        v.set_content_cap(12);
        write(&v, b"/a", b"12345678").expect_ok();
        v.op(Op::HardLink { source: b"/a", target: b"/sub/b" }).expect_ok();
        let (ia, ib) = (info(&v, Op::Stat(b"/a")).expect_ok().ino, info(&v, Op::Stat(b"/sub/b")).expect_ok().ino);
        assert_eq!((ia == ib, v.retained_content_bytes()), (true, 8));
        v.op(Op::Remove { path: b"/a", recursive: false, force: false }).expect_ok();
        assert!(matches!(write(&v, b"/c", b"12345"), Err(Code::NoSpace)));
        write(&v, b"/c", b"1234").expect_ok();
        v.op(Op::Mkdir { path: b"/d", recursive: false, mode: None }).expect_ok();
        assert!(matches!(v.op(Op::HardLink { source: b"/d", target: b"/d2" }), Err(Code::Permission)));
        let v = vol(1 << 20);
        write(&v, b"/x", b"old").expect_ok();
        v.op(Op::HardLink { source: b"/x", target: b"/y" }).expect_ok();
        v.op(Op::WriteFile { path: b"/y", data: b"+", offset: None, truncate: false, mode: None, mtime_ms: None }).expect_ok();
        assert_eq!(
            (
                read(&v, b"/x").expect_ok(),
                read(&v, b"/y").expect_ok(),
                info(&v, Op::Stat(b"/x")).expect_ok().ino != info(&v, Op::Stat(b"/y")).expect_ok().ino
            ),
            (b"old".to_vec(), b"old+".to_vec(), true)
        );
    }

    #[test]
    fn writes_chmod_and_utimes_follow_links() {
        let v = vol(1 << 20);
        write(&v, b"/f", b"old").expect_ok();
        link(&v, b"/f", b"/s").expect_ok();
        write(&v, b"/s", b"new").expect_ok();
        assert_eq!(read(&v, b"/f").expect_ok(), b"new");
        v.op(Op::Chmod { path: b"/s", mode: 0o600 }).expect_ok();
        v.op(Op::Utimes { path: b"/s", atime_ms: 0, mtime_ms: 17 }).expect_ok();
        let (f, s) = (info(&v, Op::Stat(b"/f")).expect_ok(), info(&v, Op::Lstat(b"/s")).expect_ok());
        assert_eq!((f.mode, f.mtime_ms, s.kind, s.mode), (0o600, 17, Kind::Symlink, 0o777));
        link(&v, b"/new/file", b"/d").expect_ok();
        write(&v, b"/d", b"created").expect_ok();
        assert_eq!(read(&v, b"/new/file").expect_ok(), b"created");
        v.op(Op::Mkdir { path: b"/tmp", recursive: false, mode: None }).expect_ok();
        link(&v, b"/tmp", b"/tl").expect_ok();
        v.op(Op::CreateExclusive { path: b"/tl/priv", mode: 0o600, directory: false }).expect_ok();
        assert_eq!(info(&v, Op::Stat(b"/tmp/priv")).expect_ok().mode, 0o600);
        assert!(matches!(v.op(Op::CreateExclusive { path: b"/d", mode: 0, directory: false }), Err(Code::Exists)));
        assert!(matches!(v.op(Op::CreateExclusive { path: b"/no/f", mode: 0, directory: false }), Err(Code::NotFound)));
    }

    #[test]
    fn copy_and_rename() {
        let v = vol(1 << 20);
        v.set_content_cap(10);
        write(&v, b"/big", b"0123456789").expect_ok();
        v.op(Op::Rename { source: b"/big", target: b"/sub/moved" }).expect_ok();
        assert_eq!(read(&v, b"/sub/moved").expect_ok(), b"0123456789");
        assert!(matches!(v.op(Op::Copy { source: b"/sub/moved", target: b"/c", recursive: false }), Err(Code::NoSpace)));
        assert!(matches!(v.op(Op::Copy { source: b"/sub", target: b"/s2", recursive: false }), Err(Code::IsDirectory)));
        assert!(matches!(v.op(Op::Rename { source: b"/sub", target: b"/sub/x" }), Err(Code::Invalid)));
        v.op(Op::Rename { source: b"/sub", target: b"/dst" }).expect_ok();
        assert!(matches!(v.op(Op::Exists(b"/sub")), Ok(Ok_::Flag(false))));
        link(&v, b"/target", b"/l").expect_ok();
        v.op(Op::Copy { source: b"/l", target: b"/l2", recursive: false }).expect_ok();
        assert_eq!(path_of(&v, Op::ReadLink(b"/l2")).expect_ok(), b"/target");
        v.set_content_cap(100);
        v.op(Op::Copy { source: b"/dst", target: b"/l", recursive: true }).expect_ok();
        assert_eq!(path_of(&v, Op::ReadLink(b"/l")).expect_ok(), b"/target");
        assert!(matches!(v.op(Op::Lstat(b"/l/moved")), Err(Code::NotFound)));
    }

    #[test]
    fn lazy_stubs_report_tokens_and_materialize() {
        let v = vol(1 << 20);
        let token = path_of(&v, Op::WriteLazy { path: b"/dir/lazy", mode: 0o640, mtime_ms: Some(5) }).expect_ok();
        assert_eq!(token.split(|&c| c == 0).nth(4), Some(&b"/dir/lazy"[..]));
        assert!(matches!(v.op(Op::Exists(b"/dir/lazy")), Ok(Ok_::Flag(true))));
        assert!(matches!(v.op(Op::ReadDir(b"/dir")), Ok(Ok_::Entries(_))));
        match v.op_detailed(Op::Stat(b"/dir/lazy")) {
            Err((Code::Unsupported, t)) => assert_eq!(t.as_slice(), token.as_slice()),
            _ => panic!(),
        }
        assert!(matches!(v.op_detailed(Op::ReadDirPlus(b"/dir")), Err((Code::Unsupported, _))));
        v.op(Op::Copy { source: b"/dir/lazy", target: b"/copy", recursive: false }).expect_ok();
        let mut body = KChunks::new_in(&v.scratch);
        body.try_append(b"computed").expect_ok();
        v.materialize_lazy(&token, &mut body).expect_ok();
        assert_eq!(read(&v, b"/dir/lazy").expect_ok(), b"computed");
        assert!(matches!(info(&v, Op::Stat(b"/dir/lazy")), Ok(Stat { mode: 0o640, mtime_ms: 5, size: 8, .. })));
        assert!(matches!(v.op(Op::ReadFile { path: b"/copy", offset: 0, len: 9 }), Err(Code::Unsupported)));
        match v.op(Op::Walk { root: b"/", max_depth: 2, max_entries: 9 }) {
            Err(Code::Unsupported) => {}
            _ => panic!("the copied stub is still lazy"),
        }
        write(&v, b"/copy", b"x").expect_ok();
        let walked = entries_plus(&v, Op::Walk { root: b"/", max_depth: 1, max_entries: 9 }).expect_ok();
        assert_eq!(walked.iter().map(|(p, _)| p.as_slice().to_vec()).collect::<std::vec::Vec<_>>(), [b"/copy".to_vec(), b"/dir".to_vec()]);
        assert!(matches!(v.op(Op::Walk { root: b"/", max_depth: 2, max_entries: 2 }), Err(Code::TooLarge)));
    }

    #[test]
    fn dirty_paths_coalesce() {
        let v = vol(1 << 20);
        assert!(v.is_pristine());
        for _ in 0..1000 {
            write(&v, b"/a", b"x").expect_ok();
        }
        assert_eq!(v.take_dirty().expect_ok().len(), 1);
        v.op(Op::Rename { source: b"/a", target: b"/b" }).expect_ok();
        let d = v.take_dirty().expect_ok();
        let d: std::vec::Vec<_> = d.iter().map(|e| (e.path.as_slice().to_vec(), e.removed)).collect();
        assert_eq!(d, [(b"/a".to_vec(), true), (b"/b".to_vec(), false)]);
        assert!(v.take_dirty().expect_ok().is_empty());
    }

    #[test]
    fn kernel_mounts_route_guard_and_cross_copy() {
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).expect_ok();
        let a = KRc::try_new_in(vol(1 << 20), &meta).ok().expect_ok();
        let b = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).expect_ok(), &meta).ok().expect_ok();
        let mut refusals = std::vec![a.mount_vfs(b"/", b.clone()), a.mount_vfs(b"/self", a.clone())];
        a.mount_vfs(b"/mnt/b", b.clone()).expect_ok();
        refusals.push(b.mount_vfs(b"/a", a.clone()));
        refusals.push(a.mount_vfs(b"/mnt", b.clone()));
        assert_eq!(refusals, [Err(Code::Invalid); 4]);
        write(&a, b"/mnt/b/f", b"in-b").expect_ok();
        assert_eq!(read(&b, b"/f").expect_ok(), b"in-b");
        assert!(matches!(a.op(Op::Remove { path: b"/mnt/b", recursive: true, force: false }), Err(Code::Busy)));
        assert!(matches!(a.op(Op::Remove { path: b"/mnt", recursive: true, force: false }), Err(Code::Busy)));
        assert!(matches!(a.op(Op::Rename { source: b"/mnt/b", target: b"/x" }), Err(Code::Busy)));
        assert!(matches!(a.op(Op::HardLink { source: b"/mnt/b/f", target: b"/h" }), Err(Code::CrossDevice)));
        a.op(Op::HardLink { source: b"/mnt/b/f", target: b"/mnt/b/g" }).expect_ok();
        a.op(Op::Copy { source: b"/mnt/b/f", target: b"/c", recursive: false }).expect_ok();
        a.op(Op::Rename { source: b"/c", target: b"/mnt/b/d/c" }).expect_ok();
        assert_eq!(read(&b, b"/d/c").expect_ok(), b"in-b");
        assert!(matches!(a.op(Op::Exists(b"/c")), Ok(Ok_::Flag(false))));
        let p = all_paths(&a).expect_ok();
        assert!(p.iter().any(|p| p.as_slice() == b"/mnt") && p.iter().any(|p| p.as_slice() == b"/mnt/b/d/c"));
        a.unmount(b"/mnt/b").expect_ok();
        assert!(matches!(a.op(Op::Exists(b"/mnt/b/f")), Ok(Ok_::Flag(false))));
    }

    #[test]
    fn write_read_stat_and_paths() {
        let v = vol(1 << 20);
        write(&v, b"/a.txt", b"hello").expect_ok();
        assert_eq!(read(&v, b"/a.txt").expect_ok(), b"hello");
        assert_eq!(read(&v, b"//x/../a.txt/.").expect_ok(), b"hello");
        let s = info(&v, Op::Stat(b"/a.txt")).expect_ok();
        assert_eq!((s.kind, s.size, s.mode), (Kind::File, 5, 0o644));
        write(&v, b"/no/dir/f", b"x").expect_ok();
        assert!(matches!(v.op(Op::Stat(b"/no/dir")), Ok(Ok_::Info(Stat { kind: Kind::Dir, mode: 0o755, .. }))));
        assert!(matches!(v.op(Op::Stat(b"/zzz")), Err(Code::NotFound)));
        assert!(matches!(v.op(Op::Exists(b"/../..")), Ok(Ok_::Flag(true))));
    }

    #[test]
    fn append_and_offset_and_truncate() {
        let v = vol(1 << 20);
        write(&v, b"/f", b"abc").expect_ok();
        v.op(Op::WriteFile { path: b"/f", data: b"de", offset: None, truncate: false, mode: None, mtime_ms: None }).expect_ok();
        assert_eq!(read(&v, b"/f").expect_ok(), b"abcde");
        v.op(Op::WriteFile { path: b"/f", data: b"X", offset: Some(7), truncate: false, mode: None, mtime_ms: None }).expect_ok();
        assert_eq!(read(&v, b"/f").expect_ok(), b"abcde\0\0X");
        write(&v, b"/f", b"z").expect_ok();
        assert_eq!(read(&v, b"/f").expect_ok(), b"z");
    }

    #[test]
    fn mkdir_read_dir_remove() {
        let v = vol(1 << 20);
        v.op(Op::Mkdir { path: b"/d/e/f", recursive: true, mode: None }).expect_ok();
        assert!(matches!(v.op(Op::Mkdir { path: b"/d", recursive: false, mode: None }), Err(Code::Exists)));
        assert!(matches!(v.op(Op::Mkdir { path: b"/x/y", recursive: false, mode: None }), Err(Code::NotFound)));
        write(&v, b"/d/b", b"1").expect_ok();
        write(&v, b"/d/a", b"1").expect_ok();
        let names: std::vec::Vec<_> = entries(&v, Op::ReadDir(b"/d")).expect_ok().iter().map(|(n, k)| (n.as_slice().to_vec(), *k)).collect();
        assert_eq!(names, [(b"a".to_vec(), Kind::File), (b"b".to_vec(), Kind::File), (b"e".to_vec(), Kind::Dir)]);
        assert!(matches!(v.op(Op::Remove { path: b"/d", recursive: false, force: false }), Err(Code::NotEmpty)));
        v.op(Op::Remove { path: b"/d", recursive: true, force: false }).expect_ok();
        assert!(matches!(v.op(Op::Stat(b"/d/e")), Err(Code::NotFound)));
        assert!(matches!(v.op(Op::Remove { path: b"/d", recursive: false, force: false }), Err(Code::NotFound)));
        v.op(Op::Remove { path: b"/d", recursive: false, force: true }).expect_ok();
    }

    #[test]
    fn directory_scan_resumes_at_or_after_its_cursor() {
        let v = vol(1 << 20);
        v.op(Op::Mkdir { path: b"/d", recursive: false, mode: None }).expect_ok();
        let names: std::vec::Vec<_> = (0..128).map(|i| std::format!("/d/{i:03}")).collect();
        for name in &names {
            write(&v, name.as_bytes(), b"").expect_ok();
        }
        for (i, name) in names.iter().enumerate() {
            let mut first = None;
            v.scan_dir(b"/d", Some(name.as_bytes()), |key, _| {
                first = Some(key.to_vec());
                Ok::<_, Code>(ControlFlow::Break(()))
            }).expect_ok();
            assert_eq!(first.as_deref(), Some(name.as_bytes()));
            let after = std::format!("{name}x");
            let mut rest = std::vec::Vec::new();
            v.scan_dir(b"/d", Some(after.as_bytes()), |key, _| {
                rest.push(key.to_vec());
                Ok::<_, Code>(ControlFlow::Continue(()))
            }).expect_ok();
            assert!(rest.iter().map(|key| key.as_slice()).eq(names[i + 1..].iter().map(|name| name.as_bytes())));
        }
    }

    #[test]
    fn budget_gives_no_space() {
        let v = vol(4096);
        let contents = [42; 64];
        write(&v, b"/a", &contents).expect_ok();
        let used = v.used_bytes();
        assert!(matches!(write(&v, b"/b", &[0u8; 4096]), Err(Code::NoSpace)));
        assert!(matches!(v.op(Op::Exists(b"/b")), Ok(Ok_::Flag(false))));
        assert!(matches!(v.op(Op::WriteFile {
            path: b"/a", data: &[0; 4096], offset: Some(7), truncate: true, mode: Some(0o600), mtime_ms: Some(17),
        }), Err(Code::NoSpace)));
        assert_eq!(v.used_bytes(), used);
        assert_eq!(read(&v, b"/a").expect_ok(), contents);
        assert!(matches!(v.op(Op::Stat(b"/a")), Ok(Ok_::Info(Stat { mode: 0o644, mtime_ms: 0, .. }))));
    }

    #[cfg(feature = "test-commands")]
    #[test]
    fn test_file_allocator_charges_the_key_and_preserves_directories() {
        let v = vol(4096);
        assert_eq!(v.allocate_file(b"/", 0), Ok(false));
        assert_eq!(v.stat_normalized(b"/").expect_ok().kind, Kind::Dir);
        let path = [b"/".as_slice(), &[b'x'; 4096]].concat();
        let used = v.used_bytes();
        assert_eq!(v.allocate_file(&path, 0), Err(MemError::Limit(LimitId(30))));
        assert_eq!(v.used_bytes(), used);
        assert!(matches!(v.stat_normalized(&path), Err(Code::NotFound)));
    }
}
