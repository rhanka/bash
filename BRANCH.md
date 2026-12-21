# Fix: PR 380 round-3 review findings (B1-B4)

## Objective
Fix or document blocking findings B1-B4 from PR #380 round-3 review
(`review-380-r3.out.md`), update `spec/lots/JQB.md`, and add one test per
finding.

## Scope / Guardrails
- Work only in `/home/antoinefa/src/bash/tmp/fix-380c` (commits in `tmp/lane-clone`).
- Zero Python, no Docker, no `/tmp`, no push, no PR, no stash, no rebase.
- No AI/agent attribution; author/committer `Fabien Antoine <fabien.antoine@m4x.org>`.
- Each commit <= 150 changed lines; PR <= 1,000 changed lines excluding `BRANCH.md`.
- Keep size-gate rule counts within ceilings; do not edit `size-budget.json`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/eval/builtins/re_stream.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/search.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/tests.rs`
  - `spec/lots/JQB.md`
  - `DIVERGENCES.md`
  - `test/cases/jqb2/**`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
- **Conditional Paths**:
  - `kernel/src/regex/**` (only if required for B3, with explicit note)

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & reproduction**
  - [ ] Confirm `origin/main` is merged (`40dd41ba44`).
  - [ ] Build baseline kernel, record core gzip and R4 count, reproduce B1-B4.
- [ ] **Lot 1 — Code fixes & divergences**
  - [ ] B1: fix `re_splits` zero-width non-EOF matches.
  - [ ] B2: expand `${name}` named-capture refs in `expand_repl`.
  - [ ] B3: align or record `scan` repeated empty group divergence.
  - [ ] B4: fix `index("")` on empty string in `search_op`.
- [ ] **Lot 2 — Docs & tests**
  - [ ] Update `spec/lots/JQB.md` lines 115-116.
  - [ ] Add one test per finding (unit + `jqb2` parity case).
- [ ] **Lot 3 — Final validation & bundle**
  - [ ] `cargo test -p sentropic-bash-kernel`, `node tools/build.mjs`, `node --test test/parity/jqb*.test.mjs`, `size-gate` rule counts.
  - [ ] Remove `BRANCH.md` in last commit, create and verify `tmp/lane.bundle`, write `tmp/REPORT-fix.md`.
