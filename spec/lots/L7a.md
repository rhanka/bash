# Lot L7a — VFS Completion

- **Size:** 3 points
- **Tier:** Mid — Gemini 4 Neon (or Gemini 4 Hydrogen; Muse 1.3 xhigh from 22/11 19:00; PLAN §8 Mid baseline: Codex Sol 6.1 medium, fallback Sonnet 5.5)
- **Review:** Carbon
- **Wave:** W6 (Slot B: `L7a -> L12 -> L1c`, beside `L5` in Slot A; feeds `L13`, `L9a-1`/`L9b`, `L14a`, `L16a-1`)
- **Depends on:** `L2` (`kernel::fs` slice, `InMemoryFs`, facade/driver), `L2c` (shipped bundler, lazy `ext.js` chunk, passive default snapshot), `L7b` (`OverlayFs`, `ReadWriteFs`, `serveFsBatch`), `L7c` (`isolation: "separate" | "shared"`, `serveKernelVolume`), `L1d` (observability) — all merged on `main`
- **Branch:** `feat/l7a-vfs-complete`
- **Worktree:** `tmp/wt-l7a`
- **Outcome:** Complete kernel and host virtual filesystem required by `L13` (`sed`), `L16a-1` (`gzip`, `gunzip`, `zcat`, `tar`), and `L9b` (`ln`, `readlink`, `cp`, `mv`, `rm`, `mkdir`, `rmdir`, `chmod`, `touch`, `stat`, `mktemp`, `ls`): all 21 WIT `fs-op` variants implemented in `kernel::fs::Vfs`, mount-local symbolic links and copy-on-write hard links with shared `KRc` content and `FsStat.identity` until the first content write, zero-copy intra-volume `mv`, `createExclusive`, all `BufferEncoding` modes (`utf8`, `utf-8`, `ascii`, `latin1`, `binary`, `base64`, `hex`), `InMemoryFsOptions` (`maxTotalBytes`), lazy files (`initialFiles` function providers, `writeFileLazy`, kernel `HostReq::LazyFile` streaming via `OutChannel::Body`), `MountableFs` (standalone JS router plus `vfs.mountVfs` intra-kernel mounts and `vfs.mountHost` mounts), unified resumable `VfsAccess` helper on `kernel::cmd` for downstream commands, `vfs.takeDirty()`, `BashOptions.journal`, and `bash.compact()`, while keeping `B_cold <= 58,000 B` and all five 22/11 JS budgets green.

Normative references: `spec/SPEC_EVOL_BASH_SANDBOX.md` v1.6 (D5, D6.2, D6.4, D7, D8, D13, D20, D27; S4, S10, S12; Annex B, Annex D.1, Annex D.3, Annex F, Annex H), `plan/PLAN_BASH_SANDBOX_V1.md` v1.3 (§6 clean-room handoff, §7 validation, §8 lot L7a), `wit/sentropic-bash.wit` (frozen ABI), `spec/lots/L7b.md`, `spec/lots/L7c.md`, `spec/lots/L2c.md`.

---

## 1. Lane rules

- **Room-2 clean-room rules apply (`EVOL` D20, Annex F).** Do not read `tmp/refs/**`, `tmp/bench-engines/**`, or any external reference source, tarball, or test file. Every required type, method, error string, mode bit, symlink rule, and boundary condition is specified in full in this document.
- **Zero `unsafe` in `kernel/src/fs.rs`, `kernel/src/cmd/**`, or any new Rust file.** `kernel::mem` already encapsulates the allocator and pointer primitives (`G7` enforces this).
- **Kernel memory discipline (`G6`, `EVOL` D7/S4).** Inside `kernel/src/` (outside `kernel/src/glue/` and `kernel/src/mem/`), never use `alloc` containers (`Vec`, `String`, `Box`, `BTreeMap`, `Rc`). Allocate exclusively through `kernel::mem` (`KBytes`, `KChunks`, `KVec`, `KMap`, `KRc`, `Budget`, `MemResult`). In `kernel/src/glue/adapt.rs`, call `rt::prepare_lowering` before constructing ABI return lists.
- **Browser and import gates (`G1`, `G2`, `G5`).** Zero `node:*` imports in `host/core/**` or `host/browser.js` (including no `Buffer` reliance — `host/core/**` must execute identically when `globalThis.Buffer` is `undefined`). Zero bare module specifiers; every dynamic `import()` in `host/core/**` must be a single- or double-quoted static relative literal (`import("./ext.js")`).
- **Cold-path JS budget (`EVOL` Annex H, 22/11 owner budgets).** Gate L2 fix5 measured `B_cold = 57,627 B` against the hard cap `B_cold <= 58,000 B` (`+373 B` margin), while `B_total = 68,852 B <= 75,000 B` (`+6,148 B` margin). Keep all asynchronous `MountableFs` operations, lazy-file materialization / `serveLazyFile`, and `bash.compact()` / journal rebuild inside modules imported exclusively by `host/core/ext.js` (which `tools/bundle.mjs` flattens into the existing shipped lazy chunk `dist/js/core/ext.js` at **zero `B_cold` cost** and **zero new shipped file entries** in `package.json`). Factor repeated `#unwrap`/`#ready`/`resolve` boilerplate in `host/core/fs.js` so `B_cold` stays `<= 58,000 B`.
- **Null-prototype host maps (`EVOL` S10).** Every JS map or plain object keyed by guest paths or environment names uses `new Map()` or `Object.create(null)`.
- **No `/tmp` writes, no Python, no Docker, no git attribution trailers.** Keep all scratch data under `<worktree>/tmp/`. Never use the forbidden words listed in the conductor rules. Do not commit if orchestrated by a lane that asks for uncommitted worktree changes; otherwise follow standard lot verification (`make check`).

---

## 2. Scope

### 2.1 Already on `main` (input baseline)

- **`wit/sentropic-bash.wit` (frozen):** Already declares all 21 `fs-op` variants (`stat`, `lstat`, `exists`, `read-link`, `real-path`, `read-dir`, `read-dir-plus`, `walk`, `all-paths`, `read-file`, `write-file`, `write-lazy`, `create-exclusive`, `mkdir`, `remove`, `copy`, `rename`, `symlink`, `hard-link`, `chmod`, `utimes`), all 8 `fs-ok` variants (`none`, `flag`, `info`, `path`, `data`, `paths`, `entries`, `entries-plus`), `changed-file { path, removed }`, `vfs.{mount-vfs, mount-host, unmount, take-dirty, used-bytes}`, `host-req::lazy-file(bytes)`, and `out-channel::body`.
- **`kernel/src/fs.rs` (L2 first slice):** Implements `Kind::{File, Dir}`, `Stat`, `Lstat` (aliased to `Stat`), `Exists`, `ReadDir`, `AllPaths`, `ReadFile`, `WriteFile`, `Mkdir`, `Remove`, `mount_host`, `unmount`, `resolve_host_mount`, and returns `Code::Unsupported` (`Op::Other`) for the remaining 12 `fs-op` variants, `mount_vfs`, and returns an empty `Vec` from `take_dirty`.
- **`host/core/fs.js` (`InMemoryFs`):** Implements 14 `IFileSystem` methods plus `mkdirSync` and `writeFileSync`; throws `ENOSYS` on `createExclusive`, `cp`, `mv`, `chmod`, `symlink`, `link`, `readlink`, `realpath`, `utimes`; rejects lazy reads with `NotSupportedError`; supports only `utf8` and `latin1`/`binary` encodings; omits `FsStat.identity` and `InMemoryFsOptions`.
- **`host/core/fs-batch.js` & `host/node/{overlay-fs,read-write-fs}.js` (L7b):** Already maps 20 `fs-op` variants against host `IFileSystem` adapters (`write-lazy` throws `ENOSYS`), and implements `OverlayFs` and `ReadWriteFs` on Node.
- **`host/core/{facade,driver}.js` (L7c & L2c):** Implements `isolation: "separate" | "shared"`, `serveKernelVolume`, and L2c default snapshot eligibility (`host/core/snapshot.js`).

### 2.2 In scope for `L7a`

1. **Kernel `Vfs` completion (`kernel/src/fs.rs`, `kernel/src/glue/adapt.rs`):**
   - Refcounted file bodies (`KRc<RefCell<KChunks>>` or `KRc<FileBody>`) with copy-on-write on overwrite/append when shared, zero-copy `Rename` (`mv`), exact retained-content byte accounting alongside the `Budget` heap cap, and monotonic per-entry `ino`.
   - Symbolic links (`Kind::Symlink`), `MAX_SYMLINK_DEPTH = 40`, intermediate vs leaf symlink resolution rules across all 21 operations, `Code::LinkLoop` (`ELOOP`), and NUL-byte handling.
   - Lazy file entries in `Vfs` (`Op::WriteLazy`), unmaterialized metadata preservation (`mode`, `mtime_ms`, `ino`, `origin`), materialization via `HostReq::LazyFile` + `OutChannel::Body` on kernel fibers and via `InMemoryFs` provider invocation on direct JS calls.
   - Implementation of all 12 remaining `Op` variants (`ReadLink`, `RealPath`, `ReadDirPlus`, `Walk`, `WriteLazy`, `CreateExclusive`, `Copy`, `Rename`, `Symlink`, `HardLink`, `Chmod`, `Utimes`) and `Ok_` variants (`Path`, `EntriesPlus`).
   - Intra-kernel sub-mounts (`Vfs::mount_vfs`) and non-root host mounts (`Vfs::mount_host`), virtual mount-point ancestor directories, mount-point `EBUSY` / `EXDEV` guards, and intra-kernel cross-`Vfs` `Copy`/`Rename`.
   - Coalesced dirty-path tracking (`Vfs::take_dirty`).
2. **Unified resumable kernel VFS helper (`kernel/src/cmd/mod.rs`, `kernel/src/fiber.rs`, `kernel/src/fiber/vm.rs`, `kernel/src/fiber/testcmd.rs`):**
   - `VfsAccess` resumable state machine on `CmdCtx` so `L5` (redirections/`cd`/`pwd`), `L13` (`sed`), `L16a-1` (`gzip`, `tar`), and `L9b` commands execute all 21 VFS operations seamlessly across local `Vfs`, `mount_vfs`, `mount_host` (with 1 MiB chunking and `G_HOST_FS` checks), and unmaterialized `Lazy` files without per-command host-call boilerplate.
   - Update `vm.rs` `stat_lookup` (so `PATH` and explicit command lookup follow symlinks and `mount_vfs` mounts) and `testcmd.rs` (`__cat`, `__write`, `__walk`, `__lazy`, plus new `__vfs` test command) to run through the completed VFS + lazy-materialization path.
3. **`InMemoryFs` completion (`host/core/fs.js`, `host/core/bytes.js`, `host/core/ext.js`):**
   - All 23 `IFileSystem` methods working (zero `ENOSYS` stubs), `InMemoryFsOptions` (`{ maxTotalBytes?: number }`), `FsStat.identity` (`"memfs:<volId>:<ino>"`) and `FsStat.dev = volId`, `EPERM` on non-regular-file `link()`, missing-parent auto-creation on `writeFile`/`writeFileSync`/`appendFile`/`writeFileLazy`/`cp`/`mv`/`symlink`/`link`, all 7 `BufferEncoding` values (`utf8`, `utf-8`, `ascii`, `latin1`, `binary`, `base64`, `hex`), and working `initialFiles` lazy providers + `writeFileLazy`.
4. **`MountableFs` (`host/core/mountable-fs.js`, `host/core/ext.js`, `host/index.js`, `host/browser.js`, `types/core.d.ts`):**
   - Exported from both `@sentropic/bash` (`.` ESM and CJS) and `@sentropic/bash/browser`.
   - Full standalone `IFileSystem` router + `mount`, `unmount`, `getMounts`, `isMountPoint`, `mkdirSync`, `writeFileSync`, `readdirWithFileTypes`, virtual mount parents, `EBUSY`/`EXDEV`/`EINVAL` guards, cross-mount `cp`/`mv`, and `new Bash({ fs: mountableFs })` integration (`vfs.mountVfs` for co-located `InMemoryFs` mounts in `"shared"` mode, `vfs.mountHost` for separate-store `InMemoryFs` volumes and host `IFileSystem` mounts).
