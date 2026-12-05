# Build: Harden the pinned-tool pipeline

## Objective
Close the four follow-ups left by the PR #56 review: extract only the verified bytes in `fetch-tools`, optimize the `kernel-test` core with the same wasm-opt settings as `kernel`, skip the Binaryen preflight under `--no-wasm-opt`, and validate the `extract` field in `pinsProblem` so gate G8 holds it.

## Scope / Guardrails
- Scope limited to the tooling in `tools/**` and its tests.
- Make-only workflow; branch work in worktree `tmp/ds-tools` on `build/tools-hardening-2`.
- `dependencies` in `package.json` stays empty.
- No Python, no Docker. No network, except re-downloading the already pinned Binaryen 132 release verified by sha256.
- Never read `tmp/refs/` or `tmp/bench-engines/`; never write under `/tmp` (use the worktree `tmp/`).
- Build tools are worktree-local: `SENTROPIC_TOOLS_DIR=$PWD/tmp/tools`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `tools/**`
  - `test/fetch-tools.test.mjs`
  - `test/gates.test.mjs`
  - `test/kt.mjs` (only if the test kernel loader needs it)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/pins.json`
  - `tools/components.json`
- **Exception process**:
  - Declare exception ID `BR01-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

### BR01-EX1 — `tools/components.json`
- **Reason**: item 2 needs the `kernel-test` core to carry the same `wasmOpt` block as `kernel`; the optimizer settings live in this file.
- **Impact**: adds a `wasmOpt` block to the `kernel-test` component only; no other component changes.
- **Rollback**: drop the `wasmOpt` block from `kernel-test`, which restores the unoptimized test core.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/ds-tools` and `harness check branch`.
  - [x] Confirm scope boundaries and declare `BR01-EXn` exceptions if needed.
  - [x] Stage the worktree-local tools (`SENTROPIC_TOOLS_DIR=$PWD/tmp/tools node tools/fetch-tools.mjs`).
- [x] **Lot 1 — Verified extraction**
  - [x] `fetch-tools` extracts from the verified in-memory buffer (tar on stdin), not from a re-read file.
  - [x] Keep the `extract` member list, the `-*` and `..` refusal, the symlink and non-regular checks.
  - [x] Tests: a member altered between hash and extraction is not what gets written.
- [x] **Lot 2 — Optimized test kernel**
  - [x] Apply the `kernel` `wasmOpt.args` to the `kernel-test` core in `tools/build.mjs`.
  - [x] Confirm the test-only exports survive wasm-opt; report any that do not.
- [x] **Lot 3 — Preflight and pin validation**
  - [x] Skip the Binaryen preflight when `--no-wasm-opt` is set.
  - [x] `pinsProblem` validates `extract`: string array, no leading `-`, no `..`, relative paths.
- [ ] **Lot 4 — Final validation**
  - [ ] `make check` green (after `uptime` load gate), `harness check scope` passing.
  - [ ] Delete `target/`.
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
