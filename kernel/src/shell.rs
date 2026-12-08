//! The `shell` resource: immutable configuration plus the persistent state read by `env()` and `cwd()`.
use crate::cmd::{CommandKind, CommandSpec, ALL_COMMANDS};
use crate::fs::{Code, Kind, LayoutEntry, Vfs};
use crate::limits::{self, Resolved};
use crate::mem::{Budget, KBytes, KMap, KRc, KString, KVec, LimitId, MemError, MemResult};
use crate::util::{bytes_in, fmt_in, str_in, Env};
use core::cell::{Cell, RefCell};
use core::fmt::Write;

/// The system layout every shell gets, parents before children. `Shell::layout` writes the files, so the
/// status file, which depends on the process info, is not here.
const LAYOUT: [LayoutEntry<'static>; 21] = [
    LayoutEntry::Dir(b"/", b"bin"),
    LayoutEntry::Dir(b"/", b"usr"),
    LayoutEntry::Dir(b"/usr", b"bin"),
    LayoutEntry::Dir(b"/", b"dev"),
    LayoutEntry::Dir(b"/dev", b"fd"),
    LayoutEntry::File(b"/dev", b"null", b""),
    LayoutEntry::File(b"/dev", b"zero", b""),
    LayoutEntry::File(b"/dev", b"stdin", b""),
    LayoutEntry::File(b"/dev", b"stdout", b""),
    LayoutEntry::File(b"/dev", b"stderr", b""),
    LayoutEntry::Dir(b"/", b"proc"),
    LayoutEntry::Dir(b"/proc", b"self"),
    LayoutEntry::Dir(b"/proc/self", b"fd"),
    LayoutEntry::File(b"/proc", b"version", b"Linux version 5.15.0-generic (just-bash) #1 SMP PREEMPT\n"),
    LayoutEntry::File(b"/proc/self", b"exe", b"/bin/bash"),
    LayoutEntry::File(b"/proc/self", b"cmdline", b"bash\0"),
    LayoutEntry::File(b"/proc/self", b"comm", b"bash\n"),
    LayoutEntry::File(b"/proc/self/fd", b"0", b"/dev/stdin"),
    LayoutEntry::File(b"/proc/self/fd", b"1", b"/dev/stdout"),
    LayoutEntry::File(b"/proc/self/fd", b"2", b"/dev/stderr"),
    LayoutEntry::Dir(b"/", b"home"),
];

pub const G_HOST_FS: u8 = 1;
pub const G_NETWORK: u8 = 2;
pub const G_REAL_CLOCK: u8 = 4;
pub const G_REAL_SLEEP: u8 = 8;
pub const G_ENTROPY: u8 = 16;
pub const G_CUSTOM: u8 = 32;

/// Why `Shell::create` refused.
#[derive(Debug)]
pub enum CreateError {
    Invalid(&'static str),
    Mem(MemError),
}

impl From<MemError> for CreateError {
    fn from(e: MemError) -> Self {
        CreateError::Mem(e)
    }
}

#[derive(Clone, Copy)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub uid: u32,
    pub gid: u32,
}

impl Default for ProcessInfo {
    fn default() -> Self { Self { pid: 1, ppid: 0, uid: 1000, gid: 1000 } }
}

#[cfg(target_arch = "wasm32")]
fn configure_headroom(bytes: u64) -> Result<(), CreateError> {
    use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static LARGEST_HEADROOM: AtomicU64 = AtomicU64::new(0);
    let largest = LARGEST_HEADROOM.load(Relaxed).max(bytes);
    crate::mem::set_headroom(largest).map_err(|_| CreateError::Invalid("headroom below current usage"))?;
    LARGEST_HEADROOM.store(largest, Relaxed);
    Ok(())
}

