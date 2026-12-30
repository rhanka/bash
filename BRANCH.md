# O3 | Index primary imports in compact manifest and make descriptor match O(n)

Branch `feat/lazy-o3-dedup` starts at commit `b2cc41ebb51d33395ec023f9c61755eed0d08f19`. Encode secondary assets' `primary` imports that match `primary.exports` as integer indices in the compact browser manifest, decode them with strict validation, reuse deeply frozen validated entries inside `verifyAsset`, switch descriptor matching to an `O(n)` `Set`, and add an immediate post-read abort check plus a delayed-digest rejection priority test. Unconditional SHA-256 verification remains mandatory on every asset. The default release byte budget is 0 B.

## Allowed Paths

- `BRANCH.md`
- `host/browser-split.js`
- `host/lazy/verify.js`
- `tools/lazy/entries.mjs`
- `test/lazy/assets.test.mjs`
- `test/lazy/entries.test.mjs`
- `test/lazy/precompile.test.mjs`

## Forbidden Paths

All other tracked paths.

## Conditional Paths

- `.github/workflows/lazy.yml` via BR0-EX1 (already merged on `origin/main`; retained so `pilot-browser`'s fixed `PILOT_BASE_SHA` scope check stays valid).

## Feedback Loop

- **BR0-EX1** permits a manually dispatched Chromium evidence job in the existing lazy workflow. The job runs only for the explicit `pilot-browser` choice and uses ephemeral tooling and build directories. Revert the workflow change to remove the dispatch option and job.

## Verification

- `node --check` on each changed JavaScript file and `git diff --check`
- `node --test --test-concurrency=2 test/lazy/*.test.mjs`
- `BASE_SHA=b2cc41ebb51d33395ec023f9c61755eed0d08f19 node tools/ci-scope.mjs`
- `BASE_SHA=9bf26a8baea2dd386bcaedfe96a05fe7c062679b node tools/ci-scope.mjs`
