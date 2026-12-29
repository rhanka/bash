# Feature | Browser Lazy Opt Lot 7

Implement the Node pilot harness and isolated browser fixture templates for the jq/yq profile.

## Scope and guardrails

- Branch `feat/lazy-pilot-harness` is based on `feat/lazy-node-pack` at `1677d088c5` in `tmp/lazy-lot7-pilot`.
- Add deterministic paired timing helpers, a recorded-evidence gate, a loopback HTTP asset server, and a Node CI fixture mode.
- The Vite templates exercise the installed browser package from the page and a module worker. Future browser CI will install dev-only Vite and pinned Chrome for Testing in isolation outside the root package.
- Keep work in this worktree. Use Node built-ins, zero third-party runtime dependencies, and English text. Local installs, browser downloads, toolchain commands, commits, and pushes are outside this task.

## Allowed Paths

- `BRANCH.md`
- `tools/lazy/timing.mjs`
- `tools/lazy/server.mjs`
- `tools/lazy/pilot.mjs`
- `tools/lazy/ci.mjs` (add `--mode=pilot-fixture`)
- `tools/lazy/vite/index.html`
- `tools/lazy/vite/main.js`
- `tools/lazy/vite/worker.js`
- `tools/lazy/vite/vite.config.mjs`
- `test/lazy/pilot.test.mjs`
- `tmp/REPORT-lazy-lot7.md` (ignored local report)

## Forbidden Paths

All other paths, including `kernel/`, `wit/`, `host/`, `package.json`, `size-budget.json`, `.github/workflows/`, and the existing `test/lazy/*.test.mjs` files.

## Conditional Paths

None.

## Evidence format

Run `node tools/lazy/pilot.mjs --profile jq-yq --gate --evidence <path>` with a JSON object containing:

- `browserVersion`, `buildSha`, integer `seed`, and `engine: "chromium"`.
- `instrumentationAbsent` and `defaultReleaseUnchanged`, both true.
- `runs`, exactly three records. Each run records `skippedWorkers`, `timeouts`, and `nonzeroSubprocesses` as zero, and `validControl` and `oracleMatches` as true.
- Each run's `cohorts` contains `installedRepeat`, `compiledFreshStore`, `warmHttpNewRealm`, and `cold4g`. Each has `jq` and `yq` entries with `control` and `pilot` arrays of 30 timings in milliseconds. Incremental p95 is the pilot cohort p95 minus the control cohort p95.
- Each run's `sizes` contains `control` and `pilot` graph measurements. Each has `gzip` and `brotli` entries with integer `eagerBytes` and `totalBytes`. The control sizes come from the release build.

## Verification

Run `node --test --test-concurrency=2 test/lazy/pilot.test.mjs` only when `free -m` reports more than 8000 MB available.
