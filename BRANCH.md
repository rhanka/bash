# Feature: L16b S9 capability-gated curl

## Objective
Register curl for authorized shells and connect the request and output frames
to the asynchronous fetch driver. Replay the pinned loopback suite.
Round 2 treats zero curl timeouts as unset on both transports.

## Scope / Guardrails
- Work in tmp/fix-292 on feat/l16b-s9. Commit in the local clone with the project hooks.
- Reuse the N4 to N8 interfaces. Keep the browser independent of Node.
- English text, no attribution trailers, no Python. Review at +7800 core gzip bytes.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/curl.rs`
  - `host/index.js`
  - `host/core/facade.js`
  - `types/index.d.ts`
  - `test/l16b-s9.test.mjs`
  - `test/parity/l16b-s9.test.mjs`
  - `kernel/tests/l16b-s9.rs`
  - `test/registry/l16b-s9.json`
  - `test/cases/l16b-s9/16-zero-timeout.{case,snap}.json`
  - `host/node/network.js` (request timeout only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - Other slices, fixture, existing recordings, generated bindings, exclusions,
    `.track/**` and all unlisted paths.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - BR292-EX1 through EX3 cover the integration changes below.
- **Exception process**:
  - Declare BRxx-EXn with rationale, impact and rollback before any exception.

## Feedback Loop
- **BR292-EX3**. First linkage inlines 35,768 bytes into curl resume. Outline
  stages in kernel/src/cmd/parts/curl_{args,body,out}.rs for R6. Compact
  internal JS identifiers and constants in tools/bundle.mjs to meet the total
  package limit. Cover bundling in test/bundle-flatten.test.mjs. Revert these
  size changes with the command if additional budget becomes available.
- **BR292-EX2**. Package host/node/{network,net-address,net-request}.js in the
  existing deferred Node adapter. Move platform loads to the first permitted
  hop so the browser and cold entry stay independent. Revert with EX1.
- **BR292-EX1**. Main lacks the loopback fixture. Import test/fixtures/l16b/loopback.mjs
  unchanged from origin/spec/remaining. The Node entry needs tools/bundle.mjs
  to ship its policy and lazy transport. SecureFetch lives in types/core.d.ts.
  Scope is packaging, caller options and tests. Revert these changes together
  with the Node binding to roll back.
- Report integration dependencies and size stops to the conductor.

## Plan / Todo (lot-based)
- [x] Confirm N9 scope and locate prerequisites.
- [x] Wire grants, Node requests, explicit fetch and curl frames.
- [x] Replay recordings 01–15 and test capability isolation.
- [x] Verify release tests, build, paired sizes and bundle.

### Lot N9 round 2 — zero timeouts
- [x] Record and replay zero and mixed timeouts on the loopback fixture.
- [x] Select the first positive timeout and verify explicit fetch options.
- [x] Run both release suites, build, check Node tests and compare gzip and R4.

## Round 2 validation
- Both release suites and the full build passed. The packaged shell matched
  all 16 cases (66 steps). Explicit fetch received the expected milliseconds.
- Core gzip -9c increased from 787,829 to 787,838 bytes. R4 stayed at 3,593.
  Growth since 04d7078717 is 17,855 bytes. The N9 size decision remains open.

## Validation before round 2
- All 15 recorded cases pass through the packaged Node shell, with no exclusions.
- Release suites pass in both configurations. R4 is unchanged, R6 is 21 and R10 is 239.
- JS raw bytes are 56,802 cold, 79,251 browser total and 115,096 default package total.
- First linkage exceeds the N9 core stop. The shipped core grew 17,846 bytes
  with gzip -9c and 17,556 by the size gate relative to 04d7078717. Escalate
  to the owner before merge. No budget or Track changes are included.
