# Branch `build/lazy-tools-1-b0-c0`

Bundles three independently reviewed (`APPROVE` by `gemini-4-neon-high`) pure-tooling `0/0/0` shipped-delta lots from `PLAN-BROWSER-LAZY-OPT.md` into a single CI pass (per `swarm` Option A, 2026-12-28T15:28:36Z):

- **Lot 1** (`build/verify-wasm-split`, `a026e50bb2`): opt-in `--with-wasm-split` verification for the pinned Binaryen 132 archive.
- **Lot B0** (`chore/size-inventory`, `a63c10c7cc`): deterministic pure-Node help & coverage inventory freezer.
- **Lot C0** (`build/strip-panic-relocs-features`, `e921a6b8eb`): feature-aware `return_call`/`return_call_indirect` and extended-const hardening for `tools/strip-panic-relocs.mjs`.

**Base** `origin/main` at `06ca847161e45ebf5ab2ea3da38be34458fd15a8`

## Scope boundaries

- **Allowed Paths** — `BRANCH.md`, `tools/lib.mjs`, `tools/fetch-tools.mjs`, `test/fetch-tools.test.mjs`, `tools/size-trials/inventory.mjs`, `test/size-inventory.test.mjs`, `tools/strip-panic-relocs.mjs`, and `test/strip-panic-relocs.test.mjs`.
- **Forbidden Paths** — `.track/**`, `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`, `tools/pins.json`, `tools/build.mjs`, `tools/components.json`, `tools/size-gate.mjs`, `size-budget.json`, `kernel/**`, `host/**`, `bench/**`, `tmp/refs/**`, `tmp/bench-engines/**`, `node_modules/**`, and all other paths outside the allowlist.
- **Conditional Paths** — none.

All three lots have zero overlap in source/test files and zero shipped-artifact delta (`0/0/0`).
