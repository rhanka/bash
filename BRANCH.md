# Fix | Use the browser entry manifest for the split pilot

Branch `fix/pilot-entry-manifest` starts at commit `f4fc26fed4373ab7832d6d99b982048405c72dfa`. Emit the browser entry manifest to fix the `Invalid asset fields` error reported by Chromium for `pilot/eager` in `pilot-browser` run `52656900927`. Use the pack manifest with filenames for pack planning, validation, and staging. Cover both manifest formats in the pilot CI test.

## Allowed Paths

- `BRANCH.md`
- `test/lazy/pilot-ci.test.mjs`
- `tools/lazy/pilot-build.mjs`

## Forbidden Paths

All other tracked paths.

## Conditional Paths

- `.github/workflows/lazy.yml` via BR0-EX1 (already merged on `origin/main`; retained so `pilot-browser`'s fixed `PILOT_BASE_SHA` scope check stays valid).

## Feedback Loop

- **BR0-EX1** permits a manually dispatched Chromium evidence job in the existing lazy workflow. The job runs only for the explicit `pilot-browser` choice and uses ephemeral tooling and build directories. Revert the workflow change to remove the dispatch option and job.

## Verification

- `node --test --test-concurrency=2 test/lazy/pilot-ci.test.mjs`
- `BASE_SHA=f4fc26fed4373ab7832d6d99b982048405c72dfa node tools/ci-scope.mjs`
- `BASE_SHA=9bf26a8baea2dd386bcaedfe96a05fe7c062679b node tools/ci-scope.mjs`
