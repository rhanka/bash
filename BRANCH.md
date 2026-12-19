# CI-tooling fix: noise-robust breach-row and absolute-target checks in the B2 speed judge

## Objective
Make the bench job's B2 judge (bench/b2.mjs, bench/speed-gate.mjs) robust to runner noise on
"open breach" rows and on absolute-target rows, without weakening any cap vs just-bash:
(a) when the shipped kernel artifacts (kernel.core.wasm + the JS host files under dist/js) are
byte-identical between base and PR, a breach row cannot fail on a pure timing delta — it is
reported as noise; (b) otherwise a breach-row regression must exceed a noise margin derived from
the measured spread of the samples already collected (max of a 5% fixed floor and the larger of
the two runs' relative spread, clamped to a hard 10% ceiling so a noisy run can never excuse an
arbitrarily large regression), stated in the output. Every cap vs just-bash (ratioCap, absolute,
FLOOR, OPEN_BREACH_CEILING) is unchanged.

## Scope / Guardrails
- Scope limited to the bench CI tooling (judge + runner + their tests). No kernel, host or
  tools change; no benchmark series, no full `make check`.
- Work happens in the `tmp/bench-noise` worktree; commits are made in the local clone
  `tmp/lane-clone` and delivered as the bundle `tmp/lane.bundle`.
- No AI/agent attribution anywhere (hook + CI enforce it). Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `bench/**`
  - `test/*bench*`
  - `test/*speed*`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.github/actions/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`
  - `host/**`
  - `tools/**`
  - `spec/**`, `rules/**`, `harness/**`, `plan/**`, `packages/**`, `probe/**`, `proto/**`, `types/**`, `wit/**`
  - `size-budget.json`, `Cargo.toml`, `Cargo.lock`
  - any `tmp/**` content is git-ignored lane scratch, never committed
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/bench-noise` on branch `fix/bench-breach-noise` from origin/main.
  - [x] Scope boundaries declared above; no exception needed.
- [ ] **Lot 1 — Judge: noise margin + byte-identical rule (bench/speed-gate.mjs)**
  - [ ] `relSpread` / `noiseMarginRel` / margin-aware `isOpenBreachExcess`; `identical` rule in
        `decideMetric`; `noise` verdict collected by `decideSpeed`.
  - [ ] Unit tests: byte-identical noise passes, +20% regression still fails, spread-based margin.
- [ ] **Lot 2 — Runner: artifact digest + row spreads (bench/run.mjs, bench/b1.mjs)**
  - [ ] `shippedArtifactDigest`, `artifactsIdentical`, rows carry `identical` + sample spreads,
        summary states identity, noise rows and margins.
  - [ ] Tests for the digest, the row fields and the rendered output.
- [ ] **Lot 3 — Final validation**
  - [ ] `node --test test/sz-0b-speed-gate.test.mjs test/bench-workload-gate.test.mjs test/sz-0b-bench.test.mjs test/size-gate.test.mjs`
  - [ ] `node tools/build.mjs` builds; size + R4 panic-site delta reported (0: no kernel change).
  - [ ] Commits <= 150 changed lines each, bundle `tmp/lane.bundle`, `tmp/REPORT.md`.
