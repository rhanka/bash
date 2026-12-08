# feat: SZ-0a size budget and gate

## Objective
Add the SZ size gate in force: `size-budget.json`, `tools/size-gate.mjs`, the named
build, the summary table, the ratchet, and the raise and base-commit rules (spec/lots/SZ.md
§8.1, §8.2, §9 row SZ-0a, G-0). The gate runs inside `make check` and therefore in CI.

## Scope / Guardrails
- Scope limited to the size gate and its tests.
- Make-only workflow; branch work in worktree `tmp/sz-0a`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Zero new dependency (`dependencies` stays empty; no `devDependencies` added).

## Threat model (owner decision 07/12)
The size gate guards against ERRORS, not FRAUD: it must reliably catch accidental size growth and rule regressions. A PR crafted to tamper with the gate through build hooks (`kernel/build.rs`, `kernel/Cargo.toml`, `.cargo/**`, `tools/build.mjs` rewriting `tmp/` or `dist/`) is out of scope and is covered by owner CODEOWNERS review of the protected paths (`tools/**`, `.cargo/**`, `kernel/Cargo.toml`, `kernel/build.rs`); the gate runs base-copy judges over the PR tree as data but claims no CI job isolation against a hostile build.

## Simplified model (conductor decision, fix5; amended fix6)
The gate no longer carries headroom or a ratchet failure: every budgeted node must satisfy PR gz ≤ base gz on the same runner with no tolerance, except a node authorized by a Track decision consumed in that same PR as `budget.raise = {decision, node, bytes}` where the decision (owner actor, last event wins, go outcome, selected option equal to bytes) resolves from the base `.track`, `bytes` propagates up the budget DAG so the node and every derived ancestor of it may grow by at most `bytes` with its cap raised by at most `bytes`, and the decision is appended to `raiseHistory` once; a record whose decision the base `raiseHistory` already carries is consumed and ignored, and only a new record is validated. The ratchet only prints suggested lower caps; a shipping family flips from unbuilt to built with its cap set to the measured gz (no headroom), its growth on the derived ancestors allowed without a decision within their caps, and a null base gz counting as a new node.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `tools/wasm-sections.mjs`
  - `test/size-gate.test.mjs`
  - `BRANCH.md`
  - `tmp/sz-0a-report.md`
  - `tmp/REPORT-fix4.md`
  - `tmp/REPORT-fix5.md`
  - `CODEOWNERS` (BR77-EX3)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - *(none)*
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR77-EX1` (Makefile, forbidden path): add a `size` target that builds the
  names-preserving kernel core and runs `node tools/size-gate.mjs`, and wire it into
  `check` after `build` so the gate runs in `make check` and in CI (which runs
  `make check`). Reason: SZ.md §8.2 requires the size job inside `make check`.
  Impact: `check` fails on any cap breach, ratchet due, raise violation, or rule-count
  regression. Rollback: drop the `size` dependency from `check`.
- `BR77-EX2` (Makefile + `.github/workflows/check.yml`, forbidden): run the gate
  from base-commit judges (`tmp/size-base` worktree, base built on the same
  runner, base `size-gate.mjs` with `--base-root/--pr-root`); missing judges fail
  closed. One-time `--allow-g0-bootstrap` is logged, removed after G-0. The
  duplicate explicit gate step in `check.yml` is removed because `make check`
  already runs it (single named-core build). Reason: SZ §8.1. Rollback: revert
  to the PR-tree gate.
- `BR77-EX3` (CODEOWNERS, conditional): extend CODEOWNERS to `tools/**`,
  `.cargo/**`, `kernel/Cargo.toml` and `kernel/build.rs` per the owner threat
  model (errors, not fraud: build-hook tampering is covered by owner review,
  not by job isolation). Reason: owner decision 07/12 22:55. Impact: build-hook
  edits need owner review. Rollback: drop the four CODEOWNERS lines.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/sz-0a` and branch `build/sz-0a`.
  - [x] Declare `BR77-EX1` for the Makefile `size` target.
- [ ] **Lot 1 — Budget and gate**
  - [ ] `size-budget.json` with the §2 tree, base-commit caps, rule ceilings, classes.
  - [ ] `tools/wasm-sections.mjs` (adapted section/function-name parser, node built-ins).
  - [ ] `tools/size-gate.mjs`: measure, summary table, caps, ratchet, raise, base-commit.
  - [ ] Makefile `size` target wired into `check` (BR77-EX1).
  - [ ] Lot gate: `make commit` per-commit limits; no AI attribution.
- [ ] **Lot 2 — Tests**
  - [ ] `test/size-gate.test.mjs` (node:test), incl. a cap-breach failure case.
  - [ ] `node --test` on the new test file.
- [x] **Fix lane (review B1–B5)** — base judges fail closed; structure pinned;
  raises via base Track decisions (single-use, exact bytes); §8.2 projection
  (larger of share/mean, three states, share table); totals count unbuilt+reserve
  at caps; §2 identity (176,000/87,500) validated.
- **CI choice.** Same-runner comparison (base and PR built on one runner, caps
  are base CI values); no tolerance — caps stay hard, the pinned toolchain keeps
  CI bytes stable. The 69 family names (one short of the §2.3 70) settle at G-0.
- [ ] **Lot N — Final validation**
  - [ ] `make check` (conductor; not run on this machine per lane rules).
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
