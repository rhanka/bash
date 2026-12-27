# Branch: `release/0.1.0-next`

Prepare `@sentropic/bash` `0.1.0` for public npm pre-release under the `next` dist-tag, add the OIDC trusted-publisher
workflow, update shipped release documentation, and record bundled owner merge approvals for PR #431, #432, and #433.

- **Base:** `origin/main` at `9c9d7011014e93611caa74d468199ec0225b3daa`
- **Owner directives:**
  - 2026-12-27 15:15 EST: "bash est censé être public et publié sur npm" (bash is meant to be public and published on npm).
  - 2026-12-27 15:18 EST (via swarm): prepare `.tgz` built by GitHub + smoke test + OIDC publish workflow + plain README summary.

## Scope boundaries

- **Allowed Paths:** `package.json`, `README.md`, `CHANGELOG.md`, `docs/FEATURE_MATRIX.md`, `.github/workflows/publish-npm.yml`, `.track/events.jsonl`, `.track/head.json`, `BRANCH.md`.
- **Forbidden Paths:** `kernel/**`, `host/**`, `wit/**`, `packages/bash-jco/**`, `size-budget.json`, `Makefile`, `LICENSE`, `.githooks/**`, `.github/workflows/check.yml`, `.github/workflows/bench.yml`.
- **Conditional Paths:** none.

## Scope exceptions

- **BR434-EX1** (`package.json`):
  - **Rationale:** root `package.json` is in `harness.profile.json` `forbiddenPathDefaults`; publishing `@sentropic/bash` `0.1.0` requires bumping `"version"` from `"0.0.0"` to `"0.1.0"` and removing `"private": true`.
  - **Impact:** changes only version and privacy flag; `"publishConfig": { "access": "public", "tag": "next" }`, dependencies, scripts, exports, and `files` stay unchanged. `packages/bash-jco/package.json` keeps `"private": true` at `"0.0.0"`.
  - **Rollback:** revert commit (restores `"version": "0.0.0"` and `"private": true`).
- **BR434-EX2** (`.github/workflows/publish-npm.yml`):
  - **Rationale:** `.github/workflows/**` is in `harness.profile.json` `forbiddenPathDefaults`; swarm requested a token-free GitHub OIDC trusted-publisher workflow (with `workflow_dispatch` defaulting to `publish: false`) to build, verify, upload the `.tgz`, and support future passwordless publishing.
  - **Impact:** adds one standalone workflow file using pinned action SHAs; does not modify `check.yml` or `bench.yml`, never triggers on PRs or `main` pushes, and publishes only on explicit `publish: true` dispatch or `v*` tag push.
  - **Rollback:** revert commit (removes `.github/workflows/publish-npm.yml`).
