# Feature — L16a-1 S3 gzip encoder

## Objective
Assemble budgeted, resumable DEFLATE blocks and gzip members for A5 and A9.
Reproduce the recorded bytes for 13-dynamic and 14-levels.

## Scope / Guardrails
- Work on feat/l16a1-s3 in tmp/plan-a3 via the local lane clone and make commit.
- Keep the hook active, use English, and add no attribution or third-party dependencies.
- No Python, Docker, reference sources or registration. Stop at any shipped growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/deflate.rs`
  - `kernel/tests/l16a1-s3.rs`
  - `test/cases/l16a1-s3/**` (unchanged from origin/spec/remaining)
  - `test/l16a1-s3.test.mjs`
  - `test/parity/l16a1-s3.test.mjs`
  - `test/registry/l16a1-s3.json`
- **Forbidden Paths (must not change in this branch)**
  - All other paths, including other rows, `spec/**`, `size-budget.json`, `Makefile`,
    `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`,
    `docker-compose*.yml` and `Dockerfile*`.
- **Conditional Paths** — None.
- **Exception process** — Record BR16a-EXn with reason, impact and rollback before any exception.

## Feedback Loop
Report ambiguities, size changes and deferred integration to the conductor.

## Plan / Todo (lot-based)
- [x] Confirm scope, prerequisites and oracle IDs.
- [ ] Integrate matching, tree costing, block emission, CRC and framing.
- [ ] Check native parity, caps and resumptions, both library configurations and paired sizes.
