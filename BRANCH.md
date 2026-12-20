# Fix: Match shipped trap parse-error diagnostics in bc2

## Objective
Match shipped exactly (stdout, stderr, exit status, effects) for trap action strings that fail to parse in bc2 (`EXIT`, `ERR`, and any other trap bc2 admits), or reject unmatchable cases conservatively at compile time with zero effects.

## Scope / Guardrails
- Scope limited to bc2 trap diagnostics/pre-validation and its tests.
- Work in `tmp/lane-clone` on branch `fix/bc2-trap-diag`.
- Commits <= 150 changed lines; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Never use `unsafe` in kernel files outside `kernel/src/mem` and `kernel/src/glue`.
- Shipped core byte-identical.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2/traps*.rs`
  - `kernel/src/fiber/bc2/*tests*.rs`
  - `test/szbc2-s6c*.mjs`
  - `test/cases/szbc2-s6c/*`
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

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm branch `fix/bc2-trap-diag` and scope boundaries.
  - [x] Record baseline R4 panic-site count (3,593).
- [ ] **Lot 1 — Reproduce & fix trap parse-error divergences**
  - [ ] Probe shipped vs candidate across unparsable trap actions (parser, lexer, deferred syntax) with effects before, for EXIT/ERR and nested traps.
  - [ ] Update `kernel/src/fiber/bc2/traps*.rs` with the smallest fix matching shipped or pre-effect compile-time rejection.
- [ ] **Lot 2 — Differential & Rust tests**
  - [ ] Add Rust tests and differential rows (fuel 1/7/4096/max) for unparsable trap actions with an effect before.
- [ ] **Lot 3 — Final validation**
  - [ ] `cargo test -p sentropic-bash-kernel --lib` (default and `--features test-commands`).
  - [ ] Build shipped & candidate cores, verify shipped byte-identity and core gzip delta.
  - [ ] Run `test/l1b-exec.test.mjs`, `test/l2.test.mjs`, `test/size-gate.test.mjs`, `test/szbc2-s6c.test.mjs`, parity tests.
  - [ ] Remove `BRANCH.md` in the last commit; write `tmp/lane.bundle` and `tmp/REPORT.md`.