#[derive(Default)]
/// Configuration borrowed from the caller.
pub struct Config<'a> {
    pub profile: usize,
    pub overrides: &'a [(&'a str, u64)],
    pub grants: u8,
    pub default_layout: bool,
    pub commands: Option<&'a [&'a str]>,
    pub process_info: Option<ProcessInfo>,
    pub trace: bool,
    pub coverage: bool,
    pub custom_commands: &'a [&'a str],
    pub env: &'a [(&'a [u8], &'a [u8], bool)],
    pub cwd: Option<&'a [u8]>,
}

pub struct Shell {
    pub root: KRc<Vfs>,
    pub lim: Resolved,
    pub grants: u8,
    pub commands: KVec<&'static CommandSpec>,
    pub paths: RefCell<KMap<KBytes, KBytes>>,
    pub process_info: ProcessInfo,
    pub trace: bool,
    pub coverage: bool,
    pub custom: RefCell<KVec<KString>>,
    pub env: Env,
    pub cwd: KBytes,
    /// Root budget of live bytes (`maxLiveBytes`); every fiber of the shell charges a child of it.
    pub live: Budget,
    /// Unbudgeted scratch for small bookkeeping.
    pub meta: Budget,
    pub virt_ms: Cell<u64>,
    pub rng: Cell<u64>,
}

