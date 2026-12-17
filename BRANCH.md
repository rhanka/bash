# Feature – L16b S1 (N1) network policy

## Objective
Validate network options synchronously and decide URL and method access for a single hop.
Keep the policy offline and independent of the transport and command registration.

## Scope / Guardrails
- Worktree `tmp/plan-n1`, branch `feat/l16b-s1`. Use the lane clone and `make commit` with hooks.
- Clean-room, English, zero Python, no dependencies, no attribution. Stop at any core growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md` (temporary scope)
  - `host/core/net-policy.js`
  - `host/core/net-errors.js`
  - `test/l16b-s1.test.mjs`
  - `test/parity/l16b-s1.test.mjs`
  - `test/cases/l16b-s1/*` (unchanged pairs 01 and 02 from the spec branch)
  - `kernel/tests/l16b-s1.rs`
  - `test/registry/l16b-s1.json`
- **Forbidden Paths (must not change in this branch)**:
  - All other paths, including other rows, entry points, registry, specs, bindings and exclusions.
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`, `size-budget.json`.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Declare BRxx-EXn with reason, impact and rollback in the feedback loop before any exception.

## Feedback Loop
- No exceptions. Defer transport and registration to N4 and N9.

## Plan / Todo (lot-based)
- [ ] Measure the origin/main baseline and verify case hashes.
- [ ] Implement L16b §4 and §5.1 policy, immutable transforms and typed errors.
- [ ] Run direct host, parity, release kernel and build gates. Report size and bundle.
