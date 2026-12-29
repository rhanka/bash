# Feature | Browser Lazy Opt Lot 5b

Install verified secondary modules on the fiber's existing Wasm store and handle the private module wait in the host driver. Share the execution wait helper with custom-command serving.

## Scope and guardrails

- Branch `feat/lazy-install-race`, based on `feat/lazy-private-carrier` at `51c55d812d`, in `tmp/lazy-lot5b-install`.
- Prepare the missing dependency closure before guest entry. Validate imports and dispatch slots, poison on any link-phase failure, and publish readiness after the whole closure links.
- Keep the public ABI and ordinary non-split execution compatible. Use browser-clean host code and zero new runtime dependencies.
- Work stays local to this worktree. No commits, pushes, or local builds.

## Allowed paths

- `BRANCH.md`
- `host/core/race.js`
- `host/core/install.js`
- `host/core/driver.js`
- `host/core/instance.js`
- `host/core/serve-custom.js`
- `host/core/abi/binding.js`
- `tools/lazy/stage.mjs`
- `test/lazy/install.test.mjs`
- `test/lazy/driver.test.mjs`
- `test/lazy/protocol.test.mjs`
- `tmp/REPORT-lazy-lot5b.md` (ignored local report)

## Forbidden paths

Every other path, including `kernel/`, `wit/`, `tools/build.mjs`, `tools/bundle.mjs`, `package.json`, `size-budget.json`, `.github/workflows/`, and `host/browser.js`.

## Conditional paths

None.

## Installer trust model

JavaScript `WebAssembly.Module` reflection cannot inspect start sections, module-defined memories or tables, or active data segments. Safety relies on `tools/lazy/audit.mjs` checking these binary sections at build time and `verifyAsset` verifying the SHA-256 pins in trusted metadata. A synchronous provider must supply precompiled modules with the same integrity guarantees.

During mutation, the installer enforces the primary-only import allowlist and zero exports. It checks that reserved dispatch slots are empty before instantiation and contain functions afterward, with the table size and other slots preserved. Manifest `assetId` values are unique non-negative safe integers, matching staging and asset verification.

## Verification

Run `node --test --test-concurrency=2 test/lazy/install.test.mjs test/lazy/driver.test.mjs test/lazy/protocol.test.mjs` only when `free -m` reports more than 8000 MB available. Check that `host/core/` has zero `node:` imports.
