# Feat: LA1-C agent slice redirect, mounted writes, workspace

## Objective
- Deliver LA1 increments 7–9 through the production shell and private factory ingredients.

## Scope / Guardrails
- Use the LA1 spec and the recorded Room 1 fixtures.
- Keep each patch within the §6 changed-line budget and use repository-local scratch.
- Prepare atomic patches for the conductor to apply.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/io.rs`
  - `host/core/driver.js`
  - `host/core/fs-batch.js`
  - `host/core/agent.js`
  - `host/core/facade.js`
  - `test/la1-shell.test.mjs`
  - `test/la1-workspace.test.mjs`
  - `test/la1-host.test.mjs`
  - `test/pack.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when outside Allowed Paths)**:
  - Any other versioned path.
- **Exception process**:
  - Declare a `BRxx-EXn` in the Feedback Loop with rationale, impact, and rollback.

## Feedback Loop

## Plan / Todo (lot-based)
- [ ] **Lot 7 — Redirect stage stdout into a local file**
  - [ ] Replay the scratch note and empty file cases and exercise stage isolation under one-unit fuel.
- [ ] **Lot 8 — Resume mounted opens and writes**
  - [ ] Replay refused writes and verify zero dispatch, retained scratch bytes and follow-up usability.
- [ ] **Lot 9 — Prepare the private workspace and read adapter**
  - [ ] Verify mutation guards, isolation and the bounded read port.
  - [ ] Run `make check`.
