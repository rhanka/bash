//! Adapter between the generated contract types and the kernel proper. Conversions copy: the contract
//! types own `Vec`s and `String`s from the global allocator, the kernel works on `kernel::mem` containers.
use super::kernel::exports::sentropic::bash::engine as E;
use super::kernel::exports::sentropic::bash::types as T;
use super::rt;
use crate::fiber::{self, CallError, Chan, Fiber, HostReq, Outcome, Status, Step};
use crate::fs::{self, BatchList, BatchOk, BatchOp, BatchResult, Code, HostKind, HostStat, Ok_, Op, Vfs};
use crate::limits::{self, Resolved};
use crate::mem::{self, Budget, KBytes, KRc, LimitId, MemError};
use crate::shell::{Config, CreateError, ProcessInfo, Shell};
use crate::util::Env;
use crate::mem::abi::{String, Vec};
use core::cell::RefCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

static CONFIGURED: AtomicBool = AtomicBool::new(false);

pub struct Kernel;

fn copy<T: Copy>(items: &[T]) -> Result<Vec<T>, MemError> {
    let mut out = Vec::new();
    out.try_reserve_exact(items.len()).map_err(|_| MemError::Ceiling)?;
    out.extend_from_slice(items);
    Ok(out)
}

fn copy_text(s: &str) -> Result<String, MemError> {
    let mut out = String::new();
    out.try_reserve_exact(s.len()).map_err(|_| MemError::Ceiling)?;
    out.push_str(s);
    Ok(out)
}

fn lossy_text(bytes: &[u8]) -> Result<String, MemError> {
    if let Ok(s) = core::str::from_utf8(bytes) {
        return copy_text(s);
    }
    let len = bytes.utf8_chunks().map(|c| c.valid().len() + 3 * usize::from(!c.invalid().is_empty())).sum();
    let mut out = String::new();
    out.try_reserve_exact(len).map_err(|_| MemError::Ceiling)?;
    for c in bytes.utf8_chunks() {
        out.push_str(c.valid());
        if !c.invalid().is_empty() {
            out.push('\u{fffd}');
        }
    }
    Ok(out)
}

fn collect<I, T, U>(items: I, mut convert: impl FnMut(T) -> Result<U, MemError>) -> Result<Vec<U>, MemError>
where
    I: ExactSizeIterator<Item = T>,
{
    let mut out = Vec::new();
    out.try_reserve_exact(items.len()).map_err(|_| MemError::Ceiling)?;
    for item in items {
        out.push(convert(item)?);
    }
    Ok(out)
}

fn copy_bounded(bytes: &[u8], max: usize) -> Result<Vec<u8>, MemError> {
    let bytes = &bytes[..bytes.len().min(max)];
    copy(bytes).or_else(|_| mem::reserve_scope(|| copy(bytes)))
}

// Each chunk is lifted and released before the next call. Try a smaller chunk when the reserve
// has no room for the usual fallback.
fn drain_copy(bytes: &[u8]) -> Result<Vec<u8>, MemError> {
    let bytes = &bytes[..bytes.len().min(1 << 20)];
    copy(bytes).or_else(|_| copy_bounded(bytes, 16 << 10)).or_else(|_| copy_bounded(bytes, 1024))
}

fn diagnostic_text(text: &str) -> Result<String, MemError> {
    copy_text(text).or_else(|_| {
        let text = &text[..text.floor_char_boundary(256)];
        mem::reserve_scope(|| copy_text(text))
    })
}

fn kerr(code: T::KernelErrorCode, detail: &str) -> T::KernelError {
    T::KernelError { code, detail: diagnostic_text(detail).unwrap_or_default() }
}

fn mem_err(e: MemError) -> T::KernelError {
    match e {
        MemError::Limit(id) => kerr(T::KernelErrorCode::Ceiling, limits::name_of(id)),
        _ => kerr(T::KernelErrorCode::Ceiling, "memory-ceiling"),
    }
}

fn configured() -> Result<(), T::KernelError> {
    if CONFIGURED.load(Relaxed) {
        Ok(())
    } else {
        Err(kerr(T::KernelErrorCode::NotConfigured, "configure was not called"))
    }
}

fn call_err(e: CallError) -> T::KernelError {
    match e {
        CallError::StaleEpoch => kerr(T::KernelErrorCode::StaleEpoch, "stale epoch"),
        CallError::BadState => kerr(T::KernelErrorCode::BadState, "bad state"),
        CallError::Denied => kerr(T::KernelErrorCode::Denied, "denied"),
    }
}

fn meta() -> Result<Budget, T::KernelError> {
    Budget::root(LimitId::HEADROOM, u64::MAX).map_err(mem_err)
}

fn rc<V>(v: V) -> Result<KRc<V>, T::KernelError> {
    let m = meta()?;
    KRc::try_new_in(v, &m).map_err(|(_, e)| mem_err(e))
}

impl E::Guest for Kernel {
    type Vfs = VfsRes;
    type Shell = ShellRes;
    type Fiber = FiberRes;

    fn configure(memory_ceiling_bytes: u64) -> Result<(), T::KernelError> {
        // The dedicated reserve and ordinary arena each need at least one Wasm page.
        if !CONFIGURED.load(Relaxed) && memory_ceiling_bytes < mem::footprint().max(2 * 65_536) {
            return Err(kerr(T::KernelErrorCode::InvalidConfig, "ceiling below the allocator minimum or current footprint"));
        }
        match mem::configure(memory_ceiling_bytes) {
            Ok(()) => {
                CONFIGURED.store(true, Relaxed);
                Ok(())
            }
            Err(mem::ConfigError::AlreadyConfigured) => Err(kerr(T::KernelErrorCode::AlreadyConfigured, "already configured")),
            Err(_) => Err(kerr(T::KernelErrorCode::InvalidConfig, "ceiling below the bytes in use")),
        }
    }

    fn raise_ceiling(memory_ceiling_bytes: u64) -> Result<(), T::KernelError> {
        match mem::raise_ceiling(memory_ceiling_bytes) {
            Ok(()) => Ok(()),
            Err(mem::ConfigError::NotConfigured) => Err(kerr(T::KernelErrorCode::NotConfigured, "configure was not called")),
            Err(_) => Err(kerr(T::KernelErrorCode::InvalidConfig, "ceiling below the current one")),
        }
    }

    fn usage() -> T::MemoryUsage {
        let u = mem::usage();
        T::MemoryUsage { used: u.used, ceiling: u.ceiling, high_water: u.high_water }
    }

    fn coverage_features() -> Vec<String> {
        let encode = || {
            let features = collect(crate::cmd::COVERAGE_FEATURES.iter(), |s| copy_text(s))?;
            rt::prepare_lowering(&[(features.len(), 8, 4)])?;
            Ok::<_, MemError>(features)
        };
        encode().unwrap_or_default()
    }

    fn exec_oneshot(req: T::OneshotReq) -> Result<T::OneshotResult, T::KernelError> {
        oneshot(req)
    }
}

// ------------------------------------------------------------------------------------------ vfs

pub struct VfsRes(KRc<Vfs>);

impl VfsRes {
    /// The volume this resource owns, cloned for the shell that mounts it.
    pub fn root(&self) -> KRc<Vfs> {
        self.0.clone()
    }
}

// The host binding exchanges the scan limits and visited count around one vfs.op.
static READ_DIR_WORK: AtomicU64 = AtomicU64::new(u64::MAX);
static READ_DIR_ENTRIES: AtomicU64 = AtomicU64::new(u64::MAX);
static READ_DIR_VISITED: AtomicU64 = AtomicU64::new(0);

