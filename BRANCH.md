# Feat: LA1-F agent slice Bash.forAgent and pilot preflight

## Objective
- Deliver LA1 increment 15 through public pilot execution and replay all 15 Room 1 oracle cases.

## Scope / Guardrails
- Use the LA1 spec and the recorded Room 1 fixtures.
- Keep each patch within the §6 changed-line budget and use repository-local scratch.
- Prepare atomic patches for the conductor to apply.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `host/core/agent.js`
  - `host/core/analysis.js`
  - `host/core/facade.js`
  - `types/core.d.ts`
  - `test/la1-analysis.test.mjs`
  - `test/la1-host.test.mjs`
  - `test/la1-workspace.test.mjs`
  - `test/parity/la1.test.mjs`
  - `test/fixtures/consumer/main.ts`
  - `harness/parity/la1-adapter.mjs`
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
- **BR15-EX1** — Allow `host/core/driver.js` to run pilot admission before fiber creation and carry the per-exec authorization to custom dispatch. Roll back with the public pilot factory.
- **BR15-EX2** — Allow `kernel/src/fiber/sites.rs`, `kernel/src/glue/analysis.rs`, and `host/core/abi/binding.js` to return exact analysis work and distinguish exhaustion in pilot admission. Roll back the private work field and its admission consumer together.

## Plan / Todo (lot-based)
- [ ] **Lot 15 — Publish the sealed pilot and require whole-script admission**
  - [x] Verify §7 witnesses through the public API.
  - [x] Replay all §8 oracle cases and run `make check`.
