# Fix | Use ES worker format for Vite pilot code splitting

Branch `fix/pilot-vite-worker-es` starts at commit `c7e5bf7765`. Set `worker: { format: "es" }` in the Vite pilot fixture so code-splitting module workers build under Vite 6.4.1 (unblocks `pilot-browser` run `52650805168`).

## Allowed Paths

- `BRANCH.md`
- `tools/lazy/vite/vite.config.mjs`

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