// SAFETY: this symbol is private to the core and uniquely named.
#[unsafe(no_mangle)]
extern "C" fn __vfs_read_dir_work(work: u64, entries: u64) -> u64 {
    READ_DIR_WORK.store(work, Relaxed);
    READ_DIR_ENTRIES.store(entries, Relaxed);
    READ_DIR_VISITED.swap(0, Relaxed)
}

static FS_WORK_REMAINING: AtomicU64 = AtomicU64::new(u64::MAX);
// The binding stages host work immediately before spawn (transfer) or resume (filesystem).
static HOST_WORK_SPENT: AtomicU64 = AtomicU64::new(0);

// SAFETY: this symbol is private to the core and uniquely named.
#[unsafe(no_mangle)]
extern "C" fn __fiber_fs_work(spent: u64) -> u64 {
    HOST_WORK_SPENT.store(spent, Relaxed);
    FS_WORK_REMAINING.swap(u64::MAX, Relaxed)
}

// `maxTotalBytes` of the next `vfs.create` (spec L7a 5.2.2): the host sets it immediately before the
// call; `create` consumes it and resets it, so a volume has no cap setter after creation.
static CONTENT_CAP: AtomicU64 = AtomicU64::new(u64::MAX);

// SAFETY: this symbol is private to the core and uniquely named.
#[unsafe(no_mangle)]
extern "C" fn __vfs_content_cap(cap: u64) {
    CONTENT_CAP.store(cap, Relaxed);
}

impl rt::Resource for VfsRes {
    type Rep = VfsRes;
}

fn fs_code(c: Code) -> T::FsErrorCode {
    match c {
        Code::NotFound => T::FsErrorCode::NotFound,
        Code::Exists => T::FsErrorCode::Exists,
        Code::NotDirectory => T::FsErrorCode::NotDirectory,
        Code::IsDirectory => T::FsErrorCode::IsDirectory,
        Code::NotEmpty => T::FsErrorCode::NotEmpty,
        Code::Permission => T::FsErrorCode::Permission,
        Code::Invalid => T::FsErrorCode::Invalid,
        Code::LinkLoop => T::FsErrorCode::LinkLoop,
        Code::TooLarge => T::FsErrorCode::TooLarge,
        Code::NoSpace => T::FsErrorCode::NoSpace,
        Code::Busy => T::FsErrorCode::Busy,
        Code::CrossDevice => T::FsErrorCode::CrossDevice,
        Code::ReadOnly => T::FsErrorCode::ReadOnly,
        Code::Unsupported => T::FsErrorCode::Unsupported,
        Code::Io => T::FsErrorCode::Io,
    }
}

fn fs_code_in(c: &T::FsErrorCode) -> Code {
    match c {
        T::FsErrorCode::NotFound => Code::NotFound,
        T::FsErrorCode::Exists => Code::Exists,
        T::FsErrorCode::NotDirectory => Code::NotDirectory,
        T::FsErrorCode::IsDirectory => Code::IsDirectory,
        T::FsErrorCode::NotEmpty => Code::NotEmpty,
        T::FsErrorCode::Permission => Code::Permission,
        T::FsErrorCode::Invalid => Code::Invalid,
        T::FsErrorCode::LinkLoop => Code::LinkLoop,
        T::FsErrorCode::TooLarge => Code::TooLarge,
        T::FsErrorCode::NoSpace => Code::NoSpace,
        T::FsErrorCode::Busy => Code::Busy,
        T::FsErrorCode::CrossDevice => Code::CrossDevice,
        T::FsErrorCode::ReadOnly => Code::ReadOnly,
        T::FsErrorCode::Unsupported => Code::Unsupported,
        T::FsErrorCode::Io => Code::Io,
    }
}

fn kind_out(k: fs::Kind) -> T::NodeKind {
    match k {
        fs::Kind::File => T::NodeKind::File,
        fs::Kind::Dir => T::NodeKind::Directory,
        fs::Kind::Symlink => T::NodeKind::Symlink,
    }
}

fn stat_out(s: &fs::Stat) -> T::Stat {
    T::Stat { kind: kind_out(s.kind), size: s.size, mode: s.mode, mtime_ms: s.mtime_ms, dev: s.dev, ino: s.ino }
}

fn op_path(op: T::FsOp) -> Vec<u8> {
    match op {
        T::FsOp::Stat(p) | T::FsOp::Lstat(p) | T::FsOp::Exists(p) | T::FsOp::ReadDir(p) | T::FsOp::ReadLink(p) | T::FsOp::RealPath(p) | T::FsOp::ReadDirPlus(p) => p,
        T::FsOp::ReadFile(r) => r.path,
        T::FsOp::WriteFile(w) => w.path,
        T::FsOp::Mkdir(m) => m.path,
        T::FsOp::Remove(r) => r.path,
        T::FsOp::Walk(w) => w.root,
        T::FsOp::WriteLazy(w) => w.path,
        T::FsOp::CreateExclusive(c) => c.path,
        T::FsOp::Copy(p) | T::FsOp::Rename(p) | T::FsOp::HardLink(p) => p.source,
        T::FsOp::Symlink(p) => p.target,
        T::FsOp::Chmod(c) => c.path,
        T::FsOp::Utimes(u) => u.path,
        T::FsOp::AllPaths => Vec::new(),
    }
}

fn to_op(op: &T::FsOp) -> Op<'_> {
    match op {
        T::FsOp::Stat(p) => Op::Stat(p),
        T::FsOp::Lstat(p) => Op::Lstat(p),
        T::FsOp::Exists(p) => Op::Exists(p),
        T::FsOp::ReadDir(p) => Op::ReadDir(p),
        T::FsOp::AllPaths => Op::AllPaths,
        T::FsOp::ReadFile(r) => Op::ReadFile { path: &r.path, offset: r.offset, len: r.len },
        T::FsOp::WriteFile(w) => Op::WriteFile { path: &w.path, data: &w.data, offset: w.offset, truncate: w.truncate, mode: w.mode, mtime_ms: w.mtime_ms },
        T::FsOp::Mkdir(m) => Op::Mkdir { path: &m.path, recursive: m.recursive, mode: m.mode },
        T::FsOp::Remove(r) => Op::Remove { path: &r.path, recursive: r.recursive, force: r.force },
        T::FsOp::ReadLink(p) => Op::ReadLink(p),
        T::FsOp::RealPath(p) => Op::RealPath(p),
        T::FsOp::ReadDirPlus(p) => Op::ReadDirPlus(p),
        T::FsOp::Walk(w) => Op::Walk { root: &w.root, max_depth: w.max_depth, max_entries: w.max_entries },
        T::FsOp::WriteLazy(w) => Op::WriteLazy { path: &w.path, mode: w.mode, mtime_ms: w.mtime_ms },
        T::FsOp::CreateExclusive(c) => Op::CreateExclusive { path: &c.path, mode: c.mode, directory: c.directory },
        T::FsOp::Copy(p) => Op::Copy { source: &p.source, target: &p.target, recursive: p.recursive },
        T::FsOp::Rename(p) => Op::Rename { source: &p.source, target: &p.target },
        T::FsOp::Symlink(p) => Op::Symlink { source: &p.source, target: &p.target },
        T::FsOp::HardLink(p) => Op::HardLink { source: &p.source, target: &p.target },
        T::FsOp::Chmod(c) => Op::Chmod { path: &c.path, mode: c.mode },
        T::FsOp::Utimes(u) => Op::Utimes { path: &u.path, atime_ms: u.atime_ms, mtime_ms: u.mtime_ms },
    }
}

