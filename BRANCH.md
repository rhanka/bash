# Fix | Use ES worker format for Vite pilot code splitting

Branch `fix/pilot-vite-worker-es` starts at commit `c7e5bf7765`. Use ES worker output so the Vite 6.4.1 pilot fixture builds with code splitting. Add bounded Chromium diagnostics and fail fast on uncaught page errors to investigate the `control/eager` timeout in `pilot-browser` run `52652006062`.

## Allowed Paths

- `BRANCH.md`
- `test/lazy/pilot-ci.test.mjs`
- `tools/lazy/pilot-ci.mjs`
- `tools/lazy/vite/vite.config.mjs`

## Forbidden Paths

All other tracked paths.

## Conditional Paths

- `.github/workflows/lazy.yml` via BR0-EX1 (already merged on `origin/main`; retained so `pilot-browser`'s fixed `PILOT_BASE_SHA` scope check stays valid).

## Feedback Loop

- **BR0-EX1** permits a manually dispatched Chromium evidence job in the existing lazy workflow. The job runs only for the explicit `pilot-browser` choice and uses ephemeral tooling and build directories. Revert the workflow change to remove the dispatch option and job.

## Verification

- `node --test --test-concurrency=2 test/lazy/pilot-ci.test.mjs`
- `node --test --test-concurrency=2 test/lazy/pack.test.mjs`
- `BASE_SHA=c7e5bf7765 node tools/ci-scope.mjs`
- `BASE_SHA=9bf26a8baea2dd386bcaedfe96a05fe7c062679b node tools/ci-scope.mjs`
