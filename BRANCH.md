# Fix: forward nested trap actions to bc2 compile-time pre-validation (review #359 round 1, B1)

## Objective
Resolve blocking finding B1 of review-359-r1: a `trap` registered inside a command substitution, backquotes, process substitution, subshell or nested script bypasses the `traps_pre.rs` compile-time pre-validation because `step_child` forwards `nested_srcs` and `fn_spans` from the child front but not `trap_acts`. Forward `trap_acts` from every child front so every trap action is pre-validated at compile time; match shipped output exactly or reject at compile time with zero effects.

## Scope / Guardrails
- Scope limited to bc2 trap pre-validation forwarding and its tests.
- Work in `tmp/lane-clone` on branch `fix/bc2-trap-diag`.
- Commits <= 150 changed lines; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Never use `unsafe` in kernel files outside `kernel/src/mem` and `kernel/src/glue`.
- Shipped core byte-identical.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2/compile.rs` (B1 fix: `step_child` trap_acts forwarding; review-mandated)
  - `kernel/src/fiber/bc2/traps*.rs`
  - `kernel/src/fiber/bc2/*tests*.rs`
  - `test/szbc2-s6c*.mjs`
  - `test/cases/szbc2-s6c/*`
  - `test/parity/szbc2-s6c*.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.
- **Exception BR359-EX1**: `kernel/src/fiber/bc2/compile.rs` is added to Allowed Paths by conductor decision in the round-1 review task (B1 names `step_child` in that file as the required fix site). Impact: one-line forwarding of `trap_acts` plus its tests. Rollback: revert the commit; the branch remains mergeable without it.

## Feedback Loop
- conductor/owner: round-1 review CHANGES-REQUIRED (B1) — this branch addresses it.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm branch `fix/bc2-trap-diag` and scope boundaries.
  - [x] Record baseline R4 panic-site count (3,593) and core gzip size.
  - [x] Merge `origin/main` (`ef0730a7db`) before delivering.
- [ ] **Lot 1 — B1 fix: forward `trap_acts` from child fronts**
  - [ ] Forward `c.trap_acts` in `step_child` (command substitution, backquotes, process substitution) so `traps_pre.rs` pre-validates every nested trap action.
  - [ ] Lot gate: `cargo test -p sentropic-bash-kernel --lib` (default and `--features test-commands`).
- [ ] **Lot 2 — Differential & Rust tests**
  - [ ] Add Rust tests and differential rows (fuel 1/7/4096/max) for trap actions nested in `$(...)`, backquotes, process substitution and subshells.
- [ ] **Lot 3 — Final validation**
  - [ ] `cargo test -p sentropic-bash-kernel --lib` (default and `--features test-commands`).
  - [ ] Build shipped & candidate cores, verify shipped byte-identity and core gzip delta.
  - [ ] Run `test/l1b-exec.test.mjs`, `test/l2.test.mjs`, `test/size-gate.test.mjs`, `test/szbc2-s6c.test.mjs`, parity tests.
  - [ ] Remove `BRANCH.md` in the last commit; write `tmp/lane.bundle` and `tmp/REPORT-fix.md`.
