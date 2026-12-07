# feat: L9a-1 slice S1 (grep core, egrep, fgrep, Fail::CmdLimit)

## Objective
Implement slice S1 of lot L9a-1 (`spec/lots/L9a-1.md`): `Fail::CmdLimit` in `kernel/src/fiber.rs`, the full `grep` core with `egrep` and `fgrep` in `kernel/src/cmd/grep.rs`, and the S1 native unit, parity, coverage, limits, security, and fuzz tests.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/grep.rs`, `kernel/src/cmd/mod.rs`, `kernel/src/fiber.rs`, `test/**`, and `BRANCH.md`.
- Make-only workflow; branch work in worktree `tmp/l9a1-s1`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python, zero recursion, zero `unsafe` outside `mem`/`bindings`, zero new crates. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/grep.rs`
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
  - `docker-compose*.yml`
  - `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/glob/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm worktree `tmp/l9a1-s1` and `harness check scope`.
  - [ ] Confirm scope boundaries (no scope exceptions needed in S1).
- [ ] **Lot 1 — Fail::CmdLimit and grep/egrep/fgrep core**
  - [ ] Add `Fail::CmdLimit { text: KBytes, limit: &'static str }` and its `is_limit` / `end_fail` arms in `kernel/src/fiber.rs`.
  - [ ] Rewrite `kernel/src/cmd/grep.rs` for `grep`, `egrep`, `fgrep`, 21-flag table, option scan, pattern list, modes, outputs, limits, prefilter, and resumable `VfsAccess`.
  - [ ] Update `COVERAGE_FEATURES.len()` assertion in `kernel/src/cmd/mod.rs` (+20).
- [ ] **Lot 2 — Native and JS verification**
  - [ ] Add native unit and resumption tests in `kernel/src/cmd/grep.rs`.
  - [ ] Update registry and coverage assertions in `test/l2.test.mjs`, `test/l1b-exec.test.mjs`, `test/la1-shell.test.mjs`.
  - [ ] Add `test/parity/l9a1.test.mjs`, `test/l9a1-coverage.test.mjs`, `test/l9a1-limits.test.mjs`, `test/l9a1-security.test.mjs`, `test/l9a1-fuzz.test.mjs`.
  - [ ] Verify targeted `cargo test`, `make build`, targeted `node --test`, 17-page snapshot, WASM sizes, and `echo hi` Liftoff bytecode <= 96 000 B.
