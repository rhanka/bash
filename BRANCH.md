# Feature — L15a-1 S10 jq command

## Objective
Share jq JSON diagnostics with the Y adapters after the decoder size changes.
L15a-1 S10c on feat/l15a1-s10c.

## Scope / Guardrails
- Work in tmp/plan-j10 and commit in its local clone with make commit and the message hook.
- English text, zero Python, no new dependencies or attribution.
- Preserve the approved stack through merges. Register jq only on S10.
- Report registration against +32,000 raw and +11,300 gzip bytes. Leave budgets unchanged.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `kernel/src/cmd/jq.rs`, all jq production code under `kernel/src/cmd/jq_core/**`
  - `test/registry/jq.json`, `test/cases/l15a1-s10/**`
  - `test/parity/l15a1-s10.test.mjs`, `test/l15a1-s10.test.mjs`
  - `kernel/src/cmd/parts/{y_csv_out,y_flow,y_format,y_io,y_toml_out,y_xml,y_xml_out}.rs` for JSON diagnostics
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Other command families outside the paths above, .track/**, generated files, shared registry machinery, exclusions and divergence records
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel paths listed in §3, including limits, inputs, VFS and memory containers
- **Exception process**:
  - Record BR15a-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
BR15a-EX2 covers the seven Y adapters above. Use the shared diagnostic functions to
keep both library configurations compilable. Roll back with the decoder change.
Keep the main budget and existing recordings. Report registration size to the conductor.

## Plan / Todo (lot-based)
- [ ] Merge the updated base and resolve conflicts in scope.
- [ ] Check release library tests with both feature sets and build WASM.
- [ ] Verify shell and parity tests and compare the shipped core with the base.
