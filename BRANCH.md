# Branch: `release/0.1.0-next`

Prepare `@sentropic/bash` `0.1.0` for public npm pre-release under the `next` dist-tag (`@sentropic/bash-jco` stays
`private` at `0.0.0`).

- **Base:** `origin/main` at `9c9d7011014e93611caa74d468199ec0225b3daa`
- **Owner directive:** 2026-12-27 15:15 EST ("bash est censé être public et publié sur npm").
- **Scope:** root `package.json`, `CHANGELOG.md`, `docs/FEATURE_MATRIX.md`, `.track/` (bundled owner approvals for
  PR #431, #432, #433 via official `track` CLI), and `BRANCH.md`.

## Scope exceptions

- **BR434-EX1** (`package.json`): root `package.json` is listed in `harness.profile.json` `forbiddenPathDefaults`.
  This branch bumps `"version"` from `"0.0.0"` to `"0.1.0"` and removes `"private": true` while keeping
  `"publishConfig": { "access": "public", "tag": "next" }`. Zero dependency, script, export, or `files` changes.
  `@sentropic/bash-jco` keeps `"private": true` at `"0.0.0"`.