fn fs_ok(o: Ok_) -> Result<T::FsOk, MemError> {
    Ok(match o {
        Ok_::None => T::FsOk::None,
        Ok_::Flag(b) => T::FsOk::Flag(b),
        Ok_::Info(s) => T::FsOk::Info(stat_out(&s)),
        Ok_::Path(b) => T::FsOk::Path(copy(&b)?),
        Ok_::Data(d) => T::FsOk::Data(copy(&d)?),
        Ok_::Paths(p) => {
            let paths = collect(p.iter(), |x| copy(x))?;
            rt::prepare_lowering(&[(paths.len(), 8, 4)])?;
            T::FsOk::Paths(paths)
        }
        Ok_::Entries(e) => {
            let entries = collect(e.iter(), |(n, k)| Ok(T::DirEntry { name: copy(n)?, kind: kind_out(*k) }))?;
            rt::prepare_lowering(&[(entries.len(), 12, 4)])?;
            T::FsOk::Entries(entries)
        }
        Ok_::EntriesPlus(e) => {
            let entries = collect(e.iter(), |(p, s)| Ok(T::WalkEntry { path: copy(p)?, info: stat_out(s) }))?;
            rt::prepare_lowering(&[(entries.len(), 56, 8)])?;
            T::FsOk::EntriesPlus(entries)
        }
    })
}

impl E::GuestVfs for VfsRes {
    fn create(max_bytes: u64) -> Result<E::Vfs, T::KernelError> {
        let cap = CONTENT_CAP.swap(u64::MAX, Relaxed);
        configured()?;
        let v = Vfs::create(max_bytes, limits::id_of_index(limits::I_FS_BYTES)).map_err(mem_err)?;
        v.set_content_cap(cap);
        rt::new_resource(VfsRes(rc(v)?), |ptr| {
            // SAFETY: `ptr` is an owned VfsRes with the layout expected by the generated destructor.
            unsafe { E::Vfs::from_handle(Self::_resource_new(ptr)) }
        }).map_err(mem_err)
    }

    fn op(&self, req: T::FsOp) -> T::FsResult {
        let work = READ_DIR_WORK.swap(u64::MAX, Relaxed);
        let entries = READ_DIR_ENTRIES.swap(u64::MAX, Relaxed);
        // On a write, the scan bound carries the final size of a chunked write (`reserve_write`).
        let reserve = work != u64::MAX && matches!(req, T::FsOp::WriteFile(_));
        if reserve {
            self.0.reserve_write(work);
        }
        let result: Result<Ok_, (Code, Option<KBytes>)> = match to_op(&req) {
            Op::ReadDir(path) if work != u64::MAX => {
                let (result, visited, entries_exceeded) = self.0.read_dir_bounded(path, work, entries);
                // A negative i64 reports entry overflow along with the debitable visits.
                READ_DIR_VISITED.store(if entries_exceeded { !visited } else { visited }, Relaxed);
                result.map_err(|c| (c, None))
            }
            op => self.0.op_detailed(op).map_err(|(c, token)| (c, Some(token))),
        };
        if reserve {
            self.0.reserve_write(u64::MAX);
        }
        // A lazy hit reports its token as the error path (spec 4.2); other errors keep the operation path.
        result.and_then(|o| fs_ok(o).map_err(|_| (Code::NoSpace, None))).map_err(|(c, token)| match token.filter(|t| !t.is_empty()) {
            Some(t) => match copy(&t) {
                Ok(path) => T::FsError { code: fs_code(c), path },
                Err(_) => T::FsError { code: T::FsErrorCode::NoSpace, path: Vec::new() },
            },
            None => T::FsError { code: fs_code(c), path: op_path(req) },
        })
    }

    fn mount_vfs(&self, path: Vec<u8>, source: E::VfsBorrow<'_>) -> Result<(), T::FsError> {
        let src = source.get::<VfsRes>().0.clone();
        self.0.mount_vfs(&path, src).map_err(|c| T::FsError { code: fs_code(c), path })
    }

    fn mount_host(&self, path: Vec<u8>, mount_id: u32) -> Result<(), T::FsError> {
        self.0.mount_host(&path, mount_id).map_err(|c| T::FsError { code: fs_code(c), path })
    }

    fn unmount(&self, path: Vec<u8>) -> Result<(), T::FsError> {
        self.0.unmount(&path).map_err(|c| T::FsError { code: fs_code(c), path })
    }

    fn take_dirty(&self) -> Vec<T::ChangedFile> {
        let encode = || {
            let list = self.0.peek_dirty()?;
            #[cfg(feature = "test-commands")]
            if !list.is_empty() && crate::fs::REFUSE_DIRTY_LOWERING.swap(false, Relaxed) {
                return Err(MemError::Ceiling);
            }
            let out = collect(list.iter(), |e| Ok(T::ChangedFile { path: copy(&e.path)?, removed: e.removed }))?;
            rt::prepare_lowering(&[(out.len(), 12, 4)])?;
            Ok::<_, MemError>(out)
        };
        match encode() {
            Ok(out) => {
                self.0.clear_dirty();
                out
            }
            // The set stays pending; the reserved zero-byte path reports the refusal (spec 4.2).
            Err(_) => mem::reserve_scope(|| {
                let mut one = Vec::new();
                if one.try_reserve(1).is_err() || rt::prepare_lowering(&[(1, 12, 4)]).is_err() {
                    return Vec::new();
                }
                one.push(T::ChangedFile { path: Vec::new(), removed: false });
                one
            }),
        }
    }

    fn used_bytes(&self) -> u64 {
        self.0.used_bytes()
    }
}

// ----------------------------------------------------------------------------------------- shell

pub struct ShellRes(KRc<Shell>);

impl rt::Resource for ShellRes {
    type Rep = ShellRes;
}

fn env_out(e: &Env) -> Result<Vec<T::EnvVar>, MemError> {
    collect(e.iter(), |(name, entry)| env_var(name.bytes(), entry))
}

fn env_var(name: &[u8], entry: &crate::util::EnvValue) -> Result<T::EnvVar, MemError> {
    Ok(T::EnvVar { name: copy(name)?, value: copy(&entry.value)?, exported: entry.exported })
}

fn env_in(e: &[T::EnvVar]) -> Result<Vec<(&[u8], &[u8], bool)>, T::KernelError> {
    collect(e.iter(), |x| Ok((x.name.as_slice(), x.value.as_slice(), x.exported))).map_err(mem_err)
}

fn create_err(e: CreateError) -> T::KernelError {
    match e {
        CreateError::Invalid(m) => kerr(T::KernelErrorCode::InvalidConfig, m),
        CreateError::Mem(m) => mem_err(m),
    }
}

fn overrides_of(l: &T::Limits) -> Result<Vec<(&str, u64)>, T::KernelError> {
    collect(l.overrides.iter(), |o| Ok((o.name.as_str(), o.value))).map_err(mem_err)
}

