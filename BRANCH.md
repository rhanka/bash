# O2 | Use native browser SRI in the split loader

Branch `feat/lazy-o2-sri` starts at `c615b6a51dccb0c0c879f51dd128959a65d8907f` (`feat/lazy-o1-manifest`). Use native Subresource Integrity for supported browser fetches in the opt-in split loader and retain mandatory SHA-256 verification for other sources.

## Allowed Paths

- `BRANCH.md`
- `host/browser-split.js`
- `host/lazy/assets.js`
- `host/lazy/verify.js`
- `test/lazy/assets.test.mjs`
- `test/lazy/precompile.test.mjs`
- `tools/lazy/pilot-ci.mjs`

## Forbidden Paths

All other tracked paths.

## Conditional Paths

- `.github/workflows/lazy.yml` via BR0-EX1 (already merged on `origin/main`; retained so `pilot-browser`'s fixed `PILOT_BASE_SHA` scope check stays valid).

## Feedback Loop

- **BR0-EX1** permits a manually dispatched Chromium evidence job in the existing lazy workflow. The job runs only for the explicit `pilot-browser` choice and uses ephemeral tooling and build directories. Revert the workflow change to remove the dispatch option and job.

## Verification

- `node --check` on each changed JavaScript file
- `node --test --test-concurrency=2 test/lazy/assets.test.mjs test/lazy/precompile.test.mjs test/lazy/entries.test.mjs test/lazy/pilot-ci.test.mjs` when `free -m` reports at least 8,000 MB available
- `BASE_SHA=c615b6a51dccb0c0c879f51dd128959a65d8907f node tools/ci-scope.mjs`
- `BASE_SHA=9bf26a8baea2dd386bcaedfe96a05fe7c062679b node tools/ci-scope.mjs`
