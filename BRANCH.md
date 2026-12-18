# Feature — L15a-1 S10 jq command

## Objective
Expose one jq core to the registered command and the Y adapters in production.
L15a-1 S10 on feat/l15a1-s10. Reduce R1 to at most 49 with jq linked,
keeping the shipped core at or below its current gzip size.

## Scope / Guardrails
- Work in tmp/plan-j10 and commit in its local clone with make commit and the message hook.
- English text, zero Python, no new dependencies or attribution.
- Preserve the approved stack through merges. Register jq only on S10.
- Report registration against +32,000 raw and +11,300 gzip bytes. Leave budgets unchanged.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `kernel/src/cmd/jq.rs`, `kernel/src/cmd/jq_core/**`
  - `test/registry/jq.json`, `test/l15a1-s10.test.mjs`
  - `test/cases/l15a1-s10/**`, `test/parity/l15a1-s10.test.mjs`
  - `kernel/src/cmd/mod.rs` for shared jq module visibility
  - `kernel/src/mem/vec.rs` for vector storage and reservation (BR15a-EX4)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Other command families outside the paths above, .track/**, generated files, shared registry machinery, exclusions and divergence records
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel paths listed in §3, including limits, inputs, VFS and memory containers
- **Exception process**:
  - Record BR15a-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
BR15a-EX3 covers the jq declaration in cmd/mod.rs. Production adapters need the same
core as the CLI. Roll back with registration if jq returns to test-only builds.
BR15a-EX4 covers sharing vector reservation across element types. The linked
kernel repeats growth code for dozens of layouts. Preserve element alignment,
capacity, budget charges and error handling for all callers. Revert the vector
change independently if memory or shell tests regress.
Keep the main budget and existing recordings. Report registration size to the conductor.

## Plan / Todo (lot-based)
- [x] Merge the updated base and resolve conflicts in scope.
- [ ] Share vector growth and measure named core groups and gzip size.
- [ ] Check release library tests with both feature sets and build WASM.
- [ ] Verify shell and parity tests and compare the shipped core with the base.