fn create_shell(vfs: KRc<Vfs>, config: &T::ShellConfig) -> Result<Shell, T::KernelError> {
    let overrides = overrides_of(&config.limits)?;
    let env = env_in(&config.env)?;
    let custom = collect(config.custom_commands.iter(), |s| Ok(s.as_str())).map_err(mem_err)?;
    let commands = config.commands.as_ref().map(|names| collect(names.iter(), |s| Ok(s.as_str()))).transpose().map_err(mem_err)?;
    let cfg = Config {
        profile: config.limits.profile as usize, overrides: &overrides, grants: config.grants.bits(),
        custom_commands: &custom, env: &env, cwd: config.cwd.as_deref(),
        default_layout: config.default_layout, commands: commands.as_deref(),
        process_info: config.process_info.as_ref().map(|p| ProcessInfo { pid: p.pid, ppid: p.ppid, uid: p.uid, gid: p.gid }),
        trace: config.trace,
        coverage: config.coverage,
    };
    Shell::create(vfs, &cfg, mem::usage().ceiling).map_err(create_err)
}

// --------------------------------------------------------------- one-call default setup (L2c 4)

/// The volume `__restore_default` builds: the same `Vfs::create` call the facade makes, without
/// registering a handle yet (the caller registers both resources together).
pub fn create_volume(max_bytes: u64) -> Result<KRc<Vfs>, T::KernelError> {
    configured()?;
    let v = Vfs::create(max_bytes, limits::id_of_index(limits::I_FS_BYTES)).map_err(mem_err)?;
    rc(v)
}