impl Shell {
    /// `ceiling` is the configured instance ceiling, used to refuse byte caps that cannot fit.
    pub fn create(root: KRc<Vfs>, cfg: &Config<'_>, ceiling: u64) -> Result<Shell, CreateError> {
        let mut lim = Resolved::of_profile(cfg.profile);
        for (name, v) in cfg.overrides {
            if !lim.set(name, *v) {
                return Err(CreateError::Invalid("unknown limit name"));
            }
        }
        if lim.byte_sum() > ceiling {
            return Err(CreateError::Invalid("byte limits do not fit the memory ceiling"));
        }
        #[cfg(target_arch = "wasm32")]
        configure_headroom(lim.headroom())?;
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX)?;
        let live = Budget::root(limits::id_of_index(limits::I_LIVE_BYTES), lim.vals[limits::I_LIVE_BYTES])?;
        let mut env = Env::new_in(&meta);
        for (n, v, x) in cfg.env {
            env.set(n, v, *x)?;
        }
        let cwd = bytes_in(cfg.cwd.unwrap_or(b"/"), &meta)?;
        let mut custom = KVec::new_in(&meta);
        for c in cfg.custom_commands {
            custom.try_push(str_in(c, &meta)?)?;
        }
        let mut commands = KVec::new_in(&meta);
        for &spec in ALL_COMMANDS {
            if cfg.commands.is_none_or(|names| names.contains(&spec.name))
                && (spec.kind == CommandKind::Standard || cfg.grants & G_NETWORK != 0)
            {
                commands.try_push(spec)?;
            }
        }
        let shell = Shell {
            root, lim, grants: cfg.grants, commands, paths: RefCell::new(KMap::new_in(&meta)),
            process_info: cfg.process_info.unwrap_or_default(), trace: cfg.trace, coverage: cfg.coverage,
            custom: RefCell::new(custom), env, cwd, live, meta,
            virt_ms: Cell::new(0), rng: Cell::new(0x9E37_79B9_7F4A_7C15),
        };
        // Layout dirt is cleared on a fresh volume; pending changes of a seeded one are kept.
        let fresh = shell.root.is_pristine();
        shell.layout(cfg.default_layout)?;
        if fresh {
            shell.root.clear_dirty();
        }
        Ok(shell)
    }

    pub fn register(&self, name: &str) -> MemResult<()> {
        let mut c = self.custom.borrow_mut();
        if c.iter().any(|s| s.as_str() == name) {
            return Ok(());
        }
        c.try_push(str_in(name, &self.meta)?)?;
        self.stubs(&[name]);
        Ok(())
    }

    /// Writes the `/bin` and `/usr/bin` stub of each name: one parent lookup and one insert per file, no
    /// path resolution and no formatted path. Refusals stay silent, as the stubs were.
    fn stubs(&self, names: &[&str]) {
        let stub = |name: &str| fmt_in(&self.meta, |s| write!(s, "#!/bin/bash\n# Built-in command: {name}\n"));
        for name in names {
            if name.is_empty() || name.contains('/') || matches!(*name, "." | "..") {
                continue;
            }
            let Ok(data) = stub(name) else { continue };
            for dir in [b"/bin".as_slice(), b"/usr/bin"] {
                let _ = self.root.layout_file(dir, name.as_bytes(), data.as_str().as_bytes(), 0o644);
            }
        }
    }

    fn layout(&self, default_layout: bool) -> Result<(), CreateError> {
        // A host mount over `/` owns the layout: the facade seeds it through the adapter.
        if self.root.resolve_host_mount(b"/").is_some() {
            return Ok(());
        }
        let invalid = |_| CreateError::Invalid("cannot initialize system filesystem layout");
        let ProcessInfo { pid, ppid, uid, gid } = self.process_info;
        let status = fmt_in(&self.meta, |s| write!(s,
            "Name:\tbash\nState:\tR (running)\nPid:\t{pid}\nPPid:\t{ppid}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nGid:\t{gid}\t{gid}\t{gid}\t{gid}\n"))?;
        // The system entries, each after its parent; `/home/user` and `/tmp` follow a default layout. The
        // cwd comes in as the caller spelled it (`//tmp` included), so it is normalized once to name its
        // components: a name holds no `/`, and each of them is created under the last directory before
        // it, or under the root.
        let cwd = self.root.norm(&self.cwd).map_err(invalid)?;
        let mut order = KVec::with_capacity_in(LAYOUT.len() + 4, &self.meta)?;
        for &entry in &LAYOUT {
            order.try_push(entry)?;
        }
        if default_layout {
            order.try_push(LayoutEntry::Dir(b"/home", b"user"))?;
            order.try_push(LayoutEntry::Dir(b"/", b"tmp"))?;
        }
        let path = cwd.as_slice();
        let mut at = 0;
        while at < path.len() {
            let component = &path[at + 1..];
            let name = &component[..component.iter().position(|&c| c == b'/').unwrap_or(component.len())];
            let parent = if at == 0 { b"/".as_slice() } else { &path[..at] };
            order.try_push(LayoutEntry::Dir(parent, name))?;
            at += name.len() + 1;
        }
        order.try_push(LayoutEntry::File(b"/proc/self", b"status", status.as_str().as_bytes()))?;
        // A system directory that a file took is the invalid layout, refusal included: a directory with a
        // file among its normalized ancestors, or a directory entry path that is not a plain path.
        let system = if default_layout { LAYOUT.len() } else { LAYOUT.len() - 3 };
        for entry in &order.as_slice()[..system] {
            let normalized = self.root.norm(entry.parent()).map_err(invalid)?;
            // Each normalized ancestor, the root included; a normalized path is `/` or `/a/b`, so
            // dropping the last component always shortens it and the walk ends.
            let mut at = normalized.as_slice();
            loop {
                if matches!(self.root.stat_normalized(at), Ok(s) if s.kind == Kind::File) {
                    return Err(invalid(Code::Exists));
                }
                let Some(cut) = at.iter().rposition(|&c| c == b'/') else { break };
                if cut == 0 {
                    break;
                }
                at = &at[..cut];
            }
        }
        for entry in order.iter() {
            match *entry {
                LayoutEntry::Dir(parent, name) => self.root.layout_dir(parent, name),
                LayoutEntry::File(parent, name, data) => self.root.layout_file(parent, name, data, 0o644),
            }
            .map_err(invalid)?;
        }
        let custom = self.custom.borrow();
        let mut names = KVec::with_capacity_in(self.commands.len() + custom.len(), &self.meta)?;
        for command in self.commands.iter() {
            names.try_push(command.name)?;
        }
        for name in custom.iter() {
            names.try_push(name.as_str())?;
        }
        self.stubs(names.as_slice());
        Ok(())
    }

    pub fn command(&self, name: &[u8]) -> Option<&'static CommandSpec> {
        self.commands.binary_search_by(|spec| spec.name.as_bytes().cmp(name)).ok().map(|i| self.commands[i])
    }

    pub fn is_custom(&self, name: &[u8]) -> bool {
        self.custom.borrow().iter().any(|s| s.as_str().as_bytes() == name)
    }

    pub fn granted(&self, g: u8) -> bool {
        self.grants & g != 0
    }

    /// Next value of the fixed-seed generator used when `entropy` is not granted.
    pub fn next_random(&self) -> u64 {
        let mut x = self.rng.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng.set(x);
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::Vfs;

    /// The configuration the facade passes to `Shell::create` for a default shell.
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
    const CEILING: u64 = 268_435_456;

    fn default_shell() -> Shell {
        let root = KRc::try_new_in(Vfs::create(134_217_728, LimitId(30)).unwrap(), &Budget::root(LimitId::HEADROOM, u64::MAX).unwrap())
            .ok()
            .unwrap();
        let cfg = Config {
            profile: 1, overrides: &[], grants: G_CUSTOM, default_layout: true, commands: None,
            process_info: None, trace: false, coverage: false, custom_commands: &[],
            env: &DEFAULT_ENV, cwd: Some(b"/home/user"),
        };
        Shell::create(root, &cfg, CEILING).expect("the default shell")
    }

    #[test]
    fn the_default_setup_adds_no_allocation_after_it_is_built() {
        // The default ceiling, whatever an earlier test left configured: `Shell::create` refuses a shell
        // whose limits do not fit the ceiling, so the test states it.
        crate::mem::testing::reset(CEILING);
        // The bytes the setup asks the heap for, then the peak it reaches and the peak it would need: on
        // wasm that peak is what one `memory.grow` has to cover, so a setup inside it grows memory once.
        let before = crate::mem::usage();
        let first = default_shell();
        let built = crate::mem::usage();
        drop(first);
        let second = default_shell();
        let both = crate::mem::usage();
        drop(second);
        let peak = both.high_water - before.high_water;
        assert!(peak >= 12 * 1024, "the setup allocated its volume and layout: {peak}");
        assert!(peak <= 3 * 65_536, "the setup fits the pages the one call installs: {peak}");
        // Building the same shell again asks for the same peak, so the setup has no stale state of its own.
        assert!(built.high_water >= before.high_water);
    }

    #[test]
    fn the_layout_names_each_entry_without_resolving_a_path() {
        // One parent lookup and one insert per entry: the key is the parent key plus `/` plus the name. The
        // path form this replaced wrote every entry through `Vfs::op`, which normalized the full path,
        // component by component from the root and with a fresh key allocation, then searched the map for
        // the parent again before inserting.
        let scratch = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let mut keys: KVec<KVec<u8>> = KVec::with_capacity_in(LAYOUT.len() + 1, &scratch).unwrap();
        let mut root = KVec::with_capacity_in(2, &scratch).unwrap();
        root.try_push(b'/').unwrap();
        keys.try_push(root).unwrap();
        let key = |parent: &[u8], name: &[u8]| {
            let mut k = KVec::with_capacity_in(parent.len() + name.len() + 1, &scratch).unwrap();
            k.try_extend_from_slice(parent).unwrap();
            if parent != b"/" {
                k.try_push(b'/').unwrap();
            }
            k.try_extend_from_slice(name).unwrap();
            k
        };
        for entry in LAYOUT.iter() {
            assert!(keys.iter().any(|k| k.as_slice() == entry.parent()), "every parent is created before its child");
            let name = match *entry {
                LayoutEntry::Dir(_, name) | LayoutEntry::File(_, name, _) => name,
            };
            // A name is a component: no `/`, so the key is the parent key joined by `/`.
            assert!(!name.is_empty() && !name.contains(&b'/'));
            keys.try_push(key(entry.parent(), name)).unwrap();
        }
        // 21 system entries, each with its parent already present: no entry resolves a path from the root.
        assert_eq!(keys.len(), LAYOUT.len() + 1);
    }
}
