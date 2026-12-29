# Feature | Opt-in jq-yq browser pilot CI

Branch `feat/lazy-pilot-ci` starts at `origin/main` commit `9bf26a8baea2`. Build the release control and the audited split candidate in scratch directories, then record and gate paired Chromium measurements.

## Allowed Paths

- `BRANCH.md`
- `tools/lazy/{ci,pilot,pilot-ci,pilot-build,timing,server,decode,graph,split}.mjs`
- `tools/lazy/vite/{main,worker}.js`
- `test/lazy/pilot-ci.test.mjs`

## Forbidden Paths

All other tracked paths, except the conditional path below. In particular, keep the kernel, host, package metadata, size budget, release outputs, and check and bench workflows out of scope.

## Conditional Paths

- `.github/workflows/lazy.yml` via BR0-EX1.

## Feedback Loop

- **BR0-EX1** permits a manually dispatched Chromium evidence job in the existing lazy workflow. The job runs only for the explicit `pilot-browser` choice and uses ephemeral tooling and build directories. Revert the workflow change to remove the dispatch option and job.

## Verification

Run `node --test --test-concurrency=2 test/lazy/*.test.mjs` locally when `free -m` reports more than 8000 MB available. Run the toolchain and browser only in CI.