/// The default environment of `initialEnvEntries`, in its order, with its `exported` flags: only
/// `HOME`, `PATH`, `PWD` and `OLDPWD` are exported. The container modelling keeps it out of the
/// Wasm `.data` section, so the loader core stores each name once.
const DEFAULT_ENV: [(&[u8], &[u8], bool); 12] = [
    (b"HOME", b"/home/user", true),
    (b"PATH", b"/usr/bin:/bin", true),
    (b"IFS", b" \t\n", false),
    (b"OSTYPE", b"linux-gnu", false),
    (b"MACHTYPE", b"x86_64-pc-linux-gnu", false),
    (b"HOSTTYPE", b"x86_64", false),
    (b"HOSTNAME", b"localhost", false),
    (b"PWD", b"/home/user", true),
    (b"OLDPWD", b"/home/user", true),
    (b"OPTIND", b"1", false),
    (b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", false),
    (b"BASHOPTS", b"globskipdots", false),
];

/// The shell `__restore_default` builds over `volume`, from the configuration the facade passes to
/// `Shell::create` for a default shell: `contain`, no override, no command filter, no custom
/// command, the default layout and cwd, the default process info, no trace and no coverage, and
/// `Grants { custom-commands: true, real-sleep: false, host-fs: false }`. Nothing is registered.
pub fn create_default_shell(volume: KRc<Vfs>) -> Result<KRc<Shell>, T::KernelError> {
    let cfg = Config {
        profile: 1, overrides: &[], grants: crate::shell::G_CUSTOM, default_layout: true,
        commands: None, process_info: None, trace: false, coverage: false, custom_commands: &[],
        env: &DEFAULT_ENV, cwd: Some(b"/home/user"),
    };
    let shell = Shell::create(volume, &cfg, mem::usage().ceiling).map_err(create_err)?;
    rc(shell)
}

/// Registers a volume representation with `[resource-new]`, the way `Vfs::create` does, and keeps
/// the handle: the store owns it until the facade lifts it and eventually drops it.
pub fn register_volume(volume: KRc<Vfs>) -> Option<u32> {
    let vfs = rt::new_resource(VfsRes(volume), |ptr| {
        // SAFETY: `ptr` is an owned VfsRes with the layout expected by the generated destructor.
        unsafe { E::Vfs::from_handle(<VfsRes as E::GuestVfs>::_resource_new(ptr)) }
    }).ok()?;
    let handle = vfs.handle();
    core::mem::forget(vfs);
    Some(handle)
}

/// Registers a shell representation with `[resource-new]`, the way `Shell::create` does, and keeps
/// the handle: the store owns it until the facade lifts it and eventually drops it.
pub fn register_shell(shell: KRc<Shell>) -> Option<u32> {
    let shell = rt::new_resource(ShellRes(shell), |ptr| {
        // SAFETY: `ptr` is an owned ShellRes with the layout expected by the generated destructor.
        unsafe { E::Shell::from_handle(<ShellRes as E::GuestShell>::_resource_new(ptr)) }
    }).ok()?;
    let handle = shell.handle();
    core::mem::forget(shell);
    Some(handle)
}

impl E::GuestShell for ShellRes {    fn create(root: E::VfsBorrow<'_>, config: T::ShellConfig) -> Result<E::Shell, T::KernelError> {
        configured()?;
        let vfs = root.get::<VfsRes>().0.clone();
        let sh = create_shell(vfs, &config)?;
        rt::new_resource(ShellRes(rc(sh)?), |ptr| {
            // SAFETY: `ptr` is an owned ShellRes with the layout expected by the generated destructor.
            unsafe { E::Shell::from_handle(Self::_resource_new(ptr)) }
        }).map_err(mem_err)
    }

    fn register_command(&self, name: String) -> Result<(), T::KernelError> {
        self.0.register(&name).map_err(mem_err)
    }

    fn env(&self) -> Vec<T::EnvVar> {
        let encode = || {
            let env = env_out(&self.0.env)?;
            rt::prepare_lowering(&[(env.len(), 20, 4)])?;
            Ok::<_, MemError>(env)
        };
        encode().unwrap_or_default()
    }

    fn cwd(&self) -> Vec<u8> {
        copy(&self.0.cwd).or_else(|_| copy_bounded(&self.0.cwd, 4096)).unwrap_or_default()
    }
}

// ----------------------------------------------------------------------------------------- fiber

pub struct FiberRes(RefCell<Fiber>);

impl rt::Resource for FiberRes {
    type Rep = FiberRes;
}

fn status_out(s: Status) -> T::ExecStatus {
    match s {
        Status::Completed => T::ExecStatus::Completed,
        Status::LimitExceeded => T::ExecStatus::LimitExceeded,
        Status::Aborted => T::ExecStatus::Aborted,
        Status::Deadline => T::ExecStatus::Deadline,
    }
}

#[inline(never)]
fn result_header(r: &fiber::ExecResult) -> T::ExecResult {
    let name = match &r.limit_name {
        Some(name) => Some(name.as_str()),
        // Ordinary memory exhaustion can prevent the fiber from saving the limit name.
        None if matches!(r.status, Status::LimitExceeded) => Some("memory-ceiling"),
        None => None,
    };
    T::ExecResult {
        exit_code: r.exit, status: status_out(r.status),
        limit_name: name.and_then(|name| diagnostic_text(name).ok()),
        env: Vec::new(),
        stdout_kind: if r.stdout_bytes { T::StdoutKind::Bytes } else { T::StdoutKind::Text },
    }
}

fn result_out(r: &fiber::ExecResult, changed: usize, removed: usize) -> Result<T::ExecResult, MemError> {
    let mut result = result_header(r);
    result.env = env_out(&r.env)?;
    rt::prepare_lowering(&[(result.env.len(), 20, 4), (changed, 20, 4), (removed, 8, 4)])?;
    Ok(result)
}

#[inline(never)]
fn transfer_limit(stdout_bytes: bool) -> T::ExecResult {
    T::ExecResult {
        exit_code: 126,
        status: T::ExecStatus::LimitExceeded,
        limit_name: diagnostic_text("memory-ceiling").ok(),
        env: Vec::new(),
        stdout_kind: if stdout_bytes { T::StdoutKind::Bytes } else { T::StdoutKind::Text },
    }
}

const MAX_BATCH_VALUE: usize = 1 << 20;

fn batch_bytes(bytes: &[u8]) -> Result<Vec<u8>, MemError> {
    if bytes.len() > MAX_BATCH_VALUE {
        return Err(MemError::Overflow);
    }
    copy(bytes)
}

/// Bytes one batch op carries across the ABI (paths plus the write payload).
fn batch_op_bytes(op: &BatchOp) -> usize {
    let bytes = |b: &[u8]| b.len();
    match op {
        BatchOp::Stat(p) | BatchOp::Lstat(p) | BatchOp::Exists(p) | BatchOp::ReadLink(p)
        | BatchOp::RealPath(p) | BatchOp::ReadDir(p) | BatchOp::ReadDirPlus(p) => bytes(p),
        BatchOp::Walk { root, .. } => bytes(root),
        BatchOp::ReadFile { path, .. } => bytes(path),
        BatchOp::WriteFile { path, data, .. } => bytes(path).saturating_add(bytes(data)),
        BatchOp::WriteLazy { path, .. } => bytes(path),
        BatchOp::CreateExclusive { path, .. } => bytes(path),
        BatchOp::Mkdir { path, .. } => bytes(path),
        BatchOp::Remove { path, .. } => bytes(path),
        BatchOp::Copy { source, target, .. } => bytes(source).saturating_add(bytes(target)),
        BatchOp::Rename { source, target } => bytes(source).saturating_add(bytes(target)),
        BatchOp::Symlink { source, target } => bytes(source).saturating_add(bytes(target)),
        BatchOp::HardLink { source, target } => bytes(source).saturating_add(bytes(target)),
        BatchOp::Chmod { path, .. } => bytes(path),
        BatchOp::Utimes { path, .. } => bytes(path),
        BatchOp::AllPaths => 0,
    }
}

/// Total payload of a batch. D6.4 caps every canonical ABI value at 1 MiB; the
/// batch as a whole stays near the same bound so the driver never lowers and
/// transfers more than headroom allows. One full 1 MiB payload chunk plus its
/// path and record metadata must still fit, so paths get a small slack.
const MAX_BATCH_SLOP: usize = 64 << 10;

fn batch_total_bytes(ops: &[BatchOp]) -> usize {
    ops.iter().map(batch_op_bytes).fold(0usize, |a, b| a.saturating_add(b))
}

fn batch_op_out(op: &BatchOp) -> Result<T::FsOp, MemError> {
    Ok(match op {
        BatchOp::Stat(p) => T::FsOp::Stat(batch_bytes(p)?),
        BatchOp::Lstat(p) => T::FsOp::Lstat(batch_bytes(p)?),
        BatchOp::Exists(p) => T::FsOp::Exists(batch_bytes(p)?),
        BatchOp::ReadLink(p) => T::FsOp::ReadLink(batch_bytes(p)?),
        BatchOp::RealPath(p) => T::FsOp::RealPath(batch_bytes(p)?),
        BatchOp::ReadDir(p) => T::FsOp::ReadDir(batch_bytes(p)?),
        BatchOp::ReadDirPlus(p) => T::FsOp::ReadDirPlus(batch_bytes(p)?),
        BatchOp::AllPaths => T::FsOp::AllPaths,
        BatchOp::Walk { root, max_depth, max_entries } => T::FsOp::Walk(T::WalkReq { root: batch_bytes(root)?, max_depth: *max_depth, max_entries: *max_entries }),
        BatchOp::ReadFile { path, offset, len } => T::FsOp::ReadFile(T::ReadReq { path: batch_bytes(path)?, offset: *offset, len: *len }),
        BatchOp::WriteFile { path, data, offset, truncate, mode, mtime_ms } => T::FsOp::WriteFile(T::WriteReq { path: batch_bytes(path)?, data: batch_bytes(data)?, offset: *offset, truncate: *truncate, mode: *mode, mtime_ms: *mtime_ms }),
        BatchOp::WriteLazy { path, mode, mtime_ms } => T::FsOp::WriteLazy(T::LazyReq { path: batch_bytes(path)?, mode: *mode, mtime_ms: *mtime_ms }),
        BatchOp::CreateExclusive { path, mode, directory } => T::FsOp::CreateExclusive(T::CreateReq { path: batch_bytes(path)?, mode: *mode, directory: *directory }),
        BatchOp::Mkdir { path, recursive, mode } => T::FsOp::Mkdir(T::MkdirReq { path: batch_bytes(path)?, recursive: *recursive, mode: *mode }),
        BatchOp::Remove { path, recursive, force } => T::FsOp::Remove(T::RemoveReq { path: batch_bytes(path)?, recursive: *recursive, force: *force }),
        BatchOp::Copy { source, target, recursive } => T::FsOp::Copy(T::PairReq { source: batch_bytes(source)?, target: batch_bytes(target)?, recursive: *recursive }),
        BatchOp::Chmod { path, mode } => T::FsOp::Chmod(T::ChmodReq { path: batch_bytes(path)?, mode: *mode }),
        BatchOp::Utimes { path, atime_ms, mtime_ms } => T::FsOp::Utimes(T::UtimesReq { path: batch_bytes(path)?, atime_ms: *atime_ms, mtime_ms: *mtime_ms }),
        BatchOp::Rename { source, target } => T::FsOp::Rename(T::PairReq { source: batch_bytes(source)?, target: batch_bytes(target)?, recursive: false }),
        BatchOp::Symlink { source, target } => T::FsOp::Symlink(T::PairReq { source: batch_bytes(source)?, target: batch_bytes(target)?, recursive: false }),
        BatchOp::HardLink { source, target } => T::FsOp::HardLink(T::PairReq { source: batch_bytes(source)?, target: batch_bytes(target)?, recursive: false }),
    })
}

#[inline(never)]
fn fetch_out(method: &[u8], url: &[u8], headers: &[(KBytes, KBytes)], r: &fiber::FetchSettings) -> Result<T::HostReq, MemError> {
    let method = lossy_text(method)?;
    let url = lossy_text(url)?;
    let headers = collect(headers.iter(), |(name, value)| {
        Ok(T::Header { name: lossy_text(name)?, value: copy(value)? })
    })?;
    rt::prepare_lowering(&[(headers.len(), 16, 4)])?;
    Ok(T::HostReq::Fetch(T::FetchReq {
        method, url, headers, input_len: r.input_len,
        follow_redirects: r.follow_redirects, max_redirects: r.max_redirects,
        timeout_ms: r.timeout_ms, max_response_bytes: r.max_response_bytes,
    }))
}

#[inline(never)]
fn req_out(r: &HostReq) -> Result<T::HostReq, MemError> {
    Ok(match r {
        HostReq::FsBatch { mount_id, ops } => {
            let op_size = 72; // Discriminant and the largest arm, write-file.
            if ops.len() > MAX_BATCH_VALUE / op_size {
                return Err(MemError::Overflow);
            }
            if batch_total_bytes(ops) > MAX_BATCH_VALUE + MAX_BATCH_SLOP {
                return Err(MemError::Overflow);
            }
            let ops = collect(ops.iter(), batch_op_out)?;
            rt::prepare_lowering(&[(ops.len(), op_size, 8)])?;
            T::HostReq::FsBatch(T::FsBatchReq { mount_id: *mount_id, ops })
        }
        HostReq::LazyFile(p) => T::HostReq::LazyFile(copy(p)?),
        HostReq::Custom { name, args, cwd, env, input_len } => {
            let call = T::CommandCall {
                name: lossy_text(name)?,
                args: collect(args.iter(), |a| copy(a))?,
                cwd: copy(cwd)?,
                env: collect(env.iter(), |(name, entry)| env_var(name, entry))?,
                fds: Vec::new(),
                input_len: *input_len,
                xpg_echo: false,
            };
            rt::prepare_lowering(&[(call.args.len(), 8, 4), (call.env.len(), 20, 4)])?;
            T::HostReq::CustomCommand(call)
        }
        HostReq::FetchCall { method, url, headers, settings } => return fetch_out(method, url, headers, settings),
        #[cfg(feature = "test-commands")]
        HostReq::Fetch { .. } => return Err(MemError::Overflow), // normalized by Fiber::host
        HostReq::Sleep(ms) => T::HostReq::Sleep(*ms),
        HostReq::Clock => T::HostReq::Clock,
        HostReq::TraceClock => T::HostReq::TraceClock,
        HostReq::Entropy(n) => T::HostReq::Entropy(*n),
        #[cfg(feature = "split-loader")]
        // Only step_out may lower a module wait, through the private carrier.
        HostReq::Module(_) => core::arch::wasm32::unreachable(),
    })
}

fn step_out(f: &mut Fiber, s: Step) -> T::Step {
    let result = match with_split_loader!(s => publish_module_wait) {
        Step::Done(r) if r.status != Status::Completed => {
            return T::Step::Done(mem::reserve_scope(|| result_out(&r, 0, 0)).unwrap_or_else(|_| result_header(&r)));
        }
        Step::Done(r) => result_out(&r, 0, 0).map(T::Step::Done),
        Step::OutOfFuel => return T::Step::OutOfFuel,
        Step::Host { epoch, req } => req_out(&req).map(|req| {
            if matches!(&req, T::HostReq::FsBatch(batch) if batch.ops.iter().any(|op| matches!(op, T::FsOp::ReadDir(_)))) {
                FS_WORK_REMAINING.store(f.work_remaining(), Relaxed);
            }
            T::Step::HostCall(T::PendingCall { epoch, req })
        }),
    };
    result.unwrap_or_else(|_| {
        f.fail_abi_transfer();
        T::Step::Done(transfer_limit(f.stdout_bytes()))
    })
}

fn net_code_name(c: &T::NetErrorCode) -> &'static str {
    match c {
        T::NetErrorCode::AccessDenied => "access-denied",
        T::NetErrorCode::MethodNotAllowed => "method-not-allowed",
        T::NetErrorCode::RedirectDenied => "redirect-denied",
        T::NetErrorCode::TooManyRedirects => "too-many-redirects",
        T::NetErrorCode::ResponseTooLarge => "response-too-large",
        T::NetErrorCode::Timeout => "timeout",
        T::NetErrorCode::Network => "network",
    }
}

