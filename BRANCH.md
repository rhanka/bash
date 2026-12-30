# Profile | Measure the split browser pilot overhead

Branch `feat/pilot-overhead-profile` starts at commit `764a57cf1cbe0251017b2a278d2860a75007873e`. Add an opt-in measurement pass for the split browser pilot's warm navigation latency, compressed graph growth, and cold 4G startup for eager commands.

## Allowed Paths

- `BRANCH.md`
- `test/lazy/pilot-ci.test.mjs`
- `tools/lazy/pilot-ci.mjs`

## Forbidden Paths

All other tracked paths.

## Conditional Paths

- `.github/workflows/lazy.yml` via BR0-EX1 (already merged on `origin/main`; retained so `pilot-browser`'s fixed `PILOT_BASE_SHA` scope check stays valid).

## Feedback Loop

- **BR0-EX1** permits a manually dispatched Chromium evidence job in the existing lazy workflow. The job runs only for the explicit `pilot-browser` choice and uses ephemeral tooling and build directories. Revert the workflow change to remove the dispatch option and job.

## Verification

- `node --check tools/lazy/pilot-ci.mjs`
- `node --check test/lazy/pilot-ci.test.mjs`
- `node --test --test-concurrency=1 test/lazy/pilot-ci.test.mjs` when `free -m` reports at least 8,000 MB available
- `BASE_SHA=764a57cf1cbe0251017b2a278d2860a75007873e node tools/ci-scope.mjs`
- `BASE_SHA=9bf26a8baea2dd386bcaedfe96a05fe7c062679b node tools/ci-scope.mjs`
