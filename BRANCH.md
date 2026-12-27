# Branch `chore/apache-2.0-license`

Apply the 26/12 owner rule that first-party code defaults to Apache-2.0 before the first npm publication. Include license notices in the npm packages.

**Base** `origin/main` at `6853f1bcf63fb3963ce57a07f3de77d298f56dbd`

## Scope boundaries

- **Allowed Paths:** `BRANCH.md`, `LICENSE`, `NOTICE`, `package.json`, `README.md`, `CHANGELOG.md`, `rules/MASTER.md`, `packages/bash-companion/LICENSE`, `packages/bash-companion/NOTICE`, `packages/bash-companion/package.json`, `packages/bash-jco/.gitignore`, `packages/bash-jco/package.json`, `kernel/Cargo.toml`, `probe/Cargo.toml`, `tools/build.mjs`, `test/pack.test.mjs`, and `tmp/REPORT-apache-2-0.md`.
- **Forbidden Paths:** `.track/**`, `.github/workflows/**`, `kernel/src/**`, `host/**`, `wit/**`, `size-budget.json`, all lockfiles (including `tools/package-lock.json` and `bench/ref-consumer/package-lock.json`), all third-party licenses, and all other paths outside the allowlist.
- **Conditional Paths:** none.

## Scope exceptions

- **BR435-EX1** (`LICENSE`):
  - **Rationale** — The 26/12 owner rule calls for Apache-2.0 by default for first-party code before the first npm publication.
  - **Impact** — Replaces the MIT license with the canonical Apache License, Version 2.0, with zero runtime code changes.
  - **Rollback** — Revert the commit.
- **BR435-EX2** (`package.json`):
  - **Rationale** — Change the license field from MIT to Apache-2.0 and include `NOTICE` in `files`.
  - **Impact** — Package metadata and file inclusion only. Version `0.1.0`, public access and the `next` tag in `publishConfig`, dependencies, scripts, and exports retain their existing values.
  - **Rollback** — Revert the commit.