fn host_kind(kind: &T::NodeKind) -> HostKind {
    match kind {
        T::NodeKind::File => HostKind::File,
        T::NodeKind::Directory => HostKind::Directory,
        T::NodeKind::Symlink => HostKind::Symlink,
    }
}

fn host_stat(s: &T::Stat) -> HostStat {
    HostStat { kind: host_kind(&s.kind), size: s.size, mode: s.mode, mtime_ms: s.mtime_ms, dev: s.dev, ino: s.ino }
}

impl<'a> BatchList<'a, &'a [u8]> for Vec<Vec<u8>> {
    fn len(&self) -> usize { Vec::len(self) }
    fn at(&'a self, index: usize) -> Option<&'a [u8]> {
        self.get(index).map(Vec::as_slice)
    }
}

impl<'a> BatchList<'a, (&'a [u8], HostKind)> for Vec<T::DirEntry> {
    fn len(&self) -> usize { Vec::len(self) }
    fn at(&'a self, index: usize) -> Option<(&'a [u8], HostKind)> {
        self.get(index).map(|entry| (entry.name.as_slice(), host_kind(&entry.kind)))
    }
}

impl<'a> BatchList<'a, (&'a [u8], HostStat)> for Vec<T::WalkEntry> {
    fn len(&self) -> usize { Vec::len(self) }
    fn at(&'a self, index: usize) -> Option<(&'a [u8], HostStat)> {
        self.get(index).map(|entry| (entry.path.as_slice(), host_stat(&entry.info)))
    }
}

impl<'a> BatchList<'a, BatchResult<'a>> for Vec<T::FsResult> {
    fn len(&self) -> usize { Vec::len(self) }
    fn at(&'a self, index: usize) -> Option<BatchResult<'a>> {
        Some(match self.get(index)? {
            Ok(ok) => Ok(match ok {
                T::FsOk::None => BatchOk::None,
                T::FsOk::Flag(flag) => BatchOk::Flag(*flag),
                T::FsOk::Info(info) => BatchOk::Info(host_stat(info)),
                T::FsOk::Path(path) => BatchOk::Path(path),
                T::FsOk::Data(data) => BatchOk::Data(data),
                T::FsOk::Paths(paths) => BatchOk::Paths(paths),
                T::FsOk::Entries(entries) => BatchOk::Entries(entries),
                T::FsOk::EntriesPlus(entries) => BatchOk::EntriesPlus(entries),
            }),
            Err(error) => Err((fs_code_in(&error.code), &error.path)),
        })
    }
}

impl<'a> BatchList<'a, (&'a str, &'a [u8])> for Vec<T::Header> {
    fn len(&self) -> usize { Vec::len(self) }
    fn at(&'a self, index: usize) -> Option<(&'a str, &'a [u8])> {
        self.get(index).map(|h| (h.name.as_str(), h.value.as_slice()))
    }
}

impl<'a> BatchList<'a, fiber::ResponseHead<'a>> for Vec<T::RedirectHop> {
    fn len(&self) -> usize { Vec::len(self) }
    fn at(&'a self, index: usize) -> Option<fiber::ResponseHead<'a>> {
        self.get(index).map(|h| fiber::ResponseHead {
            status: h.status, status_text: &h.status_text, url: &h.url, headers: &h.headers,
        })
    }
}

// Keep the borrowed views on the resume stack. The command takes the body separately.
fn resume_in(f: &mut Fiber, epoch: u64, o: &T::HostOutcome, work: u64) -> Result<Step, CallError> {
    let response;
    let error;
    let outcome = match o {
        T::HostOutcome::Fs(list) => Outcome::Fs(list),
        T::HostOutcome::Data(d) => Outcome::Data(d),
        T::HostOutcome::CommandExit(n) => Outcome::CommandExit(*n),
        T::HostOutcome::Fetched(r) => {
            response = fiber::FetchResponse {
                head: fiber::ResponseHead {
                    status: r.status, status_text: &r.status_text, url: &r.url, headers: &r.headers,
                },
                redirect_chain: &r.redirect_chain,
            };
            Outcome::FetchReply(&response)
        }
        T::HostOutcome::Clock(c) => Outcome::Clock { wall_ms: c.wall_ms, monotonic_ns: c.monotonic_ns },
        T::HostOutcome::Completed => Outcome::Completed,
        T::HostOutcome::Denied => Outcome::Denied,
        T::HostOutcome::LimitExceeded(n) => Outcome::LimitExceeded(n),
        T::HostOutcome::NetFailed(e) => {
            error = fiber::NetError { code: net_code_name(&e.code), detail: &e.detail };
            Outcome::FetchError(&error)
        }
        T::HostOutcome::Failed(b) => Outcome::Failed(b),
    };
    f.resume_charged(epoch, outcome, work)
}

