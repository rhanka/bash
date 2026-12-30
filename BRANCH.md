# Fix | Data URL detection in split package validation

Branch `fix/validate-pack-data-url` starts at commit `11796e5cd4`. Fix the false positive from minified object destructuring in `dist/js/core/ext.js` on `pilot-browser` run `52647904060` (PR #471) and verify that the validator still rejects data URLs.

## Allowed Paths

- `BRANCH.md`
- `tools/lazy/validate-pack.mjs`
- `test/lazy/pack.test.mjs`

## Forbidden Paths

All other tracked paths.

## Conditional Paths

- `.github/workflows/lazy.yml` via BR0-EX1 (already merged on `origin/main`; retained so `pilot-browser`'s fixed `PILOT_BASE_SHA` scope check stays valid).

## Feedback Loop

- **BR0-EX1** permits a manually dispatched Chromium evidence job in the existing lazy workflow. The job runs only for the explicit `pilot-browser` choice and uses ephemeral tooling and build directories. Revert the workflow change to remove the dispatch option and job.

## Verification

Run `node --test test/lazy/pack.test.mjs` and check branch scope with both bases:

- `BASE_SHA=11796e5cd413bc0a61fb626d4b3d509603deae73 node tools/ci-scope.mjs`
- `BASE_SHA=9bf26a8baea2dd386bcaedfe96a05fe7c062679b node tools/ci-scope.mjs`
