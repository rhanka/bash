# Feat: L9a-2 S7 — find root walk, expression and simple predicates

## Objective
Register `find` (L9a-2 slice S7) on top of S1–S6: positional roots and display paths, a
parenthesis/`!`/`-a`/`-o` expression compiled once with short-circuit evaluation, the simple
predicates `-name`, `-iname`, `-type f/d`, the actions `-print`/`-print0`, the depth globals
`-mindepth`/`-maxdepth`/`-depth`, the `find` trace summary and per-root `searchPath` events, unit
tests and parity cases 30–33.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/find.rs` (new), its private `kernel/src/cmd/find/` modules, the
  `FindTraceStats`/`emit_find_trace` seam in `kernel/src/{cmd/mod,fiber}.rs`, the S7 oracle cases,
  the S7 parity runner, S7 unit tests and the exact registry/coverage assertions.
- Work and commits in local clone `tmp/lane-clone` from worktree `tmp/l9a2-s7`.
- Commits <= 150 hand-written lines each (recorder snapshots excepted); no AI/agent attribution.
- Zero Python. All new text in English.
- Slice budget: spec L9a-2 §2 plans 930 changed lines and 1.5 KiB core gzip delta for S7;
  R6 <= 21 and R10 <= 266 (no new function above 6000 B, no new drop glue type).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/find.rs` — registration, `SPEC`, `--help`, root scan, expression parser and
    evaluator, resumable walk, trace emission and unit tests.
  - `kernel/src/{cmd/mod,fiber}.rs` — the existing `FindTraceStats`/`emit_find_trace` seam only
    (explicit empty root distinct from the omitted `.` default).
  - `test/cases/l9a2-s7/**`, `test/parity/l9a2-s7.test.mjs` — black-box recorded oracle cases
    (`30..33`), snapshots, parity runner and direct tests.
  - `test/{l1b-exec,l2,l9b-s1-direct,l9b-s2-direct}.test.mjs` — exact registry and coverage
    feature expectation updates.
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`
  - `host/**`, `packages/**`, WIT and build scripts
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, `test/cases/**` outside `test/cases/l9a2-s7/`
  - `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/fs.rs`, `kernel/src/fiber/testcmd.rs`
    (glob/regex engines and VFS internals stay read-only)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only with conductor approval.
- **Exception process**:
  - Declare exception ID `L9a2S7-EXn` in `## Feedback Loop` before touching any
    conditional/forbidden path.

## Feedback Loop
- Size measurements (`kernel.core.wasm` gzip-9 via `gzip -9c`): S6 baseline `550176` B; S7 measured
  `561797` B (`1401577` B raw), delta `+11621` B against the SZ-0a `core` cap of `570839` B.
- `make size` (`SIZE_BASE_ROOT=tmp/size-base`, base `origin/main` `522d43da1`, G-0 bootstrap because
  `main` still predates `size-budget.json`): `eager` `22477`/`23501`, `lazy` `9510`/`9530`, `core`
  `561267`/`570839`, `js-graph` `31987`/`33031`, `p-total` `672754`/`683370`, `p-cold`
  `583744`/`594340`, every row `ok`, `size gate: OK`. No cap, ceiling or budget file changed; the
  G-0 path skips the no-growth `compareBase` judge, which `main` cannot run yet.
- Named core rules on that build: `r1=44/49`, `r3=41/61`, `r5=0/6`, `r6=21/21`, `r10=266/266`;
  `R4` panic sites `3573/3599` (`+0` vs the S6 baseline `3573`).
- Slice acceptance: cases 30–33 strict (`test/parity/l9a2-s7.test.mjs`, 6/6), 5 `find::` unit tests,
  `cmd::tests` registry plus the `find` registry/coverage assertions (`355` features).
- Slice width: about `1400` hand-written lines against the `930` the spec planned for S7; the excess
  is the expression parser, the resumable walk and their unit tests.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm local clone `tmp/lane-clone`, disk symlinks, scope boundaries and S6 baseline.
- [x] **Lot 1 — S7 oracle cases (`30..33`)**
  - [x] Write `test/cases/l9a2-s7/*.case.json` and record snapshots with `adapter-just-bash.mjs`
    (never hand-crafted).
- [x] **Lot 2 — Kernel implementation (`find`)**
  - [x] `find.rs`: `SPEC`, exact `--help`, root scan/display paths, globals, trace pair per root.
  - [x] Expression parser into one prefix program with explicit operator/part stacks and diagnostics.
  - [x] Sorted resumable depth-first walk on an explicit stack, pre/post order, depth bounds.
- [x] **Lot 3 — Unit tests, parity, registry updates & size gate**
  - [x] S7 unit tests, `test/parity/l9a2-s7.test.mjs`, registry assertions, `make size`.