5. **Journal and `bash.compact()` (`host/core/facade.js`, `host/core/snapshot.js`, `host/core/ext.js`, `types/core.d.ts`):**
   - `BashOptions.journal?: boolean` (registered in `OPTION_NAMES` and `PREDICATE_OPTIONS`).
   - `bash.compact(): Promise<void>` lowering live linear-memory / `usage().used` on a healthy instance and rebuilding a fresh store + `Vfs` + `Shell` from the host journal after a kernel trap when `journal: true` without touching the poisoned instance (`S12`).
6. **Parity replay & exit gates (`harness/parity/l7a-adapter.mjs`, `test/cases/l7a/*.case.json`, `test/l7a-*.test.mjs`).**

### 2.3 Out of scope for `L7a`

- Implementing the shell commands `ln`, `readlink`, `cp`, `mv`, `rm`, `mkdir`, `rmdir`, `chmod`, `touch`, `stat`, `mktemp`, `ls` (`L9b`), `find` (`L10b`), `sed` (`L13`), `gzip`/`gunzip`/`zcat`/`tar` (`L16a-1`) — `L7a` builds the VFS primitives and `VfsAccess` helper they consume.
- Modifying `OverlayFs` or `ReadWriteFs` (`L7b`, already complete).
- Benchmark harness (`L12`).

---

## 3. Allowed paths, `BR` exceptions, and W6 merge touchpoints

### 3.1 Allowed paths

- `kernel/src/fs.rs`
- `kernel/src/glue/adapt.rs`
- `kernel/src/limits.rs` (only to export `I_TRAVERSAL_ENTRIES`, `I_TRAVERSAL_DEPTH`, `I_TRAVERSAL_WORK` index constants + unit-test assertions; keep every `L(...)` row line untouched)
- `kernel/src/shell.rs`
- `kernel/src/cmd/mod.rs`
- `kernel/src/fiber.rs`
- `kernel/src/fiber/vm.rs`
- `kernel/src/fiber/testcmd.rs`
- `host/core/bytes.js`
- `host/core/fs.js`
- `host/core/mountable-fs.js` *(new; imported into `shared.js` for synchronous class/mount surface)*
- `host/core/vfs-ext.js` *(new; imported **only** by `host/core/ext.js` so `tools/bundle.mjs` flattens it into `dist/js/core/ext.js`)*
- `host/core/ext.js`
- `host/core/facade.js`
- `host/core/driver.js`
- `host/core/fs-batch.js`
- `host/core/membrane.js`
- `host/core/snapshot.js`
- `host/index.js`
- `host/browser.js`
- `types/core.d.ts`
- `harness/parity/l7a-adapter.mjs` *(new)*
- `test/cases/l7a/*.case.json` *(Room-1 oracle cases)*
- `DIVERGENCES.md` and `test/parity/exclusions.json` *(Room 1 registers V15 with the oracle cases)*
- `test/l7a-*.test.mjs` *(new)*
- `test/pack.test.mjs` *(extend symbol/type assertions for `MountableFs` and `compact`; do **not** alter `EXPECTED_DEFAULT` or `EXPECTED_JCO`)*
- `dist/**` and `packages/bash-jco/dist/**` *(regenerated exclusively via `node tools/build.mjs`)*

### 3.2 `BR` scope exceptions

**None (`0` `BR` exceptions).** Do **not** modify `wit/**`, `Makefile`, `package.json`, `packages/bash-jco/package.json`, `Cargo.toml`, `Cargo.lock`, `kernel/Cargo.toml`, `kernel/src/mem/**`, `tools/**`, or `host/node/**`. Because `host/core/vfs-ext.js` is imported only by `host/core/ext.js`, `tools/bundle.mjs` flattens it into `dist/js/core/ext.js` automatically without changing the shipped file list in either package manifest.

### 3.3 Wave W6 merge touchpoints

- **With `L5` (Wave W6 Slot A):** `L5` adds shell loops, functions, subshells, `cd`/`pwd`, and fd redirections in `kernel/src/fiber/vm.rs`. Keep `L7a`'s edits in `vm.rs` confined to `stat_lookup` (`PATH`/command stat following symlinks and `mount_vfs`); put all VFS and resumable `VfsAccess` logic in `kernel/src/fs.rs` and `kernel/src/cmd/mod.rs` so `L7a` builds cleanly off `main` before `L5` merges and merges cleanly with `L5`.
- **With `L12` (Wave W6 Slot B successor):** `L12` runs sequentially after `L7a` in Slot B (`L7a -> L12 -> L1c`) and touches only `bench/**`, `tools/check.mjs`, `tools/measure-l2.mjs`, and `test/l12-*.test.mjs` — zero file overlap.
- **With `L2c` passive snapshot:** Running `node tools/build.mjs` automatically re-runs `tools/snapshot.mjs` to regenerate the passive default snapshot in `dist/js/kernel/kernel.core.wasm` for the updated kernel. Ensure `Vfs::create` on an empty default `Shell::create` remains deterministic (no host clock or entropy calls during `Vfs::create` or `Shell::create`).

---

## 4. Exact interfaces

### 4.1 Rust kernel `fs` module (`kernel/src/fs.rs`)

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Dir,
    Symlink,
}

/// Maximum symlink expansions permitted in one path resolution before `Code::LinkLoop`.
pub const MAX_SYMLINK_DEPTH: usize = 40;

#[derive(Clone, Copy, Debug)]
pub struct Stat {
    pub kind: Kind,
    pub size: u64,
    pub mode: u32,
    pub mtime_ms: i64,
    pub dev: u64,
    pub ino: u64,
}

