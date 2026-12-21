# Fix: Address PR #380 round-1 review findings (B1, B2, B3)

## Objective
Merge `origin/main` onto `feat/jq-builtins-2b` and resolve PR #380 round-1 review
findings B1 (`sub`/`gsub` multi-digit and out-of-range capture references), B2
(`sub`/`gsub` backslash escape handling), and B3 (`implode` error wording for
non-string, non-numeric elements).

## Scope / Guardrails
- Scope limited to `re_stream.rs`, `fmt_seq.rs`, `tests.rs`, `spec/lots/JQB.md`,
  `test/cases/jqb2/**`, and `BRANCH.md`.
- Commits in `tmp/lane-clone` authored as Fabien Antoine; no AI/agent attribution.
- Zero Python. All new text in English. Shared cargo target only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/eval/builtins.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/**`
  - `kernel/src/regex/mod.rs`
  - `spec/lots/JQB.md`
  - `DIVERGENCES.md`
  - `test/cases/jqb2/**`
  - `test/parity/jqb2.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/jq_core/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & merge**
  - [x] Create `tmp/lane-clone` with shared cargo target symlinks.
  - [ ] Merge `origin/main` onto `feat/jq-builtins-2b`.
  - [ ] Measure `origin/main` and pre-fix core wasm gzip sizes.
- [ ] **Lot 1 — Fix B1, B2, B3 + tests + docs**
  - [ ] Fix `expand_repl` in `re_stream.rs` for B1 and B2.
  - [ ] Fix `implode_val` error wording in `fmt_seq.rs` for B3.
  - [ ] Update `spec/lots/JQB.md` PR 2 edge semantics.
  - [ ] Add parity and kernel tests for B1, B2, B3 and re-record snapshots.
- [ ] **Lot 2 — Final validation**
  - [ ] Run `cargo test -p sentropic-bash-kernel`, `node tools/build.mjs`, `node --test test/parity/jqb*.test.mjs`, and `node tools/size-gate.mjs` rules.
  - [ ] Verify diff <= 1,000 changed lines excluding `BRANCH.md`.
  - [ ] Remove `BRANCH.md` in the final commit, write `tmp/lane.bundle` and `tmp/REPORT-fix.md`, delete `tmp/lane-clone`.
