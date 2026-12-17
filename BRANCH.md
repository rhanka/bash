# Feature — L16d S6 (R6) rg events and multiline projection

## Objective
Emit ordered JSON events and statistics and project byte spans onto source lines.
S5 owns command registration and replay. S6 permits zero gzip core growth.

## Scope / Guardrails
- Branch `feat/l16d-s6` in `tmp/plan-r6`, with commits in its local clone.
- English only, zero Python, no dependencies, selective staging via make commit.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/rg_events.rs`
  - `kernel/tests/l16d-s6.rs`
  - `test/l16d-s6.test.mjs`
  - `test/parity/l16d-s6.test.mjs`
  - `test/registry/l16d-s6.json`
  - `test/cases/l16d-s6/{11-events,12-controls}.{case,snap}.json` unchanged from origin/spec/remaining
- **Forbidden Paths**
  - All other paths including other slices, spec, manifests, size budgets, judges,
    exclusions, Makefile, package.json, LICENSE, Docker files, .githooks and .github/workflows.
- **Conditional Paths**
  - None. Declare any exception as BR16d-EXn with reason, impact and rollback before editing.

## Feedback Loop
Refer new oracle ambiguities or linked growth to the conductor.

## Plan / Todo
- [ ] Import both pinned pairs and cover their S6 behavior natively.
- [ ] Check release tests, build, size and attribution before handoff.
