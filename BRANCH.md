# feat: L5-6 runtime parsing (eval, source/.), 59-builtin dispatch precedence, and ctx.exec inheritance

## Objective
Implement slice L5-6 of lot L5: runtime parsing (`eval`, `source`/`.`) over L5-5's explicit-stack parser, `ProgEnd(Eval | Source)`, sourced-file `return` and loop crossings, `eval`/`source` error containment, `maxSourceDepth` on `source` and `eval` (V28), overflow-safe host-mount `source` reads, the complete 59-builtin dispatch precedence table, POSIX special-builtin prefix-assignment rules, and `Fiber::spawn` child-fiber state inheritance for `ctx.exec`.

## Scope / Guardrails
- Scope limited to `kernel/src/fiber/**`, `test/**`, `DIVERGENCES.md`, and `BRANCH.md`.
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
  - [x] Register divergence row 7 as V28 in `DIVERGENCES.md`.
  - [x] Declare `BRANCH.md` with L5-6 scope boundaries.
- [ ] **Lot 1 — Builtin table, dispatch precedence & POSIX prefix assignments**
  - [ ] Add `kernel/src/fiber/builtins.rs` with 59-entry `u8` flags table and Step 7-10 precedence.
- [ ] **Lot 2 — Runtime parsing (`eval`, `source`/`.`), `ProgEnd`, containment & `ctx.exec` inheritance**
  - [ ] Add `kernel/src/fiber/program.rs`, `kernel/src/fiber/source_io.rs`, `host_read.rs` `Source`, `Fiber::spawn` inheritance, `ProgEnd` unwind/containment.
- [ ] **Lot 3 — Native unit tests, Wasm build, Liftoff & JS parity/gate/fuzz tests**
  - [ ] Verify `cargo test --manifest-path kernel/Cargo.toml --lib -j 4`, `make build`, `test/parity/l5.test.mjs`, `test/snapshot.test.mjs`, and new L5-6 tests.