fn chan_in(c: &T::OutChannel) -> Chan {
    match c {
        T::OutChannel::Stdout => Chan::Stdout,
        T::OutChannel::StdoutBytes => Chan::StdoutBytes,
        T::OutChannel::Stderr => Chan::Stderr,
        T::OutChannel::Body => Chan::Body,
    }
}

fn spawn_fiber(shell: KRc<Shell>, parent: Option<&Fiber>, o: &T::ExecOpts) -> Result<Fiber, T::KernelError> {
    let env = env_in(&o.env)?;
    let args = collect(o.args.iter(), |a| Ok(a.as_slice())).map_err(mem_err)?;
    let opts = fiber::Opts {
        script: &o.script,
        overflow: o.script_overflow.as_ref().map(|s| (s.utf16_units, s.utf8_bytes)),
        env: &env,
        args: &args,
        raw_script: o.raw_script,
        replace_env: o.replace_env,
        cwd: o.cwd.as_deref(),
        bypass_custom: o.bypass_custom.as_deref(),
    };
    Fiber::spawn(shell, parent, &opts).map_err(mem_err)
}

impl E::GuestFiber for FiberRes {
    fn spawn(owner: E::ShellBorrow<'_>, parent: Option<E::FiberBorrow<'_>>, opts: T::ExecOpts) -> Result<E::Fiber, T::KernelError> {
        let work = HOST_WORK_SPENT.swap(0, Relaxed);
        configured()?;
        let shell = owner.get::<ShellRes>().0.clone();
        let parent = parent.as_ref().map(|p| p.get::<FiberRes>().0.borrow());
        let mut f = spawn_fiber(shell, parent.as_deref(), &opts)?;
        if work != 0 {
            f.charge_transfer_work(work);
        }
        rt::new_resource(FiberRes(RefCell::new(f)), |ptr| {
            // SAFETY: `ptr` is an owned FiberRes with the layout expected by the generated destructor.
            unsafe { E::Fiber::from_handle(Self::_resource_new(ptr)) }
        }).map_err(mem_err)
    }

    fn write_stdin(&self, chunk: Vec<u8>, last: bool) -> Result<(), T::KernelError> {
        self.0.borrow_mut().write_stdin(&chunk, last).map_err(call_err)
    }

    fn run(&self, fuel: u64) -> T::Step {
        let mut f = self.0.borrow_mut();
        let step = with_split_loader!(sync_module_readiness(&mut f); f.run(fuel));
        step_out(&mut f, step)
    }

    fn resume(&self, epoch: u64, outcome: T::HostOutcome) -> Result<T::Step, T::KernelError> {
        let mut f = self.0.borrow_mut();
        let work = HOST_WORK_SPENT.swap(0, Relaxed);
        let step = with_split_loader!(sync_module_readiness(&mut f); resume_in(&mut f, epoch, &outcome, work).map_err(call_err)?);
        Ok(step_out(&mut f, step))
    }

    fn read_call_input(&self, epoch: u64, fd: u32, max: u32) -> Result<Vec<u8>, T::KernelError> {
        let mut f = self.0.borrow_mut();
        let d = f.call_input_chunk(epoch, fd, max as usize).map_err(call_err)?;
        let bytes = drain_copy(d).map_err(mem_err)?;
        f.consume_call_input(bytes.len());
        Ok(bytes)
    }

    fn push_call_data(&self, epoch: u64, channel: T::OutChannel, chunk: Vec<u8>) -> Result<(), T::KernelError> {
        self.0.borrow_mut().push_call_data(epoch, chan_in(&channel), &chunk).map_err(call_err)
    }

    fn assign_variable(&self, epoch: u64, name: Vec<u8>, value: Vec<u8>, subscript: Option<Vec<u8>>) -> Result<(), T::KernelError> {
        self.0.borrow_mut().assign_variable(epoch, &name, &value, subscript.as_deref()).map_err(call_err)
    }

    fn set_call_env(&self, epoch: u64, env: Vec<T::EnvVar>) -> Result<(), T::KernelError> {
        let e = env_in(&env)?;
        self.0.borrow_mut().set_call_env(epoch, &e).map_err(call_err)
    }

    fn cancel(&self, reason: T::CancelReason) -> T::ExecResult {
        let r = match reason {
            T::CancelReason::Aborted => fiber::CancelReason::Aborted,
            T::CancelReason::Deadline => fiber::CancelReason::Deadline,
            T::CancelReason::Limit => fiber::CancelReason::Limit,
        };
        let result = self.0.borrow_mut().cancel(r);
        mem::reserve_scope(|| result_out(&result, 0, 0)).unwrap_or_else(|_| result_header(&result))
    }

    fn take_stdout(&self, max: u32) -> Vec<u8> {
        take_output(&mut self.0.borrow_mut(), false, max as usize)
    }

    fn take_stderr(&self, max: u32) -> Vec<u8> {
        take_output(&mut self.0.borrow_mut(), true, max as usize)
    }
    fn take_trace(&self, max: u32) -> Vec<T::TraceEvent> {
        let mut f = self.0.borrow_mut();
        let limit = (max as usize).min(fiber::TRACE_BUF_CAP);
        if limit == 0 || f.trace_events(1).is_empty() {
            return Vec::new();
        }
        let out = encode_trace(f.trace_events(limit))
            .or_else(|_| mem::reserve_scope(|| encode_trace(f.trace_events(1))))
            .unwrap_or_default();
        f.consume_trace(out.len());
        out
    }

    fn take_coverage(&self, max: u32) -> Vec<u16> {
        let mut f = self.0.borrow_mut();
        let hits = copy(f.coverage_hits((max as usize).min(1 << 19))).unwrap_or_default();
        f.consume_coverage(hits.len());
        hits
    }
}

fn trace_detail_out(d: &fiber::TraceDetail) -> Result<T::TraceDetail, MemError> {
    let value = match &d.value {
        fiber::TraceValue::Number(n) => T::TraceValue::Number(*n),
        fiber::TraceValue::Text(b) => T::TraceValue::Text(copy(b)?),
    };
    Ok(T::TraceDetail {
        key: copy_text(&d.key)?,
        value,
    })
}

fn trace_event_out(e: &fiber::TraceEvent) -> Result<T::TraceEvent, MemError> {
    Ok(T::TraceEvent {
        category: copy_text(&e.category)?,
        name: copy_text(&e.name)?,
        duration_ms: e.duration_ms,
        details: collect(e.details.iter(), trace_detail_out)?,
    })
}

fn encode_trace(events: &[fiber::TraceEvent]) -> Result<Vec<T::TraceEvent>, MemError> {
    let out = collect(events.iter(), trace_event_out)?;
    if !out.is_empty() {
        let mut specs = [(0usize, 0usize, 0usize); fiber::TRACE_BUF_CAP + 1];
        let mut n = 0;
        specs[n] = (out.len(), 32, 8);
        n += 1;
        for ev in &out {
            if !ev.details.is_empty() {
                specs[n] = (ev.details.len(), 24, 8);
                n += 1;
            }
        }
        rt::prepare_lowering(&specs[..n])?;
    }
    Ok(out)
}

