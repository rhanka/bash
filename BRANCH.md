# Feat: L9a-2 S8 — `find` metadata/regex/prune and complete trace

## Objective
Extend the S7 `find` in `kernel/src/cmd/find.rs` with slice S8 of lot L9a-2
(spec/lots/L9a-2.md §5, cases 34–39): `-path`/`-ipath`, `-regex`/`-iregex`,
`-size`, `-perm`/`-MODE`/`/MODE`, `-mtime`, `-newer`, `-empty` completion,
`-type` completion, pre-order `-prune` with the complete trace counters
(§5.4), registering the new `cmd:flag:find:*` coverage ids. Seam: metadata
predicates after pruning. Estimated 920 lines; stop line 1.0 KiB gzip core.

## Scope / Guardrails
- Scope limited to the allowed paths below; extend S7, do not duplicate it.
- Bounded work on large trees: charge per entry, `should_yield` and resume;
  no panic paths; no unsafe outside `kernel/src/mem` and `kernel/src/glue`;
  do not widen `Frame` (`test/l2-limits.test.mjs` must pass).
- Work and commits in local clone `tmp/lane-clone` from worktree `tmp/l9a2-s8`;
  commits <= 150 changed lines each (case snapshots excepted), atomic,
  author/committer Fabien Antoine <fabien.antoine@m4x.org>, English, no AI
  attribution. Deliver as `tmp/lane.bundle`; do not push.
- Size: reuse existing kernel helpers; report core gzip before/after vs
  `feat/l9a2-s7` and the R4 panic-site delta. R6 at most 21, R10 at most 266;
  never edit `size-budget.json`.
- Zero Python. All new text in English.
- Clean room: oracle behaviour only by running the bench adapter; never read
  `tmp/refs` or `tmp/bench-engines` sources.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/find.rs` and private `kernel/src/cmd/find/**`
  - `kernel/src/{cmd/mod,fiber}.rs` — only the existing
    `FindTraceStats`/`emit_find_trace` seam if a signature must follow
  - `test/cases/l9a2-s8/**`
  - `test/parity/l9a2-s8.test.mjs`
  - `test/l2.test.mjs` — exact registry/coverage assertions (counts and tail)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/**` (except running them), `host/**`, `packages/**`
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, WIT and build scripts
  - `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/fs.rs` (VFS internals read-only)
  - unrelated lots' cases/tests
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only a justified minimal
    row if a snapshot cannot be reproduced; conductor approval per spec §1.4
- **Exception process**:
  - Declare exception ID `L9a2S8-EXn` in `## Feedback Loop` before touching any
    conditional or forbidden path.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Start state: base `feat/l9a2-s7` (PR #183 `find` S7); core gzip recorded in
  `tmp/REPORT.md` before changes.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Clone `tmp/lane-clone`, disk symlinks, branch scope declared.
  - [ ] Measure base core gzip and R4 count.
- [ ] **Lot 1 — Oracle cases 34–39**
  - [ ] Write `test/cases/l9a2-s8/*.case.json`; record by running the oracle adapter.
  - [ ] Add `test/parity/l9a2-s8.test.mjs` modelled on `l9a2-s7.test.mjs`.
- [ ] **Lot 2 — Kernel predicates and prune/trace**
  - [ ] `-path`/`-ipath`, `-regex`/`-iregex`, `-size`, `-perm`, `-mtime`, `-newer`.
  - [ ] `-prune` pre-check, metadata sampling, complete trace counters.
  - [ ] Register new `cmd:flag:find:*` ids; update l2 counts/tail from registry.
- [ ] **Lot 3 — Final validation**
  - [ ] `cargo test -p sentropic-bash-kernel --lib` (with/without `--features test-commands`).
  - [ ] `node --test` on `test/parity/l9a2*.test.mjs`, `l1b-exec`, `l2`, `l2-limits`,
    `size-gate`, `l5-security` (base size comparison may fail; report it).
  - [ ] Last state builds (`node tools/build.mjs`) and passes the tests above.
