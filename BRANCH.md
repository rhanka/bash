# feat: L9b slice S5d — chmod follow-up

## Objective
Build the chmod follow-up slice of L9b S5 (spec/lots/L9b.md section 5.24, with
errata E1-E26 on main) from the patch `tmp/l9b-s5-chmod.patch` of the parent
slice PR #107, adapted to the kept mkdir/rm layout (`flush_tail`/`vline`,
fresh followed stat per symbolic mutation per errata E17). Size stop lines of
spec section 2.3 for S5: at most 1200 hand-written changed lines and 5300 gzip
bytes on `dist/js/kernel/kernel.core.wasm` (recorded snapshots are generated
output and do not count).

## Scope / Guardrails
- Scope limited to the Allowed Paths below; spec/lots/L9b.md section 5.24 is
  the contract.
- Make-only workflow; branch work in worktree `tmp/l9b-s5d` (branch
  `feat/l9b-s5d-chmod`, stacked on `feat/l9b-s5-create-remove` = PR #107).
- Commits via the lane clone (`tmp/lane-clone`), at most 150 changed lines
  each, author/committer `Fabien Antoine <fabien.antoine@m4x.org>`, no
  AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Behaviour evidence: the lot spec rows, our case files, and black-box runs
  of `tools/parity-record.mjs` against the just-bash adapter. No reference
  source is read or copied.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` (only spec section 2.4 item 1: the
    `COVERAGE_FEATURES.len()` literal 230 -> 232)
  - `kernel/src/cmd/chmod.rs`
  - `test/cases/l9b-s5/**`
  - `test/parity/l9b-s5.test.mjs`
  - `test/l9b-s5-*.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only spec section 2.4 item 4)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `DIVERGENCES.md` (rows are registered by the conductor, never here)
  - `size-budget.json`, `tools/**` (never edit the size gate or raise a cap)
  - `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`,
    `kernel/src/fiber/**`, `kernel/src/fiber.rs`, every other file of
    `kernel/src/cmd/` (including `mkdir.rs`, `rm.rs` and the support files,
    reused read-only), `host/**`, `types/**`, `wit/**`, `harness/**`,
    `test/parity/exclusions.json`, `spec/**` (the errata text arrives by the
    merge of origin/main required by the brief)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none beyond the Forbidden list above
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b-s5d`, branch `feat/l9b-s5d-chmod` on `feat/l9b-s5-create-remove`.
  - [x] Baseline build: gzip size and R4 panic-site count recorded in `tmp/REPORT.md`.
- [x] **Lot 1 — chmod**
  - [x] `kernel/src/cmd/chmod.rs` (section 5.24) on the section 4.3 pattern.
  - [x] Coverage count 230 -> 232 in `kernel/src/cmd/mod.rs`.
  - [x] Lot gate: release build (`node tools/build.mjs`) green.
- [x] **Lot 2 — Cases and tests**
  - [x] Case files 18-23 and 34 in `test/cases/l9b-s5/`, snapshots recorded with the oracle; help (01) and coverage (02) cases extended with chmod.
  - [x] `test/parity/l9b-s5.test.mjs` replay plus Group D (case 20, P-L9b-12) direct assertions; negative control quoted in the report.
  - [x] `test/l9b-s5-direct.test.mjs` extended with chmod.
  - [x] Registry assertions in `test/l2.test.mjs` / `test/l1b-exec.test.mjs` recomputed from the built registry.
  - [x] Lot gate: `cargo test` for touched modules and `node --test` for the touched parity/direct tests green.
- [x] **Lot N — Final validation**
  - [x] Merge origin/main in the lane clone; `make size` run and reported (every rule under the existing caps except the no-growth-over-base rule, measured delta reported).
  - [x] Size delta at or under the 5300-byte stop line; hand-written lines at or under 1200; R4 delta reported (production/test split). (See `tmp/REPORT.md`.)
  - [x] Bundle the branch for the conductor; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
- [x] **Review fix (r1) — traversal limits, equals special bits, test pins**
  - [x] `chmod -R` runs the two walks of spec section 5.32 row 12 (base at
    `maxTraversalDepth`, probe at depth + 1) before any mutation of the
    operand: entries failures from either walk, a depth failure when the
    probe is longer, and one work unit per base entry charged before the
    root chmod. Direct tests pin depth, entries (judged first) and the
    work charge with limitName + 126 + no-mutation assertions.
  - [x] Symbolic `=` clauses clear the special bits they govern (oracle
    case 24 recorded from the reference adapter; kernel matched to it).
  - [x] Negative control in `test/parity/l9b-s5.test.mjs` quotes the exact
    diff path. Root symbolic base reuses the followed root stat; walk-pack
    descendants use a cursor instead of copying the pack tail.
