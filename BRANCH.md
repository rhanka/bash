# Perf: Gate L2 restore by moving the agent slice to `@sentropic/bash/agent`

## Objective
- Apply the owner decision of 04/12: `Bash.forAgent` and `bash.analyze` move to a separate entry,
  `@sentropic/bash/agent` (Node and browser), with its own measured budget. The default entry keeps the
  unchanged Gate L2 budgets (B_cold <= 58,000, B_total <= 75,000, T <= 110,000, M1 <= 25 ms) and no
  longer ships agent or analysis code in its closure.

## Scope / Guardrails
- Scope limited to the host facade split, its bundler and package wiring, the LA1 tests and adapter,
  the Gate L2 measure tool, `plan/reports/GATE_L2.md` and `spec/lots/LA1.md` section 5.
- Branch work in worktree `tmp/gate-l2`; commits of 150 changed lines or fewer (BRANCH.md excepted).
- No AI or agent attribution; zero Python; no Docker; all new text in English.
- No budget is relaxed. The M1 lot is out of scope: if M1 still misses, report its breakdown only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `host/agent.js`
  - `host/agent-browser.js`
  - `host/core/agent.js`
  - `host/core/agent-api.js`
  - `host/core/analysis.js`
  - `host/core/facade.js`
  - `host/core/driver.js`
  - `host/core/abi/binding.js`
  - `tools/bundle.mjs`
  - `tools/build.mjs`
  - `tools/measure-l2.mjs`
  - `types/agent.d.ts`
  - `types/agent-browser.d.ts`
  - `types/core.d.ts`
  - `types/index.d.ts`
  - `test/la1-analysis.test.mjs`
  - `test/la1-host.test.mjs`
  - `test/la1-workspace.test.mjs`
  - `test/la1-shell.test.mjs`
  - `test/entries.test.mjs`
  - `test/pack.test.mjs`
  - `test/measure-l2.test.mjs`
  - `test/bundle-flatten.test.mjs`
  - `test/fixtures/consumer/**`
  - `harness/parity/la1-adapter.mjs`
  - `plan/reports/GATE_L2.md`
  - `spec/lots/LA1.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json` (except under BR42-EX1)
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Any other versioned path, including `kernel/**`, `wit/**` and `packages/**`.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- **BR42-EX1** — `package.json`: add the `./agent` and `./agent/browser` exports and the three shipped
  agent files to `files`. Reason: the owner decision of 04/12 requires a separate public import.
  Impact: package surface only; `dependencies` stays empty. Rollback: revert the export and `files`
  entries together with the entry files.
- **attention** — Gate L2 stays No-go after the split: `B_cold` 62,478 > 58,000 (−4,478, non-agent growth
  since GO) and `M1` 28.0 ms > 25 ms (new +0.78, first exec +2.81 against GO). The M1 lot was not started.
  `T`, `N` and `Z_total` count the default entries only; the owner validated this scope and the agent
  budgets (A_cold 14,200, Z_agent 6,100, A_total 14,400, MA1 48.3 ms) on 04/12 (`plan/reports/GATE_L2.md`).
- Generated files: `dist/**` and `packages/bash-jco/dist/**` are build outputs (git-ignored); none is
  committed.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Declare this BRANCH.md; `git config core.hooksPath .githooks`.
- [x] **Lot 1 — Agent entry split**
  - [x] Private hooks in the default closure (facade state, guarded binding entry, driver preflight).
  - [x] Agent code in `host/core/agent.js` + `host/core/analysis.js`; entries `host/agent.js`,
        `host/agent-browser.js`; bundler, build, package exports, types, consumer fixture.
  - [x] LA1 tests and `harness/parity/la1-adapter.mjs` import the new entry; 15/15 LA1 replay.
- [x] **Lot 2 — Measures**
  - [x] `tools/measure-l2.mjs`: default measures unchanged; separate agent measures.
  - [x] Matched interleaved rounds against GO `20dbf9d`, with load.
- [x] **Lot 3 — Reports**
  - [x] `plan/reports/GATE_L2.md`: #23 provenance, clean table, provisional agent budgets, unverified.
  - [x] `spec/lots/LA1.md` section 5 entry note.
- [ ] **Lot N — Final validation**
  - [ ] `make check` green: 685/695 pass, 9 TODO, 1 fail (the local Gate L2 verdict test, No-go).
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
