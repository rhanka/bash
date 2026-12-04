# Feat: LA1-D agent slice agent exec and bounded cancellation

## Objective
- Deliver LA1 increments 10 and 11 through the internal agent path and the production driver.

## Scope / Guardrails
- Use the LA1 spec and the recorded Room 1 fixtures.
- Keep each patch within the §6 changed-line budget and use repository-local scratch.
- Prepare atomic patches for the conductor to apply.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `host/core/agent.js`
  - `host/core/driver.js`
  - `host/core/facade.js`
  - `host/core/serve-custom.js`
  - `test/la1-host.test.mjs`
  - `types/core.d.ts`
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
- **BR10-EX1** — Allow `host/core/bytes.js` to count delivered UTF-8 in the decoder and size input in bounded ranges. This reuses the codec for BOM handling, invalid-byte fallback and surrogate pairs. Roll back with the agent metrics and input bounds patches.
- **BR10-EX2** — Allow `host/core/abi/binding.js`, `kernel/src/fiber.rs`, `kernel/src/glue/adapt.rs`, and `tools/build.mjs` to transfer agent scan charges through both bindings into the kernel work counter. Roll back with the aggregate work accounting patch.

## Plan / Todo (lot-based)
- [ ] **Lot 10 — Route private agent execution through the production driver**
  - [ ] Verify delivered bytes, terminal reason, duration and early limits.
- [ ] **Lot 11 — Clamp each deadline and cancel an entered read**
  - [ ] Verify both clamp directions, setup, abort, cleanup and overlapping calls.
  - [ ] Run `make check`.
