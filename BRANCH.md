# Feature | Browser Lazy Opt Lot 6a

Stage a candidate browser split entry with literal asset URLs and wire verified split precompilation into browser stores.

## Scope and guardrails

- Branch `feat/lazy-browser-assets`, based on `feat/lazy-install-race` at `4c42a89dee`, in `tmp/lazy-lot6a-browser`.
- Stage browser asset maps from audited metadata. The optional bundle entry preserves the literal URLs and the shared chunk rejects `import.meta`.
- Support primary-only lazy precompilation, full precompilation and synchronous readiness. Each fresh store owns its installer, including after journal recovery.
- Keep the default browser entry on `kernel.core.wasm` until Lot 0 promotion. Use browser-safe host code and zero new runtime dependencies.
- Work stays local to this worktree. No commits, pushes or build commands.

## Allowed Paths

- `BRANCH.md`
- `host/browser.js`
- `host/core/facade.js`
- `host/core/holder.js`
- `host/core/journal.js`
- `tools/bundle.mjs`
- `tools/lazy/stage.mjs`
- `tools/lazy/entries.mjs`
- `test/lazy/precompile.test.mjs`
- `test/lazy/entries.test.mjs`
- `tmp/REPORT-lazy-lot6a.md` (ignored local report)

## Forbidden Paths

Every other path, including `kernel/`, `wit/`, `package.json`, `size-budget.json`, `.github/workflows/`, `host/node/` and `test/entries.test.mjs`.

## Conditional Paths

None.

## Verification

Run `node --test --test-concurrency=2 test/lazy/precompile.test.mjs test/lazy/entries.test.mjs` only when `free -m` reports more than 8000 MB available. Check `host/browser.js` and `host/core/` for Node built-in imports.
