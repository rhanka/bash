# Branch `ci/pin-node-22.22.1`

Pin GitHub Actions `setup-node` to `node-version: 22.22.1` (matching the local reference runtime / `zlib 1.3.1` / `Brotli 1.2.0`) so `test/size-inventory.test.mjs` enforces exact `gzip` and `br` byte pins in CI as well as locally (per `swarm` request, 2026-12-28T16:40:26Z).

**Base** `origin/main` at `9c68190cfa2e19e30a2fab2cda4d224218cb309d`

## Scope boundaries

- **Allowed Paths** — `BRANCH.md`, `.github/actions/wasm-build/action.yml`, and `.github/workflows/publish-npm.yml`.
- **Forbidden Paths** — `.track/**`, `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`, `kernel/**`, `host/**`, `tools/**`, `test/**`, `size-budget.json`, and all other paths outside the allowlist.
- **Conditional Paths** — none.

## Exceptions

- **BR443-EX1** — `.github/workflows/publish-npm.yml`: pin `node-version: 22.22.1` (from `22`) so release builds and CI share the exact same Node / zlib / Brotli versions. Rollback: revert `22.22.1` to `22`.
