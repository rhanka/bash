# Feat: L4-3 command and process substitution, pathname globbing, redirect targets and L4 exit gates

## Objective
Land Slice L4-3 of `spec/lots/L4.md`: resumable command and process substitution, pathname globbing over the VFS and host mounts, the redirect-target / case-pattern / regex-word expansion helpers, and the full L4 exit gates. Group C (16 parity cases) passes and its `pending-l4-3` exclusions are removed.

## Scope / Guardrails
- Scope limited to Slice L4-3 (`kernel/src/fiber*`, the L4 gate suites under `test/`, `test/parity/exclusions.json`, and `BRANCH.md`).
- Make-only workflow; branch work in worktree `tmp/l4-3` (`feat/l4-3`), from `main` 27da574.
- Commits via `make commit`; no AI/agent attribution (hook + CI); each commit at most 150 changed lines (`BRANCH.md` excepted).
- Zero Python, zero third-party dependencies/crates, no writes to `/tmp`, all new text in English.
- Zero Rust recursion in kernel evaluators; every limit enforced without panic or unbounded allocation; zero `unsafe`.
- Kernel-only change: `+0 B` of host JS on the cold path (`B_cold <= 58,000`, `M1 <= 25 ms`); a budget is never relaxed in this branch.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/**`
  - `test/parity/l4.test.mjs`
  - `test/l4-coverage.test.mjs`
  - `test/l4-caps.test.mjs`
  - `test/l4-perf.test.mjs`
  - `test/l4-security.test.mjs`
  - `test/l4-expansion-fuzz.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `test/cases/**`
  - `host/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`
  - `kernel/src/glob/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- **BR06-EX1** (conditional path `test/parity/exclusions.json`):
  - **Reason:** the 16 `pending-l4-3` case exclusions must be removed once Group C passes.
  - **Impact:** removes only `pending-l4-3` entries; the `divergences` map is unchanged.
  - **Rollback:** revert the file to `main`.
- **BR06-EX2** (conditional path `kernel/src/glob/engine.rs` and `kernel/src/glob/tests.rs`, follow-up (b) of L4-2):
  - **Reason:** `${x//@(ab|a*([^q])Z)/Q}` on a 64 KiB subject runs about 95 s inside one expansion under the work cap; the NFA must stay bounded.
  - **Impact:** the engine charges one work unit per thread step, and a global replace allocates its NFA buffers once instead of once per match (the `l4-perf` 50 KiB replace gate), and `[*]lit[*]` patterns with a short ASCII literal strip and replace by substring search (differential test against the NFA definitions); results are unchanged.
  - **Rollback:** revert both files to `main`.
- **BR06-EX3** (path `kernel/src/fs.rs`, granted by the conductor; spec L4-3 item 1, "temporary /dev/fd/<fd> write allowance on read-only mounts", and §5.7.2.4 cleanup):
  - **Reason:** `<(...)`, `>(...)` stage their data in `/dev/fd/<n>`; under a host mount at `/` that path resolved to the host, and under `isolation: "shared"` every shell saw the same `/dev/fd`.
  - **Impact:** while a fiber runs, the volume maps its `/dev/fd[/...]` to the private key `/dev/fd\0<ns>[/...]` (no script path holds a NUL; listings and walks skip such names). Only the namespace directory and the fiber's live `/dev/fd/<n>` entries exist there, never on a host mount; any other `/dev/fd/...` path is `ENOENT`. Between slices and from the host API the volume shows the raw tree, where `/dev/fd` is an empty directory and every `/dev/fd/...` path is `ENOENT` (so nothing can be staged there for another shell). The fiber sweeps its entries on every end (normal, limit, abort, fatal). `$(<file)` on a host mount reads through FsBatch (no `fs.rs` change).
  - **Rollback:** revert the `fs.rs` hunks (`fd_ns`, `fd_private`, `own_fd`, `local_path`, `resolve_host_mount`, the listing filters); `open_proc` then needs its fail-closed check back.

## Open points (not covered in this branch)
- Still fail closed ("substitution: not supported in this context"): substitutions inside a `${...}` operand of an array-literal element, keyed elements `[k]=$(...)`, associative and `declare -a/-A` array literals and `for ((...))` clauses.
- The `case` command itself is not executed by the kernel yet (outside L4-3); `expand_pattern_word` is ready for it.
- `$(<file)` on a missing file is silent with status 1 (unchanged from the VFS path).
- Host-mount glob contexts: every script-reachable glob (arguments, `for` lists, redirect targets, array literals, `declare`/`local` array operands) resumes on a listing. `Fail::GlobHost` stays a clear fatal diagnostic ("glob: host mount not supported in this context") for any context found later. Brace words (`/f{1,2}*`) do not glob at all (pre-existing).
- `> ""` keeps "Is a directory": `test/la1-workspace.test.mjs` on `main` asserts it; bash prints "No such file or directory". Needs a just-bash check before changing.
- `> x{1..1}` reports an ambiguous redirect (bash writes `x1`).
- Custom commands and `/dev/fd/<n>`: the host API carries no per-call fiber identity. The volume counts every fiber that waits in a custom command, with or without process substitutions of its own (`host_view` in `kernel/src/fs.rs`). `ctx.fs` resolves `/dev/fd/<n>` only while exactly one fiber of the volume waits and that fiber has live entries; otherwise every host-API `/dev/fd/...` read or write is `ENOENT` (fail closed; A/B, C/D and the no-substitution intruder are tests in `test/l4-security.test.mjs`).
- Trusted embedder: during such a single wait, any host-API call on the shared fs (for example `bash.fs` or the `InMemoryFs` object itself) sees the waiting fiber's live `/dev/fd/<n>` entry. Follow-ups out of this branch's scope: state this in the host fs API docs, and bind `ctx.fs` to the calling fiber per call (needs `host/**`).
- Under `isolation: "separate"` with a user `InMemoryFs`, `ctx.fs` is the user's fs, not the kernel volume: it reads script files but `/dev/fd/<n>` is `ENOENT` (pre-PR `main` staged nothing under `/dev/fd`: process substitution did not exist).
- `test -d` / `[ -d ]` return 1 on existing directories (`[[ -d ]]` works); pre-existing, outside L4-3.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/l4-3`, branch `feat/l4-3` from `main` 27da574; hooks installed.
  - [x] Scope boundaries, `BR06-EX1` and `BR06-EX2` declared.
- [x] **Lot 1 — Command and process substitution (`subst.rs`, `vm.rs`)**
  - [x] Resumable `$(...)` / `` `...` `` frames in words, assignments, operands; `$(<file)`; depth cap; exit status.
  - [x] `<(...)` / `>(...)` over `/dev/fd/63..10`, concurrency cap, drain and cleanup (fails closed when `/dev/fd` is on a host mount).
- [x] **Lot 2 — Pathname expansion (`glob_walk.rs`)**
  - [x] Explicit-frontier walker over the VFS and host mounts; shopt options; `GLOBIGNORE`; caps.
- [x] **Lot 3 — Redirect targets and helpers**
  - [x] `expand_redirect_target`, `expand_pattern_word`, `expand_regex_word`; unsupported redirections fail closed; `set -u` outside command words.
- [ ] **Lot 4 — Gates and final validation**
  - [x] Group C parity, `l4-coverage`, `l4-caps`, `l4-perf`, `l4-security`, `l4-expansion-fuzz`, native unit tests.
  - [ ] `make check` green; WASM size delta and `M1` reported.
  - [ ] PR body = this `BRANCH.md`; remove `BRANCH.md` in the last commit before merge.
