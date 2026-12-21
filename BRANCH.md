# Feat: grep context options (-A, -B, -C)

## Objective
Implement `grep -A`, `-B`, and `-C` context options matching `just-bash 3.6.0` (with GNU `P-L9a1-7` for selected lines inside trailing context), add unit tests and parity tests (`l9a1-s2` context subset and `grep-ctx` edge cases).

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/grep.rs`, `test/parity/l9a1-s2.test.mjs`, `test/parity/grep-ctx.test.mjs`, and `test/cases/grep-ctx/**`.
- Local clone commit workflow; commits <= 150 changed lines; no AI/agent attribution.
- Zero Python. Zero `unsafe` outside `kernel/src/mem` and `kernel/src/glue`. All new text in English.
- Do not modify `size-budget.json` or `.track/`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/grep.rs`
  - `test/parity/l9a1-s2.test.mjs`
  - `test/parity/grep-ctx.test.mjs`
  - `test/cases/grep-ctx/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: none
- conductor/owner: none

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/grep-ctx` and branch `feat/grep-context`.
  - [x] Confirm scope boundaries and oracle behavior via black-box probes.
- [ ] **Lot 1 — Implementation & unit tests**
  - [ ] Parse `-A`, `-B`, `-C` (attached and separate forms) in `kernel/src/cmd/grep.rs`.
  - [ ] Emit leading/trailing context lines, `--` group separator, overlapping windows, `-m`/`-o`/`-n`/`-v`/`-r`/multi-file handling.
  - [ ] Add kernel unit tests with zero R4 panic-site delta.
- [ ] **Lot 2 — Parity tests**
  - [ ] Add `test/parity/l9a1-s2.test.mjs` for `s2-01..05,19` (`P-L9a1-7` asserted directly).
  - [ ] Add `test/cases/grep-ctx/` (oracle-recorded) and `test/parity/grep-ctx.test.mjs`.
- [ ] **Lot 3 — Final validation & bundle**
  - [ ] Run `cargo test -p sentropic-bash-kernel`, `node tools/build.mjs`, `node tools/run-tests.mjs parity`, and `node tools/size-gate.mjs` checks.
  - [ ] Remove `BRANCH.md` in final commit; produce `tmp/lane.bundle` and `tmp/REPORT.md`.
