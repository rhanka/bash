# Fix: L6a-4 review round 1 (PR #146)

## Objective
Answer the single blocking finding of the round-1 review of slice L6a-4. The finding claims that the
scalar-to-array conversion of a `read`/`mapfile` destination leaves a stale scalar in `env`. The
recorded `3.6.0` oracle shows that the stream-array conversion already reproduces the authority byte
for byte, and that the only reachable stale scalar is the subscript conversion, which is fixed here.

## Scope / Guardrails
- Scope limited to the `read` destination conversion, four oracle cases plus one direct assertion.
- Branch work in worktree `tmp/l6a-4` on `feat/l6a-4`; commits land through a local clone bundle
  (the conductor fetches it).
- No AI/agent attribution in commits; English messages; each commit at most 150 changed lines.
- Zero Python. Release builds only, one cargo compilation machine-wide, shared cargo target.
- No behaviour change on the `read -a` / `mapfile` stream-array path: it matches `3.6.0` and moves
  only if the conductor registers a new divergence row.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/read_builtin.rs`, `kernel/src/fiber/read_tests.rs`
  - `test/cases/l6a4-fix-r1/**` (case and snapshot pairs)
  - `test/parity/l6a4-fix-r1.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `Cargo.toml`, `Cargo.lock`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`, `tools/build.mjs`
  - `host/**`, `wit/**`, `harness/**`, `packages/**`
  - `spec/**`, `kernel/src/mem/**`, `kernel/src/glue/**`
  - `test/cases/**` outside `test/cases/l6a4-fix-r1/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`, `test/parity/exclusions.json` (only when a finding proves a divergence row is
    missing, never to relax a recorded behaviour)
- **Exception process**:
  - Declare exception ID `BR146R1-EXn` in `## Feedback Loop` before touching any conditional or
    forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Open: finding 1 splits in two. The stream-array site (`read -a`, `mapfile`, `mapfile -O`) is the
  authority's own hidden-scalar shape, recorded by four oracle cases that the kernel already reproduces
  byte for byte, so it is deliberately unchanged; changing it would need a new conductor divergence row.
  The subscript site kept the scalar after seeding element 0 and is fixed by storing through the
  assignment path. The non-blocking `mapfile -d` fuel note is `deferred` with its measurement in the
  lane report.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/l6a-4` on `feat/l6a-4` (PR #146); shared cargo target through `dist/target`.
  - [x] Baseline core gzip 571,118 bytes, R4 3,594 panic sites of the 3,599 ceiling.
- [x] **Lot 1 — Finding 1: refute the stream-array claim with the oracle**
  - [x] Cases `read-a-scalar-replaced-by-array`, `mapfile-scalar-replaced-by-array`,
    `mapfile-origin-scalar-converted`, `read-subscript-rejected-invalid`, snapshots recorded from the
    `just-bash` adapter.
  - [x] Parity test `test/parity/l6a4-fix-r1.test.mjs` green on the recorded snapshots, no exclusion.
- [x] **Lot 2 — Finding 1: fix the subscript conversion**
  - [x] `write_read_value` stores a subscript destination through `assign_subscript`: one conversion
    rule, element 0 seeded from the scalar, scalar dropped, duplicated seeding code and its dead
    `MAX_SAFE_INT` guard removed.
  - [x] `stream_case!` rows for the seeded element and the later element rewrite.
- [x] **Lot 3 — Final validation**
  - [x] `node tools/build.mjs`; core gzip 570,782 bytes (−336 B), raw 1,423,582 (−817 B), R4 3,594.
  - [x] `cargo test -p sentropic-bash-kernel --lib` (1,007 passed, 1 ignored) and with
    `--features test-commands` (1,037 passed, 1 ignored); L6a parity/caps/coverage/fuzz/perf/security
    and `test/l5-security` green.
  - [x] No `size-budget.json` edit; no new panic site; R6/R10 unchanged.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
