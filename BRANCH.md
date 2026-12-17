# Feature — L15b-1 S3 YAML block reader

## Objective
Assemble YAML indentation frames and resolve aliases in the shared jq arena.
Match 05-block and 06-anchors before command registration.

## Scope / Guardrails
- Work in tmp/plan-y3 on feat/l15b1-s3. Use make commit with the hook active.
- English only, no attribution, no Python, no dependencies. Zero shipped growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_yaml.rs`
  - `kernel/tests/l15b1-s3.rs`
  - `test/l15b1-s3.test.mjs`
  - `test/parity/l15b1-s3.test.mjs`
  - `test/registry/l15b1-s3.json`
  - `test/cases/l15b1-s3/**` (unchanged from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `docker-compose*.yml`, `Dockerfile*`, `size-budget.json`, other rows and all unlisted paths
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Record BR15b-EXn with reason, impact and rollback before any scope change.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [x] Confirm branch, Y2 and Y8 interfaces and scope.
- [ ] Implement S3 and verify the pinned probes and resource limits.
- [ ] Check release tests, paired size, attribution and bundle.
