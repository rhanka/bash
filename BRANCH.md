# feat: L9b-1 slice S1 (support module, Fail::CmdLimit, basename, env listing)

## Objective
Implement slice S1 of lot L9b-1 (`spec/lots/L9b-1.md`): `kernel/src/cmd/support/`, `Fail::CmdLimit`, `basename`, and `env` listing (with option scan and interim command-form message), plus native and JS tests.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/support/**`, `kernel/src/cmd/env.rs`, `kernel/src/cmd/basename.rs`, `kernel/src/cmd/mod.rs`, `kernel/src/fiber.rs`, `test/**`, and `BRANCH.md`.
- Make-only workflow; worktree `tmp/l9b1-s1`; no AI attribution; zero Python; English only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/env.rs`
  - `kernel/src/cmd/basename.rs`
  - `kernel/src/cmd/support/**`
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/fiber.rs`
  - `test/**`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber.rs` (in Allowed Paths per spec §3 and §4.3)
- **Exception process**:
  - Declare `BRxx-EXn` in `## Feedback Loop` before touching any unapproved conditional/forbidden path.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**: confirm worktree `tmp/l9b1-s1` and spec §3 scope.
- [ ] **Lot 1 — Support & Fail::CmdLimit**: `kernel/src/fiber.rs`, `kernel/src/cmd/support/`, `kernel/src/cmd/mod.rs`.
- [ ] **Lot 2 — `basename` & `env` listing**: implement commands and update registry/coverage assertions.
- [ ] **Lot 3 — Verification**: targeted `cargo test`, `make build`, `node --test`, wasm/Liftoff size checks.
