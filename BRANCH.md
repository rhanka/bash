# feat: L5-7 trap builtin subset (EXIT, ERR, -p/-l/-), ProgEnd(Trap), and lot exit gates

## Objective
Implement slice L5-7 of lot L5 (final slice, owner decision `Q-T1`): the `Traps` table and `trap` builtin (`EXIT`, `ERR`, `trap -p`, `-l`, `-`, single-argument and numeric reset, `''` ignore, inert signal storage), subshell/stage/substitution reset with `trap -p` display preservation, function/pipeline/condition `ERR` rules, `ProgEnd(Trap)` counted against `maxSourceDepth` (`V30`), and trap extensions to Gates 3, 4, 6, 9, and 10.

## Scope / Guardrails
- Scope limited to `kernel/src/fiber.rs`, `kernel/src/fiber/**`, `test/**`, `DIVERGENCES.md`, and `BRANCH.md`.
- Zero recursion, `#![forbid(unsafe_code)]`, zero new crates, zero JS runtime edits.
- PR at most 1 500 changed lines (target 1 200); every changed file and commit at most 150 changed lines.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/**`
  - `test/**`
  - `DIVERGENCES.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `host/**`
  - `wit/**`
  - `harness/**`
  - `tools/**`
  - `test/cases/**`
  - `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/**`
  - `kernel/src/mem/**`
  - `kernel/src/fs.rs`
  - `kernel/src/limits.rs`
  - `kernel/src/shell.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Register divergence rows 1 and 11 as `V29` and `V30` in `DIVERGENCES.md`.
  - [x] Declare `BRANCH.md` with L5-7 scope boundaries.
- [x] **Lot 1 — `Traps` table and `trap` builtin**
  - [x] Add `kernel/src/fiber/trap_sig.rs`, `trap.rs`, `trap_cmd.rs`, and `trap_exec.rs`.
- [x] **Lot 2 — VM integration (`EXIT`, `ERR`, `ProgEnd(Trap)`, subshell/function/unwind rules)**
  - [x] Wire `Traps` into `fiber.rs`, `vm.rs`, `program.rs`, `errexit.rs`, `builtins.rs`, and `scope.rs`.
- [x] **Lot 3 — Native unit tests, JS parity/gate/fuzz tests, build & budget verification**
  - [x] Add 18 native unit tests, activate `l5-7` in `test/parity/l5.test.mjs`, add `test/l5-trap.test.mjs`, extend `test/l5-fuzz.test.mjs`.
  - [x] Verify `cargo test --manifest-path kernel/Cargo.toml --lib -j 4`, `make build`, Liftoff `<= 96 000 B`, `initialPages == 18`, and JS tests.
