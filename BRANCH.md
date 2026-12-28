# Branch `build/lazy-closures`

Bundles **Lot 3a** (`aef9b757c8`) and **Lot 3b** (`756dddd997`) from `PLAN-BROWSER-LAZY-OPT.md` into a single `0/0/0` shipped-delta PR (both independently reviewed `APPROVE` by `muse-wonder-full-1.0` `max`, zero overlap with `tools/build.mjs`, `kernel/**`, `host/**`, or npm package):

- **Lot 3a**: exact byte-for-byte non-debug section equality & deterministic function map recovery (`tools/wasm-sections.mjs`, `tools/lazy/names.mjs`, `tools/lazy/stage.mjs`, `test/lazy/names.test.mjs`).
- **Lot 3b**: pure-JS Wasm instruction decoder, conservative SCC/hoisting closure engine, `groups.json` (`m-jq`/`m-yq`), and deterministic `groups.txt` formatter (`tools/lazy/decode.mjs`, `tools/lazy/graph.mjs`, `tools/lazy/groups.mjs`, `tools/lazy/groups.json`, `test/lazy/graph.test.mjs`).

**Base** `origin/main` at `1b883d18127abc9cb04694cc9cd0d4c28dd6941d`

## Scope boundaries

- **Allowed Paths** — `BRANCH.md`, `tools/wasm-sections.mjs`, `tools/lazy/names.mjs`, `tools/lazy/stage.mjs`, `tools/lazy/decode.mjs`, `tools/lazy/graph.mjs`, `tools/lazy/groups.mjs`, `tools/lazy/groups.json`, `test/lazy/names.test.mjs`, and `test/lazy/graph.test.mjs`.
- **Forbidden Paths** — `.track/**`, `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`, `tools/build.mjs`, `tools/pins.json`, `tools/components.json`, `tools/size-gate.mjs`, `size-budget.json`, `kernel/**`, `host/**`, `bench/**`, `tmp/refs/**`, `tmp/bench-engines/**`, `node_modules/**`, and all other paths outside the allowlist.
- **Conditional Paths** — none.

Zero shipped-artifact delta (`0/0/0`).
