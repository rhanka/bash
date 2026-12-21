# feat: sort -c/--check, -o/--output, --help, and attached clusters

## Objective
Implement `sort -c`/`--check`, `-o`/`--output` (including in-place and auto-parents), updated `--help`, and attached `-o` option handling in `kernel/src/cmd/sort.rs`, and enable the 9 deferred `l9a1/s3-*` parity cases (`deferred-c-o-follow-up`).

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/sort.rs` and `test/parity/l9a1-s3.test.mjs` (plus `BRANCH.md` removed before merge).
- Commits in local clone on `feat/sort-check-output` from `5e1553d8b2a`; each commit <= 150 changed lines; no AI attribution.
- Zero Python. All new text in English.
- Keep `S-L9a1-1` collation divergence untouched.
- Do not edit `size-budget.json` or `.track/**`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/sort.rs`
  - `test/parity/l9a1-s3.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/cmd/support/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- None currently.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Clone workspace and reset `feat/sort-check-output` to `5e1553d8b2a`.
  - [ ] Record baseline `kernel.core.wasm` raw/gzip-9 and rule counts (`r1`, `r3`, `r4`, `r5`, `r6`, `r10`).
- [ ] **Lot 1 — Implement `-c`/`--check`, `-o`/`--output`, `--help`, attached `-o`**
  - [ ] Update `SPEC`, `HELP`, option parsing, `Phase::Check`, `Phase::WriteFile` in `kernel/src/cmd/sort.rs`.
  - [ ] Add focused kernel unit tests without new panic sites.
- [ ] **Lot 2 — Enable deferred parity cases**
  - [ ] Remove the 9 `deferred-c-o-follow-up` entries from `test/parity/l9a1-s3.test.mjs`.
- [ ] **Lot 3 — Final validation & bundle**
  - [ ] Run release kernel tests, build, `l9a1-s3` parity tests, `size-gate.mjs` measurements, and `check-attribution.sh`.
  - [ ] Remove `BRANCH.md` in final commit, write and verify `tmp/lane.bundle`, clean up `tmp/lane-clone`, and write `tmp/REPORT.md`.
