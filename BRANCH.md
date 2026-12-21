# Fix: PR #380 round-2 jq regex review findings (B4-B8)

## Objective
Address the five round-2 review findings on PR #380 (`feat/jq-builtins-2b`): B4 (stacked quantifiers), B5 (`\p{...}` property escapes), B6 (quantified anchors), B7 (`capture` with `"g"` flag), and B8 (`(?<1a>x)` invalid capture name per-builtin failure paths).

## Scope / Guardrails
- Worktree: `tmp/fix-380b`, commits in `tmp/lane-clone`, bundle to `tmp/lane.bundle`.
- Atomic commits <= 150 changed lines (merge commits excepted), English messages, zero AI attribution.
- Zero Python. Clean-room oracle probing only via adapter execution.
- Shared cargo target `/home/antoinefa/src/bash/tmp/cargo-target` only; one heavy compile at a time.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/**`
  - `kernel/src/regex/**`
  - `DIVERGENCES.md`
  - `spec/lots/JQB.md`
  - `test/cases/jqb2/**`
  - `test/parity/exclusions.json`
  - `test/parity/jqb2.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- conductor: round-2 review at `tmp/conductor/web/review-380-r2.out.md` (B4-B8).

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & merge**
  - [x] Re-add `BRANCH.md`
  - [ ] Merge `origin/main` into `feat/jq-builtins-2b`
- [ ] **Lot 1 — Address B4, B5, B6, B7, B8**
  - [ ] Probe oracle adapter on B4-B8 exact inputs and outputs
  - [ ] Decide B4/B6 (record vs trivial fix), B5 (implement if <= ~150 lines with existing kernel data else clear compile error + record), B7 (record, keep jq manual behaviour), B8 (match oracle per-builtin behaviour)
  - [ ] Add one test per finding
- [ ] **Lot 2 — Verification & delivery**
  - [ ] `cargo test -p sentropic-bash-kernel`
  - [ ] `node tools/build.mjs`
  - [ ] `node --test test/parity/jqb1.test.mjs test/parity/jqb2.test.mjs test/unsafe.test.mjs`
  - [ ] `node tools/size-gate.mjs` per `namedBuild` recipe
  - [ ] Remove `BRANCH.md` in last commit, create `tmp/lane.bundle`, write `tmp/REPORT-fix.md`
