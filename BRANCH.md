# build: SZ-0b bench job (BR76)

## Objective
Land the SZ-0b slice: a CI-only speed bench (`bench.yml`) that runs M1, M1c, M2 and M3a for our packed build, the base build and pinned just-bash 3.6.0, plus the three-part speed rule, the M2/M1b harness and the reference file sizes (SZ.md §8.3, §9 row SZ-0b, G-0).

## Scope / Guardrails
- Scope limited to `bench/**`, `.github/workflows/bench.yml`, the `Makefile` bench guard, and `test/sz-0b-*.test.mjs`.
- Make-only workflow; branch work in worktree `tmp/sz-0b`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- `make bench` refuses outside CI; no benchmark ever runs off a GitHub-hosted runner.
- Clean room: tools call the reference public API and measure file sizes only; nobody reads fetched reference sources.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `bench/**`
  - `test/sz-0b-*.test.mjs`
  - `tmp/sz-0b-report.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tools/pins.json` (not touched: the reference pin lives in `bench/pins.json` so G8 keeps judging `tools/pins.json` unchanged)
  - `tools/**` (not touched: `tools/measure-l2.mjs` is imported, never edited)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR76-EX1` (forbidden `.github/workflows/bench.yml`, new file): SZ-0b deliverable; the speed gate has no other home. Impact: new CI job only, no local effect. Rollback: delete the file.
- `BR76-EX2` (forbidden `Makefile`, bench target): the owner forbids benchmarks off CI (SZ §8.1), so `make bench` must refuse locally. Impact: local `make bench` exits 1; CI path unchanged apart from calling `bench/run.mjs`. Rollback: restore the previous two-line target.
- `BR76-EX3` (new root `CODEOWNERS`, outside the allowed paths): OD13 requires owner review on the §8.1 protected paths; GitHub enforces it only via CODEOWNERS. Impact: review request only, no CI effect. Rollback: delete the file.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `BR76-FIX2` (Room 2: reference needs its dep tree; npm cache here holds only the just-bash packument, so no offline pin): CI installs the reference online with `npm ci` from `bench/ref-consumer/package-lock.json`; the first run generates it (`npm install --package-lock-only`) and uploads it with the `sz-0b-baseline` artifact. Follow-up: owner/conductor commits it to `bench/ref-consumer/` after the first green run. Rollback: delete `bench/ref-consumer/`.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm worktree `tmp/sz-0b` and scope boundaries with `BR76-EX1`/`BR76-EX2` declared above.
- [ ] **Lot 1 — Bench job and speed rule**
  - [ ] `bench/pins.json`, `bench/fetch-engines.mjs`, `bench/workloads.mjs`, `bench/speed-gate.mjs`, `bench/run.mjs`, `bench/browser-metrics.mjs`, `bench.yml`, Makefile guard.
  - [ ] Lot gate: `node --test` on the new test files only (no `make check`, no benchmark on this machine).
- [ ] **Lot N — Final validation**
  - [ ] Line count at or under 900 changed lines; `tmp/sz-0b-report.md` with the commit plan (BRANCH.md first, each commit at most 150 lines).
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
