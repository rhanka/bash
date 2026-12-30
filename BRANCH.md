# O1 | Compact the embedded split browser manifest

Branch `feat/lazy-o1-manifest` starts at commit `e103ff84244136790fa649414dac7a60769aba0b`. Compact the embedded split browser manifest, share validated imports with the installer, and defer metadata initialization until use.

## Allowed Paths

- `BRANCH.md`
- `host/browser-split.js`
- `host/lazy/assets.js`
- `test/lazy/entries.test.mjs`
- `test/lazy/pilot-ci.test.mjs`
- `test/lazy/precompile.test.mjs`
- `tools/lazy/entries.mjs`
- `tools/lazy/pilot-ci.mjs`

## Forbidden Paths

All other tracked paths.

## Conditional Paths

- `.github/workflows/lazy.yml` via BR0-EX1 (already merged on `origin/main`; retained so `pilot-browser`'s fixed `PILOT_BASE_SHA` scope check stays valid).

## Feedback Loop

- **BR0-EX1** permits a manually dispatched Chromium evidence job in the existing lazy workflow. The job runs only for the explicit `pilot-browser` choice and uses ephemeral tooling and build directories. Revert the workflow change to remove the dispatch option and job.

## Verification

- `node --check` on each changed JavaScript file
- `node --test --test-concurrency=2 test/lazy/entries.test.mjs test/lazy/pilot-ci.test.mjs test/lazy/precompile.test.mjs test/lazy/pack.test.mjs` when `free -m` reports at least 8,000 MB available
- `BASE_SHA=e103ff84244136790fa649414dac7a60769aba0b node tools/ci-scope.mjs`
- `BASE_SHA=9bf26a8baea2dd386bcaedfe96a05fe7c062679b node tools/ci-scope.mjs`
