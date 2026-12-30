# O2b | Run lazy Wasm compilation and SHA-256 in parallel

Branch `feat/lazy-o2b-parallel-digest` starts at commit `d7ba30d03a0248e2de0426761613b7e7ea15f3ef`. Read each lazy Wasm response into one length-bounded buffer, then compile and authenticate it in parallel. Require SHA-256 for every asset and validate the compiled module's imports and exports before use. The default release byte budget is 0 B.

## Allowed Paths

- `BRANCH.md`
- `host/lazy/verify.js`
- `test/lazy/assets.test.mjs`

## Forbidden Paths

All other tracked paths.

## Conditional Paths

- `.github/workflows/lazy.yml` via BR0-EX1 (already merged on `origin/main`; retained so `pilot-browser`'s fixed `PILOT_BASE_SHA` scope check stays valid).

## Feedback Loop

- **BR0-EX1** permits a manually dispatched Chromium evidence job in the existing lazy workflow. The job runs only for the explicit `pilot-browser` choice and uses ephemeral tooling and build directories. Revert the workflow change to remove the dispatch option and job.

## Verification

- `node --check` on each changed JavaScript file and `git diff --check`
- `node --test --test-concurrency=2 test/lazy/assets.test.mjs test/lazy/precompile.test.mjs test/lazy/entries.test.mjs test/lazy/pilot-ci.test.mjs` when `free -m` reports at least 8,000 MB available
- Measure `host/lazy/verify.js` before and after in raw bytes, gzip level 9, and Brotli.
- `BASE_SHA=d7ba30d03a0248e2de0426761613b7e7ea15f3ef node tools/ci-scope.mjs`
- `BASE_SHA=9bf26a8baea2dd386bcaedfe96a05fe7c062679b node tools/ci-scope.mjs`
