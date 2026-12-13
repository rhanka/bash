# Feat: L14a S3 — AWK record and END phases, fields, FS and shared regex

## Objective
Slice S3 of lot L14a (AWK core): record and END phases, pattern/range rules, field reads and mutations (`$0`, `$i`, `NF`), default and regex `FS` splitting, zero-width split error handling, regex literals, `~`/`!~` matching, and Unicode property support (`\pL`, `\p{L}`, `\p{Nd}`, `\p{Latin}`). Test-only on the shipping path (`kernel/src/cmd/awk/`); no command registration until S4.

## Scope / Guardrails
- Scope limited to slice S3 of `spec/lots/L14a.md` (groups `01b`, `02c`, `04b`, `05b`, `07b`, `11b`, `12b`, `14–18`, `20a`, `21–22`, `23a`, `42b`) and the sections it cites (§§2, 4.1, 5.2–5.4, 5.8, 6.1–6.4, 7).
- Branch work in worktree `tmp/l14a-s3` (commits in `tmp/lane-clone`); no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk/**`
  - `kernel/src/cmd/mod.rs` (temporary test-module declaration only)
  - `kernel/tests/awk*`
  - `test/l14a*.test.mjs`
  - `test/parity/l14a*.test.mjs`
  - `test/cases/l14a-s3/**`
  - `BRANCH.md`
  - `tmp/REPORT.md` (git-ignored, not committed)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/limits.rs`
  - `kernel/src/regex/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**: confirm `feat/l14a-s3` and scope boundaries.
- [x] **Lot 1 — Oracle cases**: record groups `01b`, `02c`, `04b`, `05b`, `07b`, `11b`, `12b`, `14–18`, `20a`, `21–22`, `23a`, `42b`.
- [x] **Lot 2 — Lexer, parser, FS/fields, regex & rule scheduler**: unit tests pass.
- [ ] **Lot 3 — Final validation**: `node tools/build.mjs`, tests, size gate, bundle, remove `BRANCH.md`.