pub struct ChangedEntry {
    pub path: KBytes,
    pub removed: bool,
}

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
    WriteFile {
        path: &'a [u8],
        data: &'a [u8],
        offset: Option<u64>,
        truncate: bool,
        mode: Option<u32>,
        mtime_ms: Option<i64>,
    },
    WriteLazy { path: &'a [u8], mode: u32, mtime_ms: Option<i64> },
    CreateExclusive { path: &'a [u8], mode: u32, directory: bool },
    Mkdir { path: &'a [u8], recursive: bool, mode: Option<u32> },
    Remove { path: &'a [u8], recursive: bool, force: bool },
    Copy { source: &'a [u8], target: &'a [u8], recursive: bool },
    Rename { source: &'a [u8], target: &'a [u8] },
    /// Note WIT `pair-req` convention (already fixed by `wit/sentropic-bash.wit` and `L7b`):
    /// `source` is the symlink target bytes stored in the link; `target` is the `link_path` created!
    Symlink { source: &'a [u8], target: &'a [u8] },
    /// `source` is `existing_path`; `target` is `new_path`.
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

/// Outcome of routing an operation on `Vfs` when a fiber can suspend for lazy files or host mounts.
pub enum VfsOutcome {
    Done(Result<Ok_, (Code, KBytes)>),
    /// `token` identifies the provider registration and the current destination entry (§5.4).
    NeedLazy { target_vfs: KRc<Vfs>, local_path: KBytes, token: KBytes },
    /// Path belongs to a `mount_host` mount (`mount_id`, mount-relative path(s)).
    HostMount { mount_id: u32, mount_point: KBytes },
    /// Cross-mount `Copy` or `Rename` involving at least one `mount_host`.
    CrossHost,
}
```

Required methods on `Vfs`:
- `pub fn create(max_bytes: u64, fs_limit: LimitId) -> MemResult<Vfs>` (assigns a unique monotonic `dev_id: u64` per `Vfs` starting at `1`, root `/` gets `ino = 1`, `next_ino = 2`).
- `pub fn used_bytes(&self) -> u64` (`self.budget.used()`).
- `pub fn retained_content_bytes(&self) -> u64` (exact sum of unique materialized `File` byte lengths in this `Vfs`).
- `pub fn op(&self, op: Op<'_>) -> Result<Ok_, Code>` and `pub fn op_detailed(&self, op: Op<'_>) -> Result<Ok_, (Code, KBytes)>` (for `GuestVfs::op`: when an unmaterialized `Lazy` entry is hit on `Stat`/`Lstat`/`ReadFile`/`ReadDirPlus`/`Walk`/`WriteFile(append or partial)`/`HardLink`, returns `Err((Code::Unsupported, lazy_token))` so `InMemoryFs` in JS knows the exact lazy path/origin to materialize and retry).
- `pub fn mount_vfs(&self, path: &[u8], source: KRc<Vfs>) -> Result<(), Code>`
- `pub fn mount_host(&self, path: &[u8], mount_id: u32) -> Result<(), Code>`
- `pub fn unmount(&self, path: &[u8]) -> Result<(), Code>`
- `pub fn take_dirty(&self) -> MemResult<KVec<ChangedEntry>>`
- `pub fn clear_dirty(&self)` (clears initial system layout dirt on a fresh volume, subject to §5.6 for an existing volume).
- `pub(crate) fn materialize_lazy(&self, token: &[u8], body: &mut KChunks) -> Result<(), Code>` (replaces an unmaterialized `Lazy` node matching the complete token at its destination with concrete `File` bytes drained/cloned from `body` onto `self.budget`, preserving the lazy stub's `mode`, `mtime_ms`, and `ino`, and recording the destination path as dirty; atomic on `Code::NoSpace`).

### 4.2 WIT adapter alignment (`kernel/src/glue/adapt.rs`)

- `to_op`: map all 21 `T::FsOp` variants to `Op<'_>` (no `Op::Other` catch-all).
- `fs_ok`: map `Ok_::Path(b)` -> `T::FsOk::Path(copy(&b)?)`, `Ok_::EntriesPlus(list)` -> `rt::prepare_lowering(&[(list.len(), 56, 8)])?` then `T::FsOk::EntriesPlus(...)`, and `Ok_::Info(s)` -> `T::Stat { kind: kind_out(s.kind), size: s.size, mode: s.mode, mtime_ms: s.mtime_ms, dev: s.dev, ino: s.ino }`.
- `GuestVfs::op` returns `Unsupported` with the entire §5.4 token in `fs-error.path` on a lazy hit. If token allocation fails, return `NoSpace`. Other errors retain their operation path.
- `GuestVfs::mount_vfs`: extract `let src = source.get::<VfsRes>().0.clone();` and call `self.0.mount_vfs(&path, src).map_err(|c| T::FsError { code: fs_code(c), path })`.
- `GuestVfs::take_dirty` returns `[]` for a successful empty drain. For a nonempty drain, retain all dirty entries until the path copies, the `Vec<T::ChangedFile>` and its lowering block (`[(list.len(), 12, 4)]`) are ready. On any allocation refusal, discard the partial result, retain the entire dirty set and return exactly `[{ path: [], removed: false }]` through the frozen export. Every real dirty path is absolute, including root (`[0x2f]`), so the zero-byte path is reserved. Use the existing diagnostic allocator reserve (`mem::reserve_scope`) for both the one-record vector and `rt::prepare_lowering(&[(1, 12, 4)])` on this failure path. The empty path needs no allocation. Normal post-return cleanup releases the lowering block for subsequent calls.

### 4.3 Resumable kernel command VFS helper (`kernel/src/cmd/mod.rs`)

Expose a reusable state machine in `kernel/src/cmd/mod.rs` (using `I_TRAVERSAL_ENTRIES = 19`, `I_TRAVERSAL_DEPTH = 20`, `I_TRAVERSAL_WORK = 21` from `kernel/src/limits.rs`):

```rust
pub enum VfsPoll<T> {
    Pending(CmdPoll),
    Ready(Result<T, Code>),
}

pub struct VfsAccess { /* private state on live/scratch budgets */ }

impl VfsAccess {
    pub fn stat(ctx: &CmdCtx<'_>, path: &[u8], follow: bool) -> MemResult<Self>;
    pub fn exists(ctx: &CmdCtx<'_>, path: &[u8]) -> MemResult<Self>;
    pub fn read_link(ctx: &CmdCtx<'_>, path: &[u8]) -> MemResult<Self>;
    pub fn real_path(ctx: &CmdCtx<'_>, path: &[u8]) -> MemResult<Self>;
    pub fn read_dir(ctx: &CmdCtx<'_>, path: &[u8], plus: bool) -> MemResult<Self>;
    pub fn walk(ctx: &CmdCtx<'_>, root: &[u8], max_depth: u32, max_entries: u32) -> MemResult<Self>;
    pub fn read_all(ctx: &CmdCtx<'_>, path: &[u8], max_bytes: u64) -> MemResult<Self>;
    pub fn write_all(
        ctx: &CmdCtx<'_>,
        path: &[u8],
        data: &[u8],
        append: bool,
        auto_parents: bool,
        mode: Option<u32>,
        mtime_ms: Option<i64>,
    ) -> MemResult<Self>;
    pub fn create_exclusive(ctx: &CmdCtx<'_>, path: &[u8], mode: u32, directory: bool) -> MemResult<Self>;
    pub fn mkdir(ctx: &CmdCtx<'_>, path: &[u8], recursive: bool, mode: Option<u32>) -> MemResult<Self>;
    pub fn remove(ctx: &CmdCtx<'_>, path: &[u8], recursive: bool, force: bool) -> MemResult<Self>;
    pub fn copy(ctx: &CmdCtx<'_>, source: &[u8], target: &[u8], recursive: bool) -> MemResult<Self>;
    pub fn rename(ctx: &CmdCtx<'_>, source: &[u8], target: &[u8]) -> MemResult<Self>;
    pub fn symlink(ctx: &CmdCtx<'_>, link_target: &[u8], link_path: &[u8]) -> MemResult<Self>;
    pub fn hard_link(ctx: &CmdCtx<'_>, existing_path: &[u8], new_path: &[u8]) -> MemResult<Self>;
    pub fn chmod(ctx: &CmdCtx<'_>, path: &[u8], mode: u32) -> MemResult<Self>;
    pub fn utimes(ctx: &CmdCtx<'_>, path: &[u8], atime_ms: i64, mtime_ms: i64) -> MemResult<Self>;

    pub fn poll(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        outcome: Option<Outcome<'_>>,
    ) -> Result<VfsPoll<VfsReply>, Fail>;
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
```

### 4.4 Public TypeScript declarations (`types/core.d.ts`) and JS exports

Add to `types/core.d.ts` (re-exported automatically by `types/index.d.ts` and `types/browser.d.ts`):

```ts
export type BufferEncoding = "utf8" | "utf-8" | "ascii" | "binary" | "base64" | "hex" | "latin1";

export interface InMemoryFsOptions {
  /** Aggregate materialized file bytes retained by this filesystem (default: 1073741824). */
  maxTotalBytes?: number;
}

export interface MountConfig {
  mountPoint: string;
  filesystem: IFileSystem;
}

export interface MountableFsOptions {
  base?: IFileSystem;
  mounts?: MountConfig[];
}

export declare class MountableFs implements IFileSystem {
  constructor(options?: MountableFsOptions);
  mount(mountPoint: string, filesystem: IFileSystem): void;
  unmount(mountPoint: string): void;
  getMounts(): ReadonlyArray<{ mountPoint: string; filesystem: IFileSystem }>;
  isMountPoint(path: string): boolean;
  mkdirSync(path: string, options?: { recursive?: boolean }): void;
  writeFileSync(path: string, content: FileContent): void;
  readFile(path: string, options?: ReadOptions): Promise<string>;
  readFileBytes(path: string): Promise<ByteString>;
  readFileBuffer(path: string): Promise<Uint8Array>;
  writeFile(path: string, content: FileContent, options?: WriteOptions): Promise<void>;
  appendFile(path: string, content: FileContent, options?: WriteOptions): Promise<void>;
  exists(path: string): Promise<boolean>;
  stat(path: string): Promise<FsStat>;
  lstat(path: string): Promise<FsStat>;
  mkdir(path: string, options?: { recursive?: boolean }): Promise<void>;
  createExclusive(path: string, options: { mode: number; directory?: boolean }): Promise<void>;
  readdir(path: string): Promise<string[]>;
  readdirWithFileTypes(path: string): Promise<DirentEntry[]>;
  rm(path: string, options?: { recursive?: boolean; force?: boolean }): Promise<void>;
  cp(source: string, destination: string, options?: { recursive?: boolean }): Promise<void>;
  mv(source: string, destination: string): Promise<void>;
  resolvePath(base: string, path: string): string;
  getAllPaths(): string[];
  chmod(path: string, mode: number): Promise<void>;
  symlink(target: string, linkPath: string): Promise<void>;
  link(existingPath: string, newPath: string): Promise<void>;
  readlink(path: string): Promise<string>;
  realpath(path: string): Promise<string>;
  utimes(path: string, atime: Date, mtime: Date): Promise<void>;
}
```

Update existing declarations in `types/core.d.ts`:
- `InMemoryFs.constructor(initialFiles?: InitialFiles, options?: InMemoryFsOptions);`
- `BashOptions`: add `journal?: boolean;`
- `Bash`: add `compact(): Promise<void>;`
- Update `NotSupportedError` JSDoc (lazy files are now supported; only `transform()` and `registerTransformPlugin()` throw `NotSupportedError`).

Update `host/index.js` and `host/browser.js` to export `MountableFs` alongside `Bash` and `InMemoryFs` (via `createFacade`).

---

## 5. Complete behavioural specification

### 5.1 Path validation, normalization, and symlink resolution

**Model B (path/object, mount-local)** — owner decision 2026-12-03 (AskUserQuestion), designers converged. Each mount has its own root. A hard link takes a copy-on-write snapshot (§5.2). A symlink directs reads, writes, appends, `chmod`, and `utimes` to its target within the owning mount. Entry operations such as `lstat`, `readlink`, `rm`, and `link` resolve only the parent.

| # | Difference from just-bash 3.6.0 | Source of the decision |
|---|---|---|
| V15 | Model B follows writes, appends, `chmod` and `utimes` to the target and preserves the link. In 3.6.0 `InMemoryFs`, writes/appends replace the link, `chmod` changes its mode, and `utimes` already follows (strict cases 015 and 026). In 3.6.0 `OverlayFs`, writes/appends replace the link. `chmod`/`utimes` change an overlay-created link in place or shadow a host-backed link with a regular file, leaving the target metadata unchanged. Model B copies and moves a symlink entry even when it dangles. The 3.6.0 `MountableFs` facade fails its source check with `ENOENT` in that case (§8.4). | owner-approved divergence, 2026-12-03 |

During L7a implementation, Room 1 registers this row in `DIVERGENCES.md` and `"V15": "owner-approved divergence"` in `test/parity/exclusions.json` for the §7 cases. L4 assigns V11–V14.

1. **NUL byte handling:**
   - `exists(path)`: if `path` contains `\0` (`0x00`), returns `false` without throwing.
   - Every other operation: if `path` (or the second path in `cp`/`mv`/`link`, or `linkPath` in `symlink`) contains `\0`, fails immediately with `Code::NotFound` (`ENOENT`). In `InMemoryFs` and `MountableFs`, throw an `Error` with `e.code = "ENOENT"` and message `"ENOENT: path contains null byte, <syscall> '<path>'"`.
2. **Lexical normalization (`norm`):**
   - Relative paths passed to `IFileSystem` methods resolve against `"/"` (`resolvePath("/", path)`).
   - Collapse empty segments (`//`) and `"."`, pop the last segment on `".."` (clamped at `"/"`), strip trailing slashes except on `"/"`.
3. **Symlink representation:**
   - Default symlink mode is `0o777`; `lstat(link).size` is the byte length of the stored `target` string; `lstat(link).isSymbolicLink === true`, `isFile === false`, `isDirectory === false`. `InMemoryFs.lstat(link)` omits `identity`. `stat(link)` returns the resolved target's `identity`.
   - Resolve absolute symlink targets from the owning mount's root and relative targets from the link's parent in that mount. Clamp `..` at that root on every hop. `readlink` returns the stored target verbatim.
4. **Symlink chain resolution (`MAX_SYMLINK_DEPTH = 40`):**
   - Maintain a hop counter `hops = 0` (and active visited symlink path set for fast cycle detection). Walk normalized path components left-to-right:
     - **Full resolution (`resolve_all`):** resolves every symlink encountered on intermediate components **and** on the final component. If `hops >= 40` or a symlink path re-appears in the current chain, fail with `Code::LinkLoop` (`ELOOP: too many symbolic links encountered, <syscall> '<path>'`).
     - **Parent-only resolution (`resolve_parent`):** for `"/a/b/leaf"`, runs `resolve_all("/a/b")` and appends `"/leaf"` without dereferencing `"leaf"`. For `"/"`, returns `"/"`.
5. **Per-operation symlink & parent-directory matrix:**

| Operation | Symlink policy | Missing parent directory policy | Leaf collision / special rules |
| --- | --- | --- | --- |
| `stat` | `resolve_all` | `ENOENT` | `isSymbolicLink` is always `false`; materializes `Lazy` target. |
| `lstat` | `resolve_parent` | `ENOENT` | If leaf is `Symlink`, returns symlink stat without following or materializing target; if leaf is `Lazy`, materializes `Lazy`. |
| `exists` | `resolve_all` | returns `false` | Returns `false` on `\0`, dangling symlink, or `LinkLoop`; does **not** materialize `Lazy`. |
| `readlink` | `resolve_parent` | `ENOENT` | Missing -> `ENOENT`; non-symlink (`File`, `Dir`, `Lazy`) -> `EINVAL` (`Code::Invalid`). |
| `realpath` | `resolve_all` | `ENOENT` | Missing target -> `ENOENT`; cycle/depth -> `ELOOP`; returns canonical path starting with `'/'` (does not materialize `Lazy`). |
| `readdir` | `InMemoryFs` looks up the normalized directory path before following a leaf link. Case 006 returns `ENOENT` for a missing literal directory beneath a parent alias | `ENOENT` | Non-directory -> `ENOTDIR`; returns child names sorted in ascending byte/UTF-16 code-unit order (`a < b`); does not materialize `Lazy` children. |
| `readdirWithFileTypes` / `read-dir-plus` | Public `InMemoryFs.readdirWithFileTypes` uses the same lookup as `readdir`. Kernel `read-dir-plus` resolves the directory. Both report child entries as stored | `ENOENT` | Child symlinks report `isSymbolicLink: true, isFile: false, isDirectory: false`; `readdirWithFileTypes` (`read-dir`) does not materialize `Lazy`; `read-dir-plus` / `walk` materialize `Lazy` children so `size` is exact. |
| `readFile*` / `read-file` | `resolve_all` | `ENOENT` | Directory -> `EISDIR`; materializes `Lazy` on first read. |
| `writeFile*` / `appendFile` (JS `InMemoryFs`) | `resolve_all` (V15) | Auto-creates missing parents (`0o755`) at the resolved path, including for a dangling leaf | Directory -> `EISDIR`; writing (`truncate: true`) to a `Lazy` path replaces it **without** calling the lazy provider; `appendFile` on `Lazy` materializes first, then appends. |
| `Op::WriteFile` (raw kernel op / shell `>` `>>`) | `resolve_all` (V15) | A dangling leaf creates its resolved target. Requires existing resolved `Dir` parent (`ENOENT` if missing, `ENOTDIR` if non-dir) | Preserves `L2`/`L3` shell redirection behaviour (`echo x > /missing/f` fails with `No such file or directory`). |
| `writeFileLazy` / `write-lazy` | `resolve_all` (V15) | `InMemoryFs` auto-creates resolved parents (`0o755`); raw `Op::WriteLazy` requires an existing resolved `Dir` parent | Installs the provider at the resolved target and preserves the symlink. Directory -> `EISDIR`. Replaces an existing `File` or `Lazy` target without calling the old provider. |
| `createExclusive` | `resolve_parent` (**never** leaf) | Requires existing `Dir` parent (`ENOENT` if missing, `ENOTDIR` if non-dir) | Any entry at leaf (including dangling `Symlink` or mount point) -> `EEXIST`; applies `options.mode` at creation (`directory: true` -> `Dir`, else empty `File`). |
| `mkdir` | `resolve_parent` (**never** leaf) | `recursive: true` creates missing parents (`mode ?? 0o755`); `recursive: false` -> `ENOENT` | Existing `Dir` with `recursive: true` -> `Ok`; existing `Dir` with `recursive: false`, or existing `File`/`Symlink`/`Lazy` -> `EEXIST`. |
| `rm` / `remove` | `resolve_parent` (**never** leaf) | `force: true` -> `Ok`, else `ENOENT` | Removing a `Symlink` removes only the link, never its target; non-empty `Dir` without `recursive` -> `ENOTEMPTY`; `"/"` -> `EACCES`/`Permission`; mount point or ancestor of mount point -> `EBUSY`. |
| `cp` / `copy` | `resolve_parent` on `src` and `dest` | **Auto-creates** missing parents of `dest` (`0o755`) | `File`: deep-copies content (charges quota) + preserves `mode`/`mtime`; `Lazy`: copies lazy entry **without** calling provider; `Symlink`: copies symlink (`target` string, mode `0o777`) without dereferencing; `Dir`: without `recursive` -> `EISDIR`, `dest` equal to or inside `src` -> `EINVAL` (`cannot copy '<src>' into itself, '<dest>'`). |
| `mv` / `rename` | `resolve_parent` on `src` and `dest` | **Auto-creates** missing parents of `dest` (`0o755`) | Same normalized path -> no-op if `src` exists (`ENOENT` if missing); `Dir` into itself/descendant -> `EINVAL` (`cannot move '<src>' into itself, '<dest>'`); rebinds `KRc` content and `ino` in O(1) per file with zero temporary byte quota overhead; does not materialize `Lazy`. |
| `symlink` | `resolve_parent` on `linkPath` | **Auto-creates** missing parents of `linkPath` (`0o755`) | Existing entry at `linkPath` -> `EEXIST`; stores `target` string verbatim (`mode = 0o777`). |
| `link` / `hard-link` | `resolve_parent` on `existingPath` and `newPath` | **Auto-creates** missing parents of `newPath` (`0o755`) | Missing `existingPath` -> `ENOENT`; `existingPath` is `Dir` or `Symlink` -> `Code::Permission` (**mapped in `InMemoryFs.link` to `EPERM: operation not permitted, link '<existingPath>'` with `e.code = "EPERM"`**); existing `newPath` -> `EEXIST`; cross-mount -> `EXDEV`; materializes `Lazy` `existingPath` first, then shares `KRc` body and `ino`. |
| `chmod` | `resolve_all` (V15) | `ENOENT` | Missing -> `ENOENT`; updates `mode` (`u32`). |
| `utimes` | `resolve_all` (strict for `InMemoryFs`, V15 for `OverlayFs` links) | `ENOENT` | Missing -> `ENOENT`; ignores `atime`, updates `mtime`. |

**Existing destinations for `cp(src, dest)` and `mv(src, dest)`.** After the guards above, inspect the stored leaf at each path. Apply the L7a column on the same volume and across mounts, before replacing the destination, writing children or removing the source. Directory copies below use `{ recursive: true }`. The reference column records both operations on fresh just-bash 3.6.0 in-memory volumes, directly and through `MountableFs`.

| Stored source | Stored destination | L7a result for copy and move | just-bash 3.6.0 observation |
| --- | --- | --- | --- |
| File or lazy file | Directory | `EISDIR` | Both succeed and replace the directory entry with the file. |
| Symlink | Directory | `EISDIR` | Direct operations succeed. With a live source link, the router succeeds on one mount and returns `EEXIST` across mounts. With a dangling source link, the router returns `ENOENT` on either route (§5.1 V15). |
| Directory | File or lazy file | `ENOTDIR` | Both return `EEXIST`. |
| Directory | Symlink, including a link to a directory | Strict parity. Both operations succeed, preserve the link and store children under the literal destination path. Copy keeps the source tree and move removes it. | With `src/child` and `dest -> /target`, `getAllPaths()` lists `dest/child` for directory, file and missing targets. A directory target gains no child, a file target retains its bytes, and a missing target stays absent. |
| Directory | Nonempty directory | `ENOTEMPTY` | Both merge the trees when the child names are distinct. |
| Directory | Empty directory | Success | Both succeed and populate the destination. |

### 5.2 Content sharing, hard links, `FsStat.identity`, and `maxTotalBytes`

1. **Refcounted file bodies & copy-on-write:** A hard link shares content until the first successful write to either path. The written path then has its own content and identity, and its sibling retains the snapshot. This matches `just-bash@3.6.0` and the observable file contents on host-directory and S3-like mounts.
   - Each concrete regular file entry in `Vfs` holds `(body: KRc<RefCell<KChunks>>, ino: u64, mode: u32, mtime_ms: i64)`.
   - `HardLink` clones the `KRc` pointer and copies `ino`, `mode`, and `mtime_ms` to `new_path`:
     - Both paths report identical `dev`, `ino`, and `identity` (`"memfs:<dev>:<ino>"` in `InMemoryFs`).
     - Retained content bytes (`retained_content_bytes()`) and `Vfs.budget` count the shared `KChunks` **once**.
     - Removing one link drops its `KRc` handle; the bytes remain retained until the final link is removed or overwritten.
   - **Overwrite and append semantics on hard-linked files (3.6.0 parity):**
     - When `WriteFile` has `truncate: true` and `offset == Some(0)` (a fresh `writeFile` / `writeFileSync`), if `KRc::strong_count(&body) > 1`, allocate a fresh `KRc<RefCell<KChunks>>` and a fresh `ino` for `path` (leaving sibling hard links untouched with their original content and `ino`). When `KRc::strong_count(&body) == 1`, reuse the existing `KChunks` allocation (releasing old bytes after reserving or checking quota; note that replacing the sole reference to an old body credits its byte length toward `maxTotalBytes` before checking the new size, while preserving atomicity if allocation fails!).
     - Subsequent non-truncating chunks of a multi-chunk write (`offset == Some(pos)` with `pos > 0` and `strong_count == 1`) append in-place into that unique `KChunks` in O(chunk) time.
     - When `WriteFile` appends (`offset: None, truncate: false`) or patches (`offset: Some(pos), truncate: false`) an entry with `KRc::strong_count(&body) > 1`, clone the existing `KChunks` into a fresh `KRc` with a fresh `ino` and append there (copy-on-write), leaving sibling hard links with their pre-append bytes. When `strong_count == 1`, append in-place in O(delta) time.
2. **`InMemoryFsOptions.maxTotalBytes`:**
   - `new InMemoryFs(initialFiles, options)`:
     - Distinguish internal facade construction via `[INTERNAL]` symbol (`host/core/instance.js`) from public `options`.
     - When `options` is supplied publicly: if not a plain object, throw `TypeError("InMemoryFs options must be an object")`. If `options.maxTotalBytes !== undefined`, validate `typeof options.maxTotalBytes === "number" && Number.isSafeInteger(options.maxTotalBytes) && options.maxTotalBytes >= 0`; otherwise throw `new Error("InMemoryFs: invalid maxTotalBytes")`.
     - Default public `maxTotalBytes` when omitted is `1024 * 1024 * 1024` (`1 GiB`). Standalone `new InMemoryFs` uses `PROFILES.normal.ceiling` on its `Holder` so 1 GiB fits, while internal `new Bash()` without `options.fs` continues to pass `[INTERNAL]` with `limits.maxFileSystemBytes` (`128 MiB` on `contain`) and `deferVfs: restorable` so default `new Bash()` performance and RSS are unchanged.
     - Enforce `retained_content_bytes <= maxTotalBytes` to the exact byte: when a write, append, copy, or lazy materialization would push `retained_content_bytes` above `maxTotalBytes` (after crediting `old_len` if overwriting a path whose `KRc::strong_count == 1`), leave the filesystem unchanged and throw an `Error` starting with `"ENOSPC: "` and `e.code = "ENOSPC"`. Size the underlying `Vfs` heap `Budget` on standalone `InMemoryFs` to `Math.min(ceiling - headroom, Math.max(maxTotalBytes + (1 << 20), 1 << 20))` while passing `max_total_bytes` to `Vfs` (or enforcing `max_content_bytes` inside `Vfs`) so small caps such as `{ maxTotalBytes: 10 }` are not consumed by `KMap` bucket metadata.

### 5.3 Encodings in `InMemoryFs` (`host/core/bytes.js` & `host/core/fs.js`)

Normalize encoding option `opts` (`typeof opts === "string" ? opts : opts?.encoding`): `null` or `undefined` -> `"utf8"`; lowercase string:
- `"utf8"` | `"utf-8"` | `"ascii"`: write with `utf8(str)`; read with `decodeUtf8(bytes)`.
- `"latin1"` | `"binary"`: write with `unsafeBytesFromLatin1(str)`; read with `latin1FromBytes(bytes)` (chunked at `8_192` bytes, never spreading `> 8_192` args into `String.fromCharCode`).
- `"base64"`:
  - Write (`decodeBase64(str)`): browser-safe pure-JS decoder (strip ASCII whitespace, decode standard base64 alphabet `A-Z a-z 0-9 + /` with `=` padding into `Uint8Array`; zero `Buffer` dependency).
  - Read (`encodeBase64(bytes)`): browser-safe pure-JS encoder (convert in `8_192`-byte chunks via `btoa` or lookup table; zero `Buffer` dependency, safe on `>= 1 MiB` buffers).
- `"hex"`:
  - Write (`decodeHex(str)`): `len = Math.floor(str.length / 2)` bytes; for `i = 0; i < len; i++`, byte `i` is parsed from the two hex chars at `2 * i` (matching `parseInt(pair, 16) & 0xff`).
  - Read (`encodeHex(bytes)`): 2-character lowercase hex (`00`–`ff`) per byte.
- Any unknown encoding string throws `TypeError(\`Unknown encoding: \${enc}\`)`.

### 5.4 Lazy files (JS `InMemoryFs` + Kernel `HostReq::LazyFile`)

1. **Registration:**
   - `new InMemoryFs({ "/a.txt": () => "computed", "/b.bin": async () => new Uint8Array([1, 2]) })` and `fs.writeFileLazy(path, provider, { mode?, mtime? })`:
     - Validate `typeof provider === "function"` (else throw `TypeError("a lazy file needs a function")`).
     - Resolve the target (§5.1), ensure parents and register with `write-lazy` using the requested mode (default `0o644`) and mtime (epoch for initial files, current time for direct calls). On success the kernel returns `fs-ok.path` with an opaque token. Bind the function to the token's provider ID in the owning Holder's registry before releasing the volume.
     - Within a Holder, encode the token as five UTF-8 fields joined by NUL: origin volume's decimal `dev_id`, a never-reused per-origin registration number, destination volume's decimal `dev_id`, destination entry's decimal `ino`, and normalized local path. Use the responding Holder as the outer namespace, including for `serveKernelVolume`. The first two fields form the immutable `origin` identifying the function for its entire lifetime.
2. **Overwrite / delete / copy / move before materialization:**
   - Replacing or deleting a stub releases its reference without invoking the provider. An in-kernel copy retains the identical provider ID with a fresh destination entry identity. A rename carries the ID to the moved entry, including across same-Holder mounts. Keep the registration until the last stub, in-flight request and journal checkpoint release it, even after unmount or reuse of the original path.
3. **Materialization from JS (`readFile*`, `stat`, `lstat` on non-symlink leaf, `appendFile`, `link`):**
   - Decode the same token from `Unsupported` or `HostReq::LazyFile`. Select the function by origin ID and coalesce concurrent reads of the same destination token. Each copied stub materializes independently. UTF-8 encode strings, accept `Uint8Array`, otherwise throw `TypeError("lazy file provider must return a string or Uint8Array")`.
   - Before committing bytes, revalidate the entire token against the live destination. On replacement or move, discard stale bytes and retry lookup. Publish in chunks <= 1 MiB as one atomic replacement preserving mode, mtime and ino. On failure clear the in-flight promise and retain the stub and provider for retry, including on `ENOSPC`.
4. **Materialization from a running kernel `Fiber` (`HostReq::LazyFile`):**
   - When `Fiber` / `VfsAccess` hits `VfsOutcome::NeedLazy { target_vfs, local_path, token }`:
     - Clear `self.body` (`KChunks`), park the fiber state with `(target_vfs, token)`, and emit `Step::Host { epoch, req: HostReq::LazyFile(token) }`.
     - In `driver.js` `serve()`: add `case "lazy-file": { const { ext } = yield { promise: loadExt() }; return yield* ext.serveLazyFile(x, pc.epoch, req.val); }`.
     - Note: in `execSync`, `runSync` sees `{ promise }` and throws `AsyncCapabilityError` cleanly without poisoning the kernel (`EVOL` D6.2). Once a lazy file has been materialized, subsequent `execSync` reads see a concrete `File` and succeed synchronously!
     - `serveLazyFile(x, epoch, tokenBytes)` uses the §5.4.3 registry lookup inside `serveExtension`, observes cancellation/deadlines and streams `body` via `pushCallData` in chunks <= 1 MiB. Return `completed`, `limit-exceeded` or `failed` as appropriate. Release the stub reference only after a successful kernel commit.
     - On `Outcome::Completed` in `Fiber`: call `target_vfs.materialize_lazy(&token, &mut self.body)`: on `Ok(())`, resume the parked VFS operation; on `Err(Code::NoSpace)`, surface `Code::NoSpace` (`ENOSPC`) to the calling command/redirection!

### 5.5 `MountableFs` and intra-kernel / host mounts

1. **Standalone `MountableFs` (`host/core/mountable-fs.js` + `host/core/vfs-ext.js`):**
   - `new MountableFs(options)`: `base` defaults to `new InMemoryFs()`; iterates `options?.mounts` calling `this.mount(m.mountPoint, m.filesystem)`.
   - `mount(mountPoint, filesystem)` validation (exact error substrings required):
     - Reject any `"."` or `".."` segment in raw `mountPoint.split("/")` before normalization: `throw new Error(\`Invalid mount point '\${mountPoint}': contains '.' or '..' segments\`)`.
     - Normalize `const norm = resolvePath("/", mountPoint)`.
     - If `norm === "/"`: `throw new Error("Cannot mount at root '/'")`.
     - For each `existing` in `mounts.keys()`:
       - If `existing === norm`: allowed (replaces mount at `norm`).
       - If `norm.startsWith(existing + "/")`: `throw new Error(\`Cannot mount at '\${norm}': inside existing mount '\${existing}'\`)`.
       - If `existing.startsWith(norm + "/")`: `throw new Error(\`Cannot mount at '\${norm}': would contain existing mount '\${existing}'\`)`.
   - `unmount(mountPoint)`: `const norm = resolvePath("/", mountPoint)`; if `!mounts.has(norm)` `throw new Error(\`No filesystem mounted at '\${mountPoint}'\`)`; delete `norm`.
   - `getMounts()`: returns `Array.from(mounts, ([mountPoint, filesystem]) => ({ mountPoint, filesystem }))`.
   - `isMountPoint(path)`: returns `mounts.has(resolvePath("/", path))`.
   - Routing (`routePath(path)`): validate no `\0` byte; `norm = resolvePath("/", path)`; if `norm === mp` -> `{ fs, relativePath: "/" }`; if `norm.startsWith(mp + "/")` -> `{ fs, relativePath: norm.slice(mp.length) }`; else `{ fs: baseFs, relativePath: norm }`.
   - Route the caller's path once. For both `mount_vfs` and `mount_host`, the selected filesystem resolves every symlink hop locally (§5.1). For example, with `/work` and `/data` mounted separately and `/data/f` present only in the latter, a link `/work/s -> /data/f` gives `readlink("/work/s") === "/data/f"`, while `readFile`, `stat`, and `realpath` on `/work/s` fail with `ENOENT`. This matches `just-bash@3.6.0` and applies in both `shared` and `separate` isolation.
   - Virtual parent directories (`getChildMountPoints(dirPath)` returns immediate child segment names of any `mountPoint` strictly beneath `norm`):
     - `exists`: `true` if `mounts.has(norm)` or `getChildMountPoints(norm).length > 0`, else delegate.
     - `stat` / `lstat`: if `mounts.has(norm)`, call `mountedFs.stat("/")` / `lstat("/")` (fallback synthetic `{ isFile: false, isDirectory: true, isSymbolicLink: false, mode: 0o755, size: 0, mtime: new Date(0) }`); if `getChildMountPoints(norm).length > 0`, try `baseFs.stat(norm)` / `lstat(norm)` and fallback to synthetic dir stat on `ENOENT`.
     - `readdir` / `readdirWithFileTypes`: fetch owning FS entries (catching `ENOENT` if `mounts.has(norm)` or `getChildMountPoints(norm).length > 0`), merge immediate child mount names (as `{ name, isFile: false, isDirectory: true, isSymbolicLink: false }`), sort ascending (`a < b ? -1 : a > b ? 1 : 0`).
     - `mkdir(path, opts)`: on mount point -> return if `opts?.recursive`, else throw `EEXIST: directory already exists, mkdir '<path>'`; on virtual parent with `opts?.recursive` -> return; else delegate.
     - `createExclusive(path, opts)`: on mount point -> throw `EEXIST: file already exists, <mkdir|open> '<path>'`; if `!fs.createExclusive` -> throw `ENOSYS` (`fsError("unsupported", syscall, path)`); if parent is a virtual mount parent missing in `fs`, call `await fs.mkdir(parent, { recursive: true })` first; delegate `fs.createExclusive(relativePath, opts)`.
     - `rm(path, opts)`: if `mounts.has(norm)` -> throw `EBUSY: mount point, cannot remove '<path>'` (`e.code = "EBUSY"`); if `getChildMountPoints(norm).length > 0` -> throw `EBUSY: contains mount points, cannot remove '<path>'` (`e.code = "EBUSY"`).
     - For both `cp(src, dest, opts)` and `mv(src, dest)`, use `lstat(src)` semantics for the source type check. Resolve the parent and inspect the stored leaf. Within a kernel volume, inspect the entry kind directly so a same-volume lazy copy or rename preserves its stub (§5.4). Apply the self/descendant guard only to directories, raising `EINVAL: cannot copy '<src>' into itself, '<dest>'` or the corresponding `cannot move` error.
     - `cp` delegates to `fs.cp` on the same filesystem. Across mounts, resolve the destination parent in its owning filesystem and inspect the leaf with `lstat` semantics. Apply the §5.1 destination matrix. When a directory lands on a symlink, keep the link and place copied entries under its literal path in the destination volume. Only a non-directory source can replace an existing destination symlink, live or dangling. For a regular source, install a regular file with the source bytes and mode. For example, create a fresh sibling in the destination directory, write its bytes and mode, then use the destination filesystem's parent-only rename to replace the link. Clean up the sibling on failure. All writes and metadata changes apply to the new file, preserving the former target. For a symlink source, install a link with the verbatim `readlink(src)` target. A directory requires `opts?.recursive` (otherwise `EISDIR`) and recurses over `readdir`, applying the same destination-entry rule at each level.
     - `mv` raises `EBUSY: mount point, cannot move '<src>'` for a mount point. Delegate to `fs.mv` on the same filesystem. Across mounts, finish the copy, including destination-entry replacement and mode preservation, before removing the source. A failed copy leaves the source in place.
     - `chmod(path, mode)`: if `mounts.has(norm)` -> `mountedFs.chmod("/", mode)`, else delegate.
     - `link(existingPath, newPath)`: if different `fs` -> throw `EXDEV: cross-device link not permitted, link '<existingPath>' -> '<newPath>'` (`e.code = "EXDEV"`), else delegate.
     - `realpath(path)`: if `mounts.has(norm)` -> `norm`; inside mount `mp` -> `const r = await fs.realpath(rel); return r === "/" ? mp : mp + r`; else `baseFs.realpath(norm)`.
     - `getAllPaths()`: union of `baseFs.getAllPaths()`, all ancestor prefixes of every `mountPoint` (e.g. `"/mnt"`, `"/mnt/data"`), and `p === "/" ? mp : mp + p` for every `p` of every mounted FS, sorted ascending.
     - `mkdirSync` / `writeFileSync`: route to owning `fs`; if `typeof fs.mkdirSync !== "function"` / `typeof fs.writeFileSync !== "function"`, throw `ENOSYS: function not implemented, <mkdir|write> '<path>'` (`e.code = "ENOSYS"`).
2. **`new Bash({ fs: mountableFs })` (`EVOL` D5 & L7c D27):**
   - Expose a module-private state helper `mountableState(fs)` (`WeakMap`, like `fsState` in `host/core/fs.js`) so lookalikes cannot forge `MountableFs` branding.
   - When `v.fs` is a branded `MountableFs`:
     - **`isolation: "shared"`:** requires `mountableState(v.fs).base` to be a branded `InMemoryFs` (otherwise throw `TypeError('isolation "shared" needs a kernel-backed InMemoryFs base')`). `Bash` joins `base`'s `Holder`. Before each `exec` / `execSync` (synced whenever `mountableFs`'s mount generation counter changes):
       - Sub-mounts whose `filesystem` is a branded `InMemoryFs` on the **same** `Holder` attach via `vfs.mountVfs(utf8(mp), subVfs)` (**zero host crossings** during execution!).
       - Sub-mounts whose `filesystem` is a branded `InMemoryFs` on a **different** `Holder` attach via `vfs.mountHost(utf8(mp), id)` with `markKernelVolume(subFs)` in `B.mounts` (served synchronously via `serveKernelVolume`, so `execSync` works when no host adapter is mounted!).
       - Sub-mounts whose `filesystem` is a host adapter (`OverlayFs`, `ReadWriteFs`, or custom `IFileSystem`) attach via `vfs.mountHost(utf8(mp), id)` in `B.mounts` with `G_HOST_FS` granted (`execSync` rejects with `AsyncCapabilityError` when any async host mount is present).
     - **`isolation: "separate"` (default):** if `base` and all current mounts are branded `InMemoryFs` instances, `Bash` uses its own execution `Holder`, mounts `base` at `"/"` (mount id `1`, `markKernelVolume(base)`) and each sub-mount at `mp` (`markKernelVolume(subFs)`), syncing any dynamic `mount`/`unmount` changes before each `exec`/`execSync` — giving cross-store trap isolation (`D27`) **and** synchronous `serveKernelVolume` execution! If `base` or any sub-mount is a non-`InMemoryFs` host adapter, `mountableFs` is served through `B.userFs` (`mountHost("/", 1)` -> `serveFsBatch`), supporting arbitrary nested or custom `IFileSystem` implementations seamlessly.

### 5.6 Dirty tracking (`vfs.takeDirty`), `BashOptions.journal`, and `bash.compact()`

1. **Kernel `take_dirty`:**
   - `Inner` maintains `dirty: KMap<KBytes, bool>` on `self.scratch` mapping normalized path -> `removed` (`true` when removed, `false` when created or modified).
   - Every mutating operation (`WriteFile`, `WriteLazy`, `materialize_lazy`, `CreateExclusive`, `Mkdir`, `Remove`, `Copy`, `Rename`, `Symlink`, `HardLink`, `Chmod`, `Utimes`) updates `dirty`:
     - Creating/modifying `p` inserts `(p, false)`. For writes, appends, `chmod`, and `utimes` through a symlink, `p` is the resolved target. A copy-on-write split marks only the written path.
     - Removing `p` (and every descendant removed by recursive `Remove`) inserts `(p, true)`.
     - Renaming `src -> dst` (and descendants on directory rename) inserts `(old, true)` and `(new, false)`.
   - Clear initial layout dirt on a fresh volume after seeding. When `Shell::create` or `seedVolumeLayout` seeds an existing volume, preserve pending changes. On a journaled volume, publish the post-layout changes through its checkpoint before consuming them.
2. **`BashOptions.journal`:**
   - Add `"journal"` to `OPTION_NAMES` in `host/core/facade.js` (validate `typeof v.journal === "boolean"` when `v.journal !== undefined`, else `TypeError("journal must be a boolean")`) and to `PREDICATE_OPTIONS` in `host/core/snapshot.js` (so default `new Bash()` with `journal === undefined` remains snapshot-restorable, while `{ journal: true }` takes the ordinary path and initializes the host journal).
   - Keep one host checkpoint per journaled kernel volume, keyed by the volume's stable JS identity across Holder replacement. The first attachment snapshots the post-layout tree into a map from local path to `{ kind, data?, ino?, target?, lazyLoad?, mode, mtimeMs }`. Every shell and mount alias using that volume shares the same map. Each journaled shell separately checkpoints its own `cwd`, `env` and `exported` flags and retains references to its volume checkpoints.
   - Under the volume lock, flush staged writes and call `takeDirty()`. Check for the exact §4.2 singleton refusal record before decoding paths or reading descriptors. On refusal, preserve the published map and surface an `Error` with `code === "ENOSPC"` (`exec` rejects, `execSync` throws). The instance remains usable and the next checkpoint retries the kernel drain. On success, atomically publish final descriptors or deletions to the shared checkpoint, copying file bytes out of Wasm memory. Keep successfully drained paths pending on the host until publication succeeds, including on a descriptor-read failure. Route every destructive drain of a journaled volume through this publication, including construction, compaction and drains initiated by another shell. An empty drain preserves the published map.
   - Before starting the fiber or fast path in every journaled `exec` and `execSync`, complete this checkpoint for each attached journaled volume and capture the calling shell's state. Abort entry on failure and retain the changes for retry. Also checkpoint after each non-fatal return and before a healthy journal read.
3. **`bash.compact(): Promise<void>`:**
   - Implemented in `host/core/vfs-ext.js` (loaded via `import("./ext.js")`).
   - **Healthy instance (`!poisoned`):**
     - If no `Instance` has been materialized yet (`B.holder.instance === null` and `!B.volumeHolder?.instance`), resolve `undefined` immediately.
     - Otherwise, extract live `cwd`, `env` (with `exported` flags), and VFS tree(s) owned by `B` (preserving `mode`, `mtimeMs`, symlinks, unmaterialized lazy providers without invoking them, and hard-link groups sharing equal `ino`). Publish pending volume changes before replacing a Holder. Replay the live state into the fresh Holder, VFS and shell, rebind the shell and mount handles and update the shared volume binding for all attached shells. Consume replay dirt via §5.6.2 and release the old instance so linear memory shrinks to the live working set.
   - **Poisoned instance (`B.holder.instance?.poisoned === true`):**
     - If `!B.journal`: reject with `new KernelPoisonedError()`.
     - If `B.journal === true`, make zero export calls on the poisoned `Instance` (S12). Restore each poisoned volume once under its lock from its shared host checkpoint and rebind its stable volume handle. Reuse a healthy separate volume or an already restored shared volume. Rebuild the calling shell on a healthy Holder using that shell's checkpoint and registered commands, and rebind its shell and mount handles. Recovery by another journaled shell uses the same restored volume and that shell's own environment and working directory.

---

## 6. Test command `__vfs` and parity adapter

### 6.1 Test-only command `__vfs` (`kernel/src/fiber/testcmd.rs`, `#[cfg(feature = "test-commands")]`)

Add `b"__vfs"` (`C_VFS`) exercising `VfsAccess` from inside a kernel fiber across local `Vfs`, `mount_vfs`, `mount_host`, and `LazyFile`:
- `__vfs stat <path>` / `__vfs lstat <path>` -> prints `<kind> <octal_mode> <size> <ino>\n` (`kind` in `file|dir|symlink`).
- `__vfs exists <path>` -> prints `1\n` or `0\n`.
- `__vfs readlink <path>` / `__vfs realpath <path>` -> prints `<path>\n`.
- `__vfs readdir <path>` / `__vfs readdir-plus <path>` -> prints one `<kind> <name>\n` (or `<kind> <size> <path>\n`) per entry.
- `__vfs read <path>` -> writes full file bytes via `VfsAccess::read_all` to stdout.
- `__vfs write <path> <data>` / `__vfs append <path> <data>` -> writes via `VfsAccess::write_all` (`auto_parents = true`).
- `__vfs excl <file|dir> <octal_mode> <path>` -> calls `VfsAccess::create_exclusive`.
- `__vfs mkdir [-p] <octal_mode> <path>` -> calls `VfsAccess::mkdir`.
- `__vfs rm [-rf] <path>` -> calls `VfsAccess::remove`.
- `__vfs cp [-r] <src> <dst>` / `__vfs mv <src> <dst>` -> calls `VfsAccess::copy` / `VfsAccess::rename`.
- `__vfs ln -s <target> <link>` / `__vfs ln <existing> <new>` -> calls `VfsAccess::symlink` / `VfsAccess::hard_link`.
- `__vfs chmod <octal_mode> <path>` / `__vfs utimes <mtime_ms> <path>` -> calls `VfsAccess::chmod` / `VfsAccess::utimes`.
- On any `Err(code)`, prints `err:<code.name()>\n` to stderr and exits `1`.

### 6.2 Declarative VFS parity adapter (`harness/parity/l7a-adapter.mjs`)

Room-1 oracle cases in `test/cases/l7a/*.case.json` use a declarative JSON format so every case runs both against `just-bash@3.6.0` (during Room-1 recording) and against `@sentropic/bash` (during Room-2 `make check` without `just-bash` installed):
- Case schema:
  - `id`: string
  - V15 cases carry the top-level fields `"divergence": "V15"` and `"tags": ["vfs", "divergence"]`, following the L4 case format. Strict parity cases omit `divergence`.
  - `kind`: `"in-memory"` | `"mountable"` | `"bash"`
  - `init`: `{ files?: Record<string, FileInitSpec>, maxTotalBytes?: number, mounts?: Array<{ mountPoint: string, files?: Record<string, FileInitSpec> }>, cwd?: string, env?: Record<string, string> }` (where `FileInitSpec` allows `{ lazy: string }` to construct a lazy provider returning that string/base64, plus `{ base64: string }` or plain string or `{ content, mode, mtimeMs }`)
  - `ops`: array of step objects `{ op: string, args: unknown[] }`
  - `expected`: `{ steps: Array<{ ok: true, value?: unknown } | { ok: false, errno: string }>, allPaths: string[] }` (with `FsStat` normalized to `{ isFile, isDirectory, isSymbolicLink, mode, size, hasIdentity: boolean, sameIdentityAs?: number }`, `Uint8Array` as `{ base64 }`, and error checks normalized to the leading POSIX errno code `ENOENT | EEXIST | ENOTDIR | EISDIR | ENOTEMPTY | EPERM | EACCES | EINVAL | ELOOP | ENOSPC | EBUSY | EXDEV | ENOSYS`, or `{ ok: false, messageIncludes }` for non-errno errors). Byte arguments use `{ base64 }`. For `utimes`, convert both millisecond arguments to `Date`. `mtimeMs` returns `stat.mtime.getTime()`, `sameIdentity(a,b)` compares both stat identities, and `calls(p)` counts invocations of the provider registered at `p` (a fixture with `async: true` returns a Promise). `tryQuota` constructs an empty FS with the given cap, decoding `"NaN"` as `NaN`.

`mount(path, files = {})` mounts a fresh `InMemoryFs(files)`. Bash fixtures use `cwd: "/"`, `commands: ["echo"]`, the seeded `InMemoryFs` as `fs` (wrap it in `MountableFs` for mount fixtures) and custom command `probe` only for `init.probe: true`. The probe reads `/lazy.txt`, stats it, and prints the content followed by decimal size and LF. `exec` retains `{exitCode,stdout,stderr}`. `bash.*` uses the facade and `mounted.readFile(mp,p)` reads `p` directly from the volume at `mp`.

---

## 7. Room-1 oracle cases recorded against `just-bash@3.6.0` before the build

Read `test/snapshots/l7a/cases.jsonl`, one complete case per line, recorded on 3.6.0. Split losslessly by `id` for `test/cases/l7a/`. Compare every step and the complete sorted `getAllPaths()` result on a fresh filesystem per case. All 29 reference records use `expected`. On sentropic the 26 strict cases compare `expected` and the three V15 cases (027–029) compare `modelB`. Use the recorded `init`, `ops`, `expected.steps` and `expected.allPaths` as the executable inputs and outputs.

1. `001-encodings-roundtrip.case.json` (`in-memory`): `writeFile` + `readFile` + `readFileBuffer` + `appendFile` across `"utf8"`, `"utf-8"`, `"base64"` (`"SGVsbG8="`, `"IFdvcmxk"`), `"hex"` (`"48656c6c6f"`), `"latin1"` (`"café"` -> `[0x63,0x61,0x66,0xe9]`), `"binary"`, and binary `Uint8Array` containing `\0` bytes (`[0x00, 0x01, 0xff, 0x00]`).
2. `002-parent-autocreate-and-mkdir.case.json` (`in-memory`): `writeFile("/a/b/c.txt", "x")` auto-creates `/a` and `/a/b` (`mode: 0o755`); `mkdir("/a/b")` fails `EEXIST`; `mkdir("/a/b", { recursive: true })` succeeds; `mkdir("/a/b/c.txt", { recursive: true })` fails `EEXIST`; `mkdir("/m/n")` without `recursive` fails `ENOENT`.
3. `003-create-exclusive.case.json` (`in-memory`): `createExclusive("/tmp/f", { mode: 0o600 })` creates empty file `0o600`; second call fails `EEXIST`; `createExclusive("/tmp/d", { mode: 0o700, directory: true })` creates dir `0o700`; `createExclusive("/no/parent/f", { mode: 0o600 })` fails `ENOENT`; `symlink("/missing", "/tmp/dangling")` then `createExclusive("/tmp/dangling", { mode: 0o600 })` fails `EEXIST`; `symlink("/tmp", "/tmp-link")` then `createExclusive("/tmp-link/priv", { mode: 0o600 })` creates `/tmp/priv` and `readFile("/tmp-link/priv")` succeeds.
4. `004-symlink-file-and-relative.case.json` (`in-memory`): `writeFile("/dir/target.txt", "hello")`, `symlink("target.txt", "/dir/rel.txt")`, `symlink("/dir/rel.txt", "/abs.txt")`; checks `readFile("/abs.txt") === "hello"`, `stat("/abs.txt")` (`isFile: true, isSymbolicLink: false, size: 5`), `lstat("/abs.txt")` (`isSymbolicLink: true, mode: 0o777, size: 12`), `readlink("/dir/rel.txt") === "target.txt"`, `realpath("/abs.txt") === "/dir/target.txt"`.
5. `005-symlink-dangling-and-errors.case.json` (`in-memory`): `symlink("/nope", "/dangling")`; checks `exists("/dangling") === false`, `lstat("/dangling").isSymbolicLink === true`, `stat("/dangling")` -> `ENOENT`, `readFile("/dangling")` -> `ENOENT`, `realpath("/dangling")` -> `ENOENT`, `readlink("/dangling") === "/nope"`, `readlink("/regular")` -> `EINVAL`, `readlink("/missing")` -> `ENOENT`, `symlink("/x", "/dangling")` -> `EEXIST`.
6. `006-symlink-intermediate-dir.case.json` (`in-memory`): `mkdir("/real/sub", { recursive: true })`, `writeFile("/real/sub/f.txt", "ok")`, `symlink("real", "/alias")`; checks `readFile("/alias/sub/f.txt") === "ok"`, `stat("/alias/sub/f.txt").size === 2`, `lstat("/alias").isSymbolicLink === true`, `lstat("/alias/sub/f.txt").isFile === true`, `readdir("/alias/sub")` -> `ENOENT`, `readdir("/real/sub")` -> `["f.txt"]`, `realpath("/alias/sub/f.txt") === "/real/sub/f.txt"`.
7. `007-symlink-loop-and-depth.case.json` (`in-memory`): 2-cycle `/a -> /b`, `/b -> /a` and self-loop `/self -> /self`: `exists("/a") === false`, `stat("/a")` -> `ELOOP`, `readFile("/a")` -> `ELOOP`, `realpath("/a")` -> `ELOOP`, `readdir("/a")` -> `ELOOP`, `lstat("/a/child")` -> `ELOOP`, while `lstat("/a")` succeeds (`isSymbolicLink: true`) and `readlink("/a") === "/b"`. Plus 41-hop chain `/s0 -> /s1 -> ... -> /s41 -> /end`: hop 39 succeeds, hop 40+ -> `ELOOP`.
8. `008-null-byte-validation.case.json` (`in-memory`): `exists("/bad\0path") === false`; `readFile`, `writeFile`, `appendFile`, `stat`, `lstat`, `mkdir`, `readdir`, `rm`, `cp`, `mv`, `chmod`, `symlink`, `link`, `readlink`, `realpath`, `utimes` on `"/bad\0path"` all reject with `ENOENT`.
9. `009-readdir-with-file-types-sort.case.json` (`in-memory`): `/dir` populated with `"Zebra.txt"`, `"apple.txt"`, `"Banana.txt"`, subdir `"Mid"`, symlink `"Link" -> "apple.txt"`, lazy file `"Lazy.txt"`; `readdir("/dir")` and `readdirWithFileTypes("/dir")` both return `["Banana.txt", "Lazy.txt", "Link", "Mid", "Zebra.txt", "apple.txt"]` with exact `isFile`/`isDirectory`/`isSymbolicLink` flags and without invoking `"Lazy.txt"` provider; `readdirWithFileTypes("/dir/apple.txt")` -> `ENOTDIR`; `readdirWithFileTypes("/missing")` -> `ENOENT`.
10. `010-hardlink-identity-and-quota.case.json` (`in-memory`): `maxTotalBytes: 12`, `writeFile("/a.txt", "12345678")` (8 B), `link("/a.txt", "/sub/b.txt")` (succeeds within 12 B cap because bytes are shared!), `stat("/a.txt")` and `stat("/sub/b.txt")` have `sameIdentityAs` true; `rm("/a.txt")` leaves `/sub/b.txt` readable (`"12345678"`) and still retaining 8 B (`writeFile("/c.txt", "12345")` -> `ENOSPC`; `writeFile("/c.txt", "1234")` -> succeeds!).
11. `011-hardlink-errors-and-cow.case.json` (`in-memory`): `link("/missing", "/x")` -> `ENOENT`; `mkdir("/d")` then `link("/d", "/d2")` -> `EPERM`; `symlink("/a", "/s")` then `link("/s", "/s2")` -> `EPERM`; `link("/a", "/existing")` -> `EEXIST`; after `link("/a", "/b")`, `writeFile("/a", "updated")` updates `/a` while `/b` retains original content. In a fresh pair initialized to `"old"`, append `"+"` to the second path. The first still reads `"old"`, the second reads `"old+"`, and their stat identities differ.
12. `012-cp-files-dirs-symlinks.case.json` (`in-memory`): `cp` on binary file preserves bytes and `mode` (`0o755`), `cp` on symlink copies the symlink (`readlink` equal, `lstat.isSymbolicLink === true`), `cp` on directory without `recursive` -> `EISDIR`, `cp` with `{ recursive: true }` copies nested files/dirs/symlinks, `cp("/dir", "/dir/sub", { recursive: true })` -> `EINVAL`, `cp("/missing", "/dst")` -> `ENOENT`.
13. `013-mv-zerocopy-and-self.case.json` (`in-memory`): `maxTotalBytes: 10`, `writeFile("/big", "0123456789")` (full 10 B cap), `mv("/big", "/sub/moved")` succeeds without `ENOSPC`! `mv("/x", "/x")` on existing file is a no-op; `mv("/dir", "/dir/sub")` -> `EINVAL`; `mv("/missing", "/dst")` -> `ENOENT`; recursive directory `mv` moves all children and removes source.
14. `014-rm-modes-and-symlinks.case.json` (`in-memory`): `rm("/missing")` -> `ENOENT`; `rm("/missing", { force: true })` -> `ok`; `rm("/nonempty")` -> `ENOTEMPTY`; `rm("/nonempty", { recursive: true })` removes entire subtree; `rm("/link-to-dir")` removes only the symlink leaving `/real-dir` and its files intact.
15. `015-chmod-and-utimes.case.json` (`in-memory`): `chmod("/f", 0o751)` updates `stat.mode === 0o751`; `utimes("/f", new Date(1000), new Date(1700000000000))` sets `stat.mtime.getTime() === 1700000000000`; `utimes` through symlink updates target `mtime`; missing path -> `ENOENT`.
16. `016-lazy-files-lifecycle.case.json` (`in-memory`): sync and async lazy providers via constructor `initialFiles` and `writeFileLazy`; `exists` and `readdir` do not trigger provider; `stat`, `lstat`, `readFile`, `appendFile`, and `link` each materialize once (provider call count === 1 across repeated reads); `writeFile` before first read skips provider (call count === 0); `cp` of unmaterialized lazy file defers provider until copy is read.
17. `017-quota-max-total-bytes.case.json` (`in-memory`): `maxTotalBytes: 16`: invalid `-1` / `NaN` throws `"InMemoryFs: invalid maxTotalBytes"`; overwriting a 12 B unique file with a 15 B file succeeds (`15 <= 16`, crediting the 12 B); writing a second 4 B file fails `ENOSPC` and leaves existing 15 B file intact.
18. `018-mountable-validation-and-virtual-dirs.case.json` (`mountable`): rejects `"/"` (`"Cannot mount at root '/'"`), `"/mnt/../x"` and `"/mnt/./x"` (`"contains '.' or '..'"`), nested child `"/mnt/sub"` (`"inside existing mount '/mnt'"`), nested parent `"/mnt"` over `"/mnt/sub"` (`"would contain existing mount '/mnt/sub'"`), unmounting unmounted path (`"No filesystem mounted at '/mnt/x'"`); allows sibling mounts and remount at same path; virtual parent `"/mnt"` has `exists === true`, `stat.isDirectory === true`, `readdir("/mnt") === ["a", "b"]`, `mkdir("/mnt", { recursive: true })` ok, `mkdir("/mnt/a")` -> `EEXIST`, `getAllPaths()` includes `"/mnt"`, `"/mnt/a"`, `"/mnt/a/f.txt"`.
19. `019-mountable-rm-mv-ebusy-and-exdev.case.json` (`mountable`): `rm("/mnt/a")` -> `EBUSY` (`"mount point"`), `rm("/mnt", { recursive: true })` -> `EBUSY` (`"contains mount points"`), `mv("/mnt/a", "/mnt/c")` -> `EBUSY` (`"mount point"`), `link("/mnt/a/f.txt", "/mnt/b/f.txt")` -> `EXDEV`, same-mount `link("/mnt/a/f.txt", "/mnt/a/g.txt")` -> `ok`.
20. `020-mountable-cross-cp-mv-create-exclusive.case.json` (`mountable`): cross-mount `cp` and `mv` of files (preserving `0o755`), symlinks (preserving symlink target), and recursive directories between `base`, `/mnt/a`, and `/mnt/b`; `createExclusive("/mnt/tmpfile", { mode: 0o600 })` on virtual mount parent `/mnt` materializes `/mnt` in `base` and creates `/mnt/tmpfile`; `createExclusive("/mnt/a", { mode: 0o600 })` -> `EEXIST`; `chmod("/mnt/a", 0o700)` updates mounted root mode; `realpath("/mnt/a/link")` prefixes `"/mnt/a"`. Seed `/only-b` in mount B, then create `/mnt/a/foreign -> /mnt/b/only-b`. `readlink("/mnt/a/foreign")` returns `"/mnt/b/only-b"`. `stat`, `readFile`, and `realpath` through the link return `ENOENT`, while a direct read of `/mnt/b/only-b` succeeds. With a regular source at `/mnt/a/src` (`"copied"`, mode `0o751`) and `/mnt/b/dst -> keep`, copy onto the link, then recreate the link and move onto it. After each operation, `lstat(dst)` identifies a regular file with mode `0o751`, its bytes read `"copied"`, and `/mnt/b/keep` still reads `"original"` with mode `0o640`. Copy preserves the source bytes and mode. After move, `lstat(src)` gives `ENOENT`.
21. `021-bash-rw-and-path-through-symlinks.case.json` (`bash`): `Bash` with `/real/dir` (`mkdir`), symlinked directory `/work -> /real/dir`, symlinked file `/out -> /real/dir/result.txt`, and symlinked bin dir `/mybin -> /bin`: `bash.writeFile("/real/dir/result.txt", "hello\n")`, `bash.readFile("/out")` -> `"hello\n"`, `bash.readFile("/work/result.txt")` -> `"hello\n"`, and `stat("/mybin/echo")` follows the link and finds the stub. Shell lookup also applies its command-directory rule. With `PATH=/mybin`, `echo via-symlink` exits 127 with `"bash: echo: command not found\n"` on stderr. With `PATH=/mybin:/bin`, it prints `"via-symlink\n"` and exits 0.
22. `022-bash-lazy-file-read-and-custom-cmd.case.json` (`bash`): `Bash` initialized with `files: { "/lazy.txt": () => "first-line\nsecond-line\n" }` and a custom command reading `ctx.fs.readFile("/lazy.txt")` + `ctx.fs.stat("/lazy.txt")`: `bash.exec("probe")` + `bash.readFile("/lazy.txt")` returns `"first-line\nsecond-line\n"` (`size: 23`), exit `0`, provider invoked once total.
23. `023-bash-cwd-symlink-resolution.case.json` (`bash`): `mkdir /real/sub` + `symlink /real /linkdir` in initial FS: `bash.exec("echo $PWD", { cwd: "/linkdir/sub", env: { EXTRA: "1" } })` resolves `PWD` and `bash.fs.realpath("/linkdir/sub") === "/real/sub"`.
24. `024-bash-mountable-exec-and-rw.case.json` (`bash`): `MountableFs` with `InMemoryFs` base (`/base.txt`) and `InMemoryFs` mount at `/mnt/data` (`/item.txt`): `new Bash({ fs: mountable })` runs `echo ok` (`exitCode: 0`), `bash.readFile("/mnt/data/item.txt")` -> `"item"`, `bash.writeFile("/mnt/data/out.txt", "written")`, and `mounted.readFile("/out.txt") === "written"`.
25. `025-mountable-trailing-and-relative-paths.case.json` (`mountable`): `mount("mnt/data/", mounted)` normalizes so `isMountPoint("/mnt/data") === true`, `isMountPoint("/mnt/data/") === true`, `readFile("mnt/data/../data/./test.txt")` routes to `mounted` `"/test.txt"`.
26. `026-symlink-utimes-and-ln-sf-replace.case.json` (`in-memory`): symlink `/s -> /target` where `/target` exists (`"old"`): `utimes("/s", new Date(0), new Date(1710000000000))` updates `/target`'s `mtime` while `/s` remains a symlink (`lstat("/s").isSymbolicLink === true`); `rm("/s")` + `symlink("/target2", "/s")` (`ln -sf` sequence) repoints `/s` without modifying `/target`.

### Expected-divergence cases (V15)

Record the 3.6.0 observations in `expected`. In `test/l7a-parity.test.mjs`, run each tagged case directly against `@sentropic/bash` and assert the Model B results below.

27. `027-div-symlink-write.case.json` **[EXPECTED DIVERGENCE `V15`, class `owner-approved divergence`]** (`in-memory`).
    - `"divergence": "V15"`.
    - Set `/s -> /f` and `/f` to `"old"`, then `writeFile("/s", "new")`. Assert that `/f` reads `"new"` and `readlink("/s")` still returns `"/f"`. With `/d -> /new/file` dangling, `writeFile("/d", "created")` creates `/new/file`. Assert that it reads `"created"` and `readlink("/d") === "/new/file"`.
28. `028-div-symlink-append.case.json` **[EXPECTED DIVERGENCE `V15`, class `owner-approved divergence`]** (`in-memory`).
    - `"divergence": "V15"`.
    - Set `/dir/s -> f` and `/dir/f` to `"old"`, then `appendFile("/dir/s", "+")`. Assert that both paths read `"old+"` and `readlink("/dir/s") === "f"`. With `/alias -> /dir`, append `"!"` to `/alias/f` and assert that `/dir/f` reads `"old+!"`.
29. `029-div-symlink-chmod.case.json` **[EXPECTED DIVERGENCE `V15`, class `owner-approved divergence`]** (`in-memory`).
    - `"divergence": "V15"`.
    - Set `/s -> /f` with `/f` mode `0o644`, then `chmod("/s", 0o600)`. Assert that `stat("/f").mode === 0o600`, `lstat("/s").mode === 0o777`, and `readlink("/s") === "/f"`.

---

## 8. Executable exit gates with numeric bounds

Every gate below must execute offline under `make check` (`node tools/check.mjs`) and pass with exit code `0`:

1. **Oracle parity gate (`test/l7a-parity.test.mjs`):** Replay all 29 Room-1 cases. Require `passed === 26`, `failed === 0`, `notCovered === 0`, and `excluded` equal to `{ "owner-approved divergence": 3 }`. Require the three direct Model B records (027–029). Also test V15 `OverlayFs.utimes` on two fresh writable overlays at `/project` with `allowSymlinks: true`, host `f` mtime 10000 ms and relative link `s -> f`. Create `s` on disk for one and via `fs.symlink` for the other. After `utimes("/project/s", new Date(0), new Date(20000))`, compare `[stat(f).mtime.getTime(), lstat(s).isSymbolicLink]` at mount-prefixed paths. Reference pairs are `[10000,false]` and `[10000,true]`, respectively. Both sentropic pairs must equal `[20000,true]`.
2. **Complete `IFileSystem` 23-method & encoding matrix (`test/l7a-in-memory-fs.test.mjs`):**
   - Exercises all 23 `IFileSystem` methods + `mkdirSync`, `writeFileSync`, `writeFileLazy` on `InMemoryFs` (`0` `ENOSYS` errors). Through a symlink, check that `writeFileSync` writes to the target and `writeFileLazy` installs the provider there. `readlink` still returns the original target after each operation.
   - Verifies all 7 `BufferEncoding` modes (`utf8`, `utf-8`, `ascii`, `latin1`, `binary`, `base64` up to `128 KiB` with `globalThis.Buffer` temporarily masked in a worker/vm check or pure-function unit test, `hex`), NUL-byte rejection, `MAX_SYMLINK_DEPTH = 40` (`39` hops ok, `40` hops `ELOOP`, cycle `ELOOP`), `FsStat.identity` uniqueness across two distinct `InMemoryFs` instances and equality across hard links until a content write splits their identities, `EPERM` on `link` of directory/symlink, zero-copy `mv` at `100 %` `maxTotalBytes` occupancy (`0 B` extra headroom needed), and exact-byte `maxTotalBytes` enforcement.
3. **Kernel `Vfs` & `VfsAccess` unit/integration gate (`cargo test` + `test/l7a-vfs-kernel.test.mjs`):**
   - Rust unit tests in `kernel/src/fs.rs` verify all 21 `Op` variants, `mount_vfs` cycle/nesting/root rejection (`A` mounting `A` -> `Err(Code::Invalid)`; `A` mounting `B` then `B` mounting `A` -> `Err(Code::Invalid)`), `EBUSY` on mount point and mount ancestor removal/rename, `EXDEV` on cross-VFS hard link, intra-kernel cross-VFS `Copy`/`Rename`, and `take_dirty` coalescing (`1,000` writes to `"/a"` produce `take_dirty().len() == 1`).
   - `__vfs` test-command suite runs all 21 operations across (a) local `Vfs`, (b) `mount_vfs` sub-mount (`0` host calls observed via `onHostCall`), (c) `mount_host` (`OverlayFs` and separate-mode `InMemoryFs`, including a `2.5 MiB` `read` and `write` chunked at `<= 1 MiB` per batch), and (d) unmaterialized `Lazy` files including a **`2.5 MiB` (`2,621,440 B`) lazy payload** streamed via `HostReq::LazyFile` + `pushCallData(..., "body", ...)` in `3` chunks (`<= 1,048,576 B` each), followed by a zero-crossing same-Holder `execSync` read. Mount two volumes each with a lazy `/f` yielding `"A"` and `"B"`. Copy the first stub across `mountVfs`, rename the copy, then replace the source provider with `"C"` before any read. Guest and direct reads (fresh setup per route) must return `"A"` at the renamed copy, `"B"` at the second `/f`, and `"C"` at the source.
4. **`MountableFs` Node + Browser + `Bash` matrix (`test/l7a-mountable.test.mjs`):**
   - Verifies `MountableFs` imported from both `@sentropic/bash` and `@sentropic/bash/browser`.
   - Run the destination-replacement steps of strict case 020 through the standalone router and through guest `__vfs cp` and `__vfs mv` with `mountVfs` and `mountHost`. For each operation assert the destination's stored type, bytes and mode, the former target's bytes and mode, and the source's final state.
   - Exercise each §5.1 destination-matrix row with recursive copy and move, on one mount and across mounts. For the directory-to-symlink row, use fresh in-memory volumes for each operation through the standalone router and guest `__vfs` with both `mountVfs` and `mountHost`. Put `/src/child` containing `"source"` on the source volume. On the destination volume create `/dst -> /target` and `/target/keep` containing `"kept"` with mode `0o640`. Require success. On the destination volume, assert that `lstat("/dst").isSymbolicLink` is true, `readlink("/dst")` returns `"/target"`, and `getAllPaths()` includes `/dst/child`. Reading `/dst/child` returns `ENOENT`. Both `readdir("/dst")` and `readdir("/target")` return only `["keep"]`. Verify the bytes and mode of `/target/keep`. Copy leaves `/src/child` readable as `"source"`. Move removes both `/src` and `/src/child` from the source volume's path list.
   - From the final state of strict case 020, run each of `cp` and `mv` on a fresh fixture with source `/mnt/a/foreign` and destination `/mnt/a/result` or `/mnt/b/result` (four runs). On 3.6.0 all four calls return `ENOENT`, keep the source and leave the destination absent. For the direct Model B check, require success and `readlink(dest) === "/mnt/b/only-b"` in all four runs. After copy, `readlink(src)` returns the same string. After move, `lstat(src)` returns `ENOENT`. The file at `/mnt/b/only-b` still reads `"b"`. Run these paired observations alongside the V15 checks and keep every step of case 020 strict.
   - Tests `new Bash({ fs: mountableFs, isolation: "shared" })` (read a concrete file on a same-Holder `mountVfs` with zero `fs-batch` calls. Read the same file on an independently constructed `InMemoryFs` with `execSync` via `mountHost` and synchronous `serveKernelVolume`, observing at least one `fs-batch`. `OverlayFs` uses async `fs-batch`, and cross-instance `mountVfs` rejects with `TypeError`), `new Bash({ fs: mountableFs, isolation: "separate" })` (trap on execution store leaves mounted `InMemoryFs` volumes intact and readable!), and dynamic `mountableFs.mount(...)` / `unmount(...)` between `exec` calls.
5. **Journal & `bash.compact()` gate (`test/l7a-journal-compact.test.mjs`):**
   - **Recoverable checkpoint refusal.** For each of `exec` and `execSync`, start with a fresh journaled shell on a precompiled test kernel and a published `/keep` containing `"old"`. Await a direct `bash.fs.writeFile("/keep", "pending")`. Force the next nonempty dirty-list lowering allocation to refuse in the adapter. Observe the actual wire result from `takeDirty()` and count shell execution entries (fiber start and fast path). Running `echo retry` must produce the §4.2 singleton and surface `ENOSPC` with zero execution entries, a healthy instance and `"old"` still in the checkpoint. Lift the refusal and retry the same command on the same instance without another write. Require the drain to include `/keep` with `removed: false` and the checkpoint to contain `"pending"` before the first execution entry. Require exit 0, stdout `"retry\n"` and a subsequent clean drain of `[]`.
   - **Compaction bound:** Write `8 MiB` (`8,388,608 B`) of temporary files in `/tmp/scratch`, `rm` them, and run a `4 MiB` shell variable allocation + `unset`, then `await bash.compact()`: live files/symlinks/hard-links/cwd/env/customCommands remain byte-identical, and post-`compact()` Wasm linear memory byte length (`buffer.byteLength`) is strictly lower than pre-`compact()` linear memory by **`>= 4,194,304 B` (`4 MiB`)** and `engine.usage().used <= 524,288 B` (`512 KiB`) on an otherwise empty shell.
   - **Trap journal recovery (EVOL D8, S12).** Use the `test-commands` kernel and precompile it for the sync run. On a fresh `new Bash({ journal: true, cwd: "/tmp", env: { K: "V" } })`, write `"initial"` to `/keep.txt` and require `await bash.exec("__vfs ln -s /keep.txt /sym")` to exit 0. Directly `await bash.fs.writeFile("/keep.txt", "last direct write")` and immediately run `__trap`. Repeat with a fresh fixture for each trap entry point (`exec` and `execSync`). Require a fatal result and zero calls into the poisoned instance during recovery. After `await bash.compact()`, require `await bash.readFile("/sym") === "last direct write"`, `bash.getEnv().K === "V"`, `bash.getCwd() === "/tmp"`, and `echo recovered` to exit 0 with stdout `"recovered\n"`. On a shell with journaling omitted, post-trap `compact()` rejects with `KernelPoisonedError`.
   - **Shared-volume recovery.** Give shells A and B the same `InMemoryFs({ "/keep.txt": "initial" })`, `isolation: "shared"` and `journal: true`. Seed distinct `cwd` and `env.K` for each shell. Run `echo ready` successfully on both so their initial checkpoints exist. Await a direct write of `"shared update"` to `/keep.txt` on the volume, then await A's successful `exec("echo drained")` to drain the write. Immediately trap B and compact B first. Require a fatal trap result, zero recovery calls into the poisoned instance, and `"shared update"` from both B and the original volume handle. Check B's own cwd and K. Compact A, verify A's own cwd and K, then write via A and read the new bytes via B to prove the restored volume is still shared. Repeat on fresh pairs for B's async and sync trap entry points.
   - **Default snapshot non-regression:** `new Bash()` (with `journal` omitted) still takes the L2c passive snapshot fast path (`restoreDefault` returns non-zero), whereas `new Bash({ journal: true })` bypasses `restoreDefault`.
6. **Package, types, Wasm, and 22/11 JS byte budget gates (`test/pack.test.mjs` + `packageSplit` check in `test/l7a-budgets.test.mjs`):**
   - `EXPECTED_DEFAULT` (`16` files) and `EXPECTED_JCO` (`19` files) in `test/pack.test.mjs` remain unchanged; `tsc --noEmit` passes on `MountableFs`, `MountableFsOptions`, `MountConfig`, `InMemoryFsOptions`, `BashOptions.journal`, and `bash.compact()`.
   - Exact byte bounds verified by calling `packageSplit` from `tools/measure-l2.mjs` on `@sentropic/bash`:
     - `wasmRaw <= 1_500_000` B and `wasmGzip <= 700_000` B
     - `B_cold <= 58_000` B
     - `Z_cold <= 30_000` B
     - `B_total <= 75_000` B
     - `Z_total <= 50_000` B
     - `T <= 110_000` B
   - All gates `G1`–`G8`, `K1`, `cargo test` (default + `test-commands`), bindings check, and the full `node:test` suite pass.

---

## 9. Points the builder must confirm in the handoff report

1. Exact post-build byte numbers from `packageSplit` (`B_cold`, `Z_cold`, `B_total`, `Z_total`, `N`, `T`) and `dist/js/kernel/kernel.core.wasm` (`raw`, `gzip`), confirming `B_cold <= 58,000 B` and zero change to shipped file lists in `package.json` and `packages/bash-jco/package.json`.
2. Exact pre-`compact()` vs post-`compact()` Wasm linear memory bytes and `usage().used` from `test/l7a-journal-compact.test.mjs`, plus confirmation that post-trap `compact()` with `journal: true` made `0` guest calls on the poisoned `Instance`.
3. Confirmation that `new Bash()` (default options) still hits L2c `restoreDefault()` after passive snapshot regeneration, and `26 / 26` strict L7a oracle comparisons, `3 / 3` direct V15 case checks, and `30 / 30` L2 oracle cases pass.
4. Summary of `VfsAccess` methods in `kernel/src/cmd/mod.rs` ready for `L13` (`sed`), `L16a-1` (`gzip`/`tar`), and `L9b` leaf commands, plus any `vm.rs` line ranges touched (for clean W6 merge with `L5`).
