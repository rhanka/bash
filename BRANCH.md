# Build: Recover the exact optimized map

- **Branch** `build/lazy-names-map`
- **Base** `origin/main` at `1b883d1812`
- **License** Apache-2.0

## Objective

Recover the final function identities from a named attribution twin after proving byte equality for every non-debug section. Produce short labels for the staged splitter input and keep the shipped artifact delta at `0/0/0`.

## Scope / Guardrails

- Worktree `tmp/lazy-lot3a-names`.
- Keep the default build, `K1`, G1–G8, ABI and jco staging unchanged.
- Use Node built-ins and in-memory Wasm fixtures. Keep candidate output and the local report under the worktree's ignored `tmp/`.
- Local implementation and verification only. Use English for code and documentation.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths**
  - `BRANCH.md`
  - `tools/build.mjs`
  - `tools/wasm-sections.mjs`
  - `tools/lazy/stage.mjs`
  - `tools/lazy/names.mjs`
  - `test/lazy/names.test.mjs`
- **Forbidden Paths**
  - `kernel/**`, `host/**`, `.github/workflows/**`, `tools/pins.json`, `tools/components.json`, `tools/size-gate.mjs`, `size-budget.json`, `package.json`, `.track/**`, `Makefile`, `LICENSE`, `.githooks/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`
  - All other tracked paths outside the allowlist.
- **Conditional Paths**
  - None.
- **Exception process**
  - Record an approved `BRxx-EXn` scope exception in the feedback loop with its reason, impact and rollback strategy before touching any path outside the allowlist.

## Feedback Loop

No scope exceptions.

## Plan / Todo (lot-based)

- [x] Confirm Lot 3a base and path boundaries.
- [x] Recover final function names and short labels after exact section comparison.
- [x] Isolate staging and manifest writes under the worktree's `tmp/`.
- [x] Verify syntax, synthetic Wasm fixtures, whitespace and worktree status.
