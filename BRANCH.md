# Feature | Browser Lazy Opt Lot 6b

Implement synchronous, on-demand Node split loading and strict offline split-package staging and validation.

## Scope and guardrails

- Branch `feat/lazy-node-pack` is based on `feat/lazy-browser-assets` at `94a6694aff` in `tmp/lazy-lot6b-node`.
- The candidate Node loader verifies each local Wasm asset before caching its compiled module. Each store owns its installer and live side instances.
- Stage the root split package allowlist and integrity metadata under the worktree's ignored `tmp/` tree. Keep the default package and entry points on the monolith until Lot 0 promotion.
- When `expectedHashes` is omitted, only split-directory files are integrity-pinned by the manifest. Non-split files are allowlist-checked and subject to package content rules. If supplied, `expectedHashes` must pin every non-split expected file by byte length and SHA-256.
- Use Node built-ins and fixture Wasm bytes. Work stays in this worktree with zero network access, zero third-party runtime dependencies, and English text.

## Allowed Paths

- `BRANCH.md`
- `host/node/split-load.js`
- `tools/lazy/pack.mjs`
- `tools/lazy/validate-pack.mjs`
- `test/lazy/node.test.mjs`
- `test/lazy/pack.test.mjs`
- `tmp/REPORT-lazy-lot6b.md` (ignored local report)

## Forbidden Paths

All other paths are outside this branch scope, including the root `package.json`, `host/index.js`, `host/node/load.js`, `host/browser.js`, `host/core/`, `tools/gates.mjs`, `test/pack.test.mjs`, `test/entries.test.mjs`, `kernel/`, `wit/`, `size-budget.json`, and `.github/workflows/`.

## Conditional Paths

None.

## Verification

Run `node --test --test-concurrency=2 test/lazy/node.test.mjs test/lazy/pack.test.mjs` only when `free -m` reports more than 8000 MB available. Commits, pushes, and toolchain builds are outside this task.
