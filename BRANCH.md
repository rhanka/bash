# Feat: SZ-BC2 S5c-3 output process substitution consumers

## Objective
Implement output process substitution `>(...)` in the private `bc2` candidate: `/dev/fd/<n>` output descriptor registration, deferred LIFO consumer execution after the command on written data, status restoration, cleanup on every unwind, process-substitution/nesting caps, and simple-command output redirects (`> >(cmd)`).

## Scope / Guardrails
- Scope limited to the private `bc2` candidate modules and S5c-3 tests/oracle cases.
- Branch work in `tmp/szbc2-s5c3` (committed in `tmp/lane-clone`, delivered as `tmp/lane.bundle`).
- Atomic commits (each <= 150 changed lines, excluding generated snapshots/merges), no AI/agent attribution.
- Zero Python. All new text in English.
- Shipped core delta target: 0 bytes; R4 panic-site delta target: 0.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/code.rs`
  - `kernel/src/fiber/bc2/code/tests.rs`
  - `kernel/src/fiber/bc2/lex.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/compile/proc.rs`
  - `kernel/src/fiber/bc2/dispatch.rs`
  - `kernel/src/fiber/bc2/dispatch/func.rs`
  - `kernel/src/fiber/bc2/dispatch/proc.rs`
  - `kernel/src/fiber/bc2/s5c_tests.rs`
  - `kernel/src/fiber/bc2/s5c3_tests.rs`
  - `test/szbc2-s5c.test.mjs`
  - `test/szbc2-s5c2.test.mjs`
  - `test/szbc2-s5c3.test.mjs`
  - `test/cases/szbc2-s5c3/**`
  - `test/parity/szbc2-s5c3.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/src/fiber/*.rs` (outside `bc2/**` — zero shipped core changes)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Baseline shipped core built (`894718` B gzip-9, SHA-256 `19570d23ff89e582e3e2366ca27adea73cf7bc8516704f4b541051f88cc677f5`).
  - [x] Black-box probes confirmed shipped `>(...)` semantics (LIFO, abort vs redirect error, consumer depth, stage-local exit/readonly, caps).
- [ ] **Lot 1 — Opcode, lexer, compiler admission**
  - [ ] Admit `CHILD` slot `4` (`CAPTURE | 4`) in `code.rs` and tests.
  - [ ] Lex `>(...)` in `lex.rs` and compile argument and simple-command output-redirect `>(...)` in `compile.rs`.
- [ ] **Lot 2 — Runtime consumer lifecycle**
  - [ ] Add `bc_proc_open_out`, `bc_proc_unlink`, `bc_proc_drain`, and chunked `/dev/fd/<n>` reading in `dispatch/proc.rs`.
  - [ ] Wire `CHILD`, `INVOKE`, `STATUS`, abort, `cons_end`, `CallFrame`, and `bc_subst_depth` in `dispatch.rs` and `dispatch/func.rs`.
- [ ] **Lot 3 — Tests & oracle**
  - [ ] Add `s5c3_tests.rs`, update prior rejection rows for `echo x > >(cat)`, add `test/szbc2-s5c3.test.mjs`.
  - [ ] Record `test/cases/szbc2-s5c3/outproc.snap.json` via `tools/parity-record.mjs` and add `test/parity/szbc2-s5c3.test.mjs`.
- [ ] **Lot 4 — Final validation & bundle**
  - [ ] `cargo test -p sentropic-bash-kernel --lib` (default, `test-commands`, `bc2`, `test-commands,bc2`).
  - [ ] Build shipped and candidate cores, run `test/l1b-exec.test.mjs`, `test/l2.test.mjs`, `test/size-gate.test.mjs`, `test/szbc2*.test.mjs`, `test/parity/szbc2-s5c3.test.mjs`.
  - [ ] Remove `dist/js`, verify core gzip delta = 0 B and R4 delta = 0, write `tmp/lane.bundle` and `tmp/REPORT.md`, remove `tmp/lane-clone`.