fn take_output(f: &mut Fiber, stderr: bool, max: usize) -> Vec<u8> {
    let count = f.output_segment_len(stderr).min(max.min(1 << 20));
    let mut bytes = Vec::new();
    let mut reserve = |size| bytes.try_reserve_exact(size);
    let size = if reserve(count).is_ok() {
        count
    } else {
        let Some(size) = mem::reserve_scope(|| [16 << 10, 1024].into_iter()
            .map(|n| n.min(count)).find(|&n| reserve(n).is_ok())) else { return bytes; };
        size
    };
    f.drain_output(stderr, size, |s| bytes.extend_from_slice(s));
    bytes
}

fn all_output(f: &mut Fiber, stderr: bool) -> Result<Vec<u8>, MemError> {
    let len = f.output_len(stderr);
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| MemError::Ceiling)?;
    f.drain_output(stderr, len, |s| bytes.extend_from_slice(s));
    Ok(bytes)
}

// --------------------------------------------------------------------------------------- oneshot

/// Minimal `exec-oneshot` (the session drivers of L1c build on it): a throwaway volume and shell, the
/// script run to completion; a host call is a `bad-state`.
fn oneshot(req: T::OneshotReq) -> Result<T::OneshotResult, T::KernelError> {
    configured()?;
    if req.config.trace || req.config.coverage {
        return Err(kerr(T::KernelErrorCode::InvalidConfig, "trace and coverage have no channel in exec-oneshot"));
    }
    let overrides = overrides_of(&req.config.limits)?;
    let mut lim = Resolved::of_profile(req.config.limits.profile as usize);
    for (n, v) in &overrides {
        if !lim.set(n, *v) {
            return Err(kerr(T::KernelErrorCode::InvalidConfig, "unknown limit name"));
        }
    }
    let vfs = rc(Vfs::create(lim.vals[limits::I_FS_BYTES], limits::id_of_index(limits::I_FS_BYTES)).map_err(mem_err)?)?;
    for f in &req.files {
        let w = Op::WriteFile { path: &f.path, data: &f.data, offset: Some(0), truncate: true, mode: Some(f.mode), mtime_ms: None };
        vfs.op(w).map_err(|_| kerr(T::KernelErrorCode::InvalidConfig, "cannot place an input file"))?;
    }
    let sh = rc(create_shell(vfs.clone(), &req.config)?)?;
    let mut f = with_split_loader!(spawn_fiber(sh, None, &req.opts)? => prepare_oneshot_fiber);
    for (i, c) in req.stdin.chunks(1 << 20).enumerate() {
        let _ = i;
        f.write_stdin(c, false).map_err(call_err)?;
    }
    f.write_stdin(&[], true).map_err(call_err)?;
    let mut left = req.fuel;
    let result = loop {
        let slice = left.min(100_000);
        match with_split_loader!(f.run(slice) => reject_oneshot_module_wait) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {
                left -= slice;
                if left == 0 {
                    break f.cancel(fiber::CancelReason::Limit);
                }
            }
            Step::Host { .. } => return Err(kerr(T::KernelErrorCode::BadState, "the script needs a host call")),
        }
    };
    let stdout = all_output(&mut f, false).map_err(mem_err)?;
    let stderr = all_output(&mut f, true).map_err(mem_err)?;
    let mut changed = Vec::new();
    let mut removed: Vec<Vec<u8>> = Vec::new();
    if let Ok(Ok_::Paths(paths)) = vfs.op(Op::AllPaths) {
        for p in paths.iter() {
            if let Ok(Ok_::Info(s)) = vfs.op(Op::Stat(p)) {
                if s.kind != fs::Kind::File {
                    continue;
                }
                if let Ok(Ok_::Data(d)) = vfs.op(Op::ReadFile { path: p, offset: 0, len: u32::MAX }) {
                    let same = req.files.iter().any(|x| x.path.as_slice() == p.as_slice() && x.data.as_slice() == d.as_slice());
                    if !same {
                        changed.try_reserve(1).map_err(|_| mem_err(MemError::Ceiling))?;
                        changed.push(T::OneshotFile { path: copy(p).map_err(mem_err)?, data: copy(&d).map_err(mem_err)?, mode: s.mode });
                    }
                }
            }
        }
        for x in &req.files {
            if !paths.iter().any(|p| p.as_slice() == x.path.as_slice()) {
                removed.try_reserve(1).map_err(|_| mem_err(MemError::Ceiling))?;
                removed.push(copy(&x.path).map_err(mem_err)?);
            }
        }
    }
    let outcome = result_out(&result, changed.len(), removed.len()).map_err(mem_err)?;
    Ok(T::OneshotResult { outcome, stdout, stderr, changed, removed })
}

super::kernel::export!(Kernel with_types_in super::kernel);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::KVec;
    use crate::util::bytes_in;

    fn write_op(scratch: &Budget, len: usize) -> BatchOp {
        let fill = std::vec![7u8; len];
        BatchOp::WriteFile {
            path: bytes_in(b"/f", scratch).unwrap(),
            data: bytes_in(&fill, scratch).unwrap(),
            offset: Some(0),
            truncate: true,
            mode: None,
            mtime_ms: None,
        }
    }

    #[test]
    fn oversized_batches_are_refused_before_lowering() {
        crate::mem::testing::reset(1 << 30);
        let scratch = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        // Two 600 KiB payloads fit the per-value cap but exceed the batch bound
        // (1 MiB plus path slack, D6.4): the batch is refused before lowering.
        let mut ops = KVec::new_in(&scratch);
        ops.try_push(write_op(&scratch, 600 << 10)).unwrap();
        ops.try_push(write_op(&scratch, 600 << 10)).unwrap();
        assert!(batch_total_bytes(&ops) > MAX_BATCH_VALUE);
        assert!(matches!(req_out(&HostReq::FsBatch { mount_id: 1, ops }), Err(MemError::Overflow)));
        // A single chunk stays under the bound.
        let mut small = KVec::new_in(&scratch);
        small.try_push(write_op(&scratch, 16)).unwrap();
        assert_eq!(batch_total_bytes(&small), 18);
    }
}

// Keep the default expressions and their panic locations aligned with the baseline.
#[cfg(not(feature = "split-loader"))]
macro_rules! with_split_loader {
    ($prepare:expr; $value:expr) => { $value };
    ($value:expr => $hook:path) => { $value };
}

#[cfg(feature = "split-loader")]
macro_rules! with_split_loader {
    ($prepare:expr; $value:expr) => {{
        $prepare;
        $value
    }};
    ($value:expr => $hook:path) => { $hook($value) };
}

use with_split_loader;

#[cfg(feature = "split-loader")]
fn sync_module_readiness(f: &mut Fiber) {
    f.mark_modules_installed(super::modules::ready_mask());
}

#[cfg(feature = "split-loader")]
fn publish_module_wait(step: Step) -> Step {
    match step {
        Step::Host { epoch, req: HostReq::Module(mask) } => {
            super::modules::publish(mask, epoch);
            Step::OutOfFuel
        }
        step => step,
    }
}

#[cfg(feature = "split-loader")]
fn prepare_oneshot_fiber(mut f: Fiber) -> Fiber {
    sync_module_readiness(&mut f);
    f
}

#[cfg(feature = "split-loader")]
fn reject_oneshot_module_wait(step: Step) -> Step {
    match step {
        Step::Host { req: HostReq::Module(_), .. } => core::arch::wasm32::unreachable(),
        step => step,
    }
}
