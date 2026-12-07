# feat: L9b-1 S2 — head, tail, and shared count parser

## Objective
Implement slice S2 of lot L9b-1 (`spec/lots/L9b-1.md`): `support::parse_count`, `head`, `tail`, native unit tests, JS end-to-end tests, and parity replay.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/support/**`, `kernel/src/cmd/head.rs`, `kernel/src/cmd/tail.rs`, `kernel/src/cmd/mod.rs`, `test/**`, and `BRANCH.md`.
- Make-only workflow; branch work in worktree `tmp/l9b1-s2`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/head.rs`
  - `kernel/src/cmd/tail.rs`
  - `kernel/src/cmd/support/**`
  - `kernel/src/cmd/mod.rs`
  - `test/**`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9b1-s2` and scope boundaries.
- [ ] **Lot 1 — Implementation and tests**
  - [ ] Add `support::Count` and `support::parse_count` in `kernel/src/cmd/support/`.
  - [ ] Implement `kernel/src/cmd/head.rs` and `kernel/src/cmd/tail.rs`; update `kernel/src/cmd/mod.rs`.
  - [ ] Add native unit tests, JS tests, and parity replay for S1+S2.
- [ ] **Lot 2 — Final validation**
  - [ ] Run `cargo test`, `make build`, and node test gates; delete `target/`.
