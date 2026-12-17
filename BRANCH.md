# Feature — L16d S4 (R4) rg text output

## Objective
Format rg line prefixes, context, counts and file names for the R5 caller.
Preserve the recorded 07-output and 08-counts pairs and ship zero extra core bytes.

## Scope / Guardrails
- Work in tmp/plan-r4 using the local lane clone and shared release targets.
- Use make commit with the attribution hook. English only. Zero Python.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/rg_lines.rs`
  - `kernel/tests/l16d-s4.rs`
  - `test/l16d-s4.test.mjs`
  - `test/parity/l16d-s4.test.mjs`
  - `test/registry/l16d-s4.json`
  - `test/cases/l16d-s4/**` (unchanged spec pairs only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - All other rows, registry infrastructure, exclusions and generated bindings
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Record BR16d-EXn with reason, impact and rollback before requesting a scope change.

## Feedback Loop
- Refer scope and size decisions to the conductor.

## Plan / Todo (lot-based)
- [ ] Confirm base measurements and import pinned evidence.
- [ ] Implement bounded text formatting and native probes for S4.
- [ ] Verify both kernel configurations, parity fixtures and paired size. Leave full checks to CI.
