# Feat: L9a-2 S9 — `find` format and delete

## Objective
Extend the S7/S8 `find` in `kernel/src/cmd/find.rs` with slice S9 of lot L9a-2
(spec/lots/L9a-2.md §5, cases 40–43): `-printf FORMAT` with the §5.2 field set
(`%f %h %p %P %s %d %m %M %t`, the `%T` suffixes `Y m d H M S F T @`, `%%`),
the decoded literal escapes, width/left-align/precision padding, unknown
directive reconstruction and the width/precision cap failure; and `-delete` with the
forced post-order walk, the node-style `ENOENT`/`ENOTEMPTY` diagnostics and the
result accounting. Registering the new `cmd:flag:find:*` coverage ids. Seam:
delete after formatted print. Estimated 850 lines; stop line 0.75 KiB gzip core.

## Scope / Guardrails
- Scope limited to the allowed paths below; extend S7/S8, do not duplicate them.
- Bounded work on large trees: charge per entry and per format field,
  `should_yield` and resume; no panic paths; no unsafe outside `kernel/src/mem`
  and `kernel/src/glue`; do not widen `Frame` (`test/l2-limits.test.mjs` must
  pass). Deletes act only inside the sandbox VFS.
- Work and commits in local clone `tmp/lane-clone` from worktree `tmp/fix-217`;
  commits <= 150 changed lines each (case snapshots excepted), atomic,
  author/committer Fabien Antoine <fabien.antoine@m4x.org>, English, no AI
  attribution. Deliver as `tmp/lane.bundle`; do not push.
- Size: reuse existing kernel helpers (`support::mode_fmt`, `support::fmt_u64`,
  `crate::format::{process_format_escapes, format_strftime}`); report core gzip
  before/after vs `feat/l9a2-s8` and the R4 panic-site delta. R6 at most 21,
  R10 at most 266; never edit `size-budget.json`.
- Zero Python. All new text in English.
- Clean room: oracle behaviour only by running the bench adapter; never read
  `tmp/refs` or `tmp/bench-engines` sources.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/find.rs` and private `kernel/src/cmd/find/**`
  - `kernel/src/{cmd/mod,fiber}.rs` — only the existing
    `FindTraceStats`/`emit_find_trace` seam if a signature must follow
  - `test/cases/l9a2-s9/**`
  - `test/parity/l9a2-s9.test.mjs`
  - `test/registry/index.mjs` — find coverage flags consumed by `test/l2.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/**` (except running them), `host/**`, `packages/**`
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, WIT and build scripts
  - `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/fs.rs` (VFS internals read-only)
  - `kernel/src/format/**` (formatters read-only)
  - unrelated lots' cases/tests
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only a justified minimal
    row if a snapshot cannot be reproduced; conductor approval per spec §1.4
- **Exception process**:
  - Declare exception ID `L9a2S9-EXn` in `## Review round 1
- Merge main, keep its dynamic registry checks and register the S9 flags.
- Fix descendant %T@ metadata sampling and %P with repeated trailing slashes.
- Replay all format directives against the oracle and measure against origin/main.

## Feedback Loop` before touching any
    conditional or forbidden path.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Start state: base `feat/l9a2-s8` (PR #199 `find` S8, round-2 review);
  base core gzip and R4 recorded in `tmp/REPORT.md` before changes.
- Brief line "cases under `test/cases/l9a2-s8/` and `test/parity/l9a2-s8.test.mjs`"
  contradicts the spec's per-slice ownership (§2 allowed paths). The spec wins:
  S9 owns `test/cases/l9a2-s9/**` and `test/parity/l9a2-s9.test.mjs`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Clone `tmp/lane-clone`, disk symlinks, branch scope declared.
  - [x] Measure base core gzip (677,048 B on the rebuilt base, R4 3,593 panic sites).
- [x] **Lot 1 — Oracle cases 40–43**
  - [x] Write `test/cases/l9a2-s9/*.case.json`; record by running the oracle adapter.
  - [x] Add `test/parity/l9a2-s9.test.mjs` modelled on `l9a2-s8.test.mjs`.
- [x] **Lot 2 — Kernel format and delete**
  - [x] `-delete`: forced post-order, VFS removal, node-style diagnostics.
  - [x] `-printf`: decoded format store, field rendering, padding, caps.
  - [x] Register new `cmd:flag:find:*` ids; update l2 counts/tail from registry.
- [x] **Lot 3 — Final validation**
  - [x] `cargo test -p sentropic-bash-kernel --lib`: 1,139 passed, 0 failed, 1 ignored;
    with `--features test-commands`: 1,185 passed, 0 failed, 1 ignored.
  - [x] `node --test` on `test/parity/l9a2*.test.mjs` (103 passed, 3 skipped),
    `l1b-exec`, `l2`, `l2-limits`, `size-gate`, `l5-security` (102 passed, 0 failed).
  - [x] Last state builds (`node tools/build.mjs`) and passes the tests above.
- [ ] **Open — size stop line** The core gzip grows 677,048 -> 681,381 B (+4,333 B,
  +4.23 KiB) against a 0.75 KiB S9 stop line. The slice needs an owner-approved
  `core` raise of at least 4,333 B before the size gate can pass; `size-budget.json`
  is untouched (forbidden path). R1 46/49, R3 44/61, R4 3,593/3,599, R5 0/6,
  R6 21/21, R10 266/266 on the named core, so no rule ceiling is breached.
