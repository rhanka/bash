# Feature — L15a-1 S10 jq command

## Objective
Resolve the S10 review on the registered jq command in PR #298. Check CLI linkage and
match just-bash 3.6.0 diagnostics for invalid filter punctuation (L15a-1 §5.3).

## Scope / Guardrails
- Work in tmp/plan-j10 and commit in its local clone with make commit and the message hook.
- English text, zero Python, no new dependencies or attribution.
- Keep the fixes on feat/l15a1-s10. Leave S10a through S10c unchanged.
- Report registration against +32,000 raw and +11,300 gzip bytes. Leave budgets unchanged.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `kernel/src/cmd/jq.rs`, `kernel/src/cmd/jq_core/**`
  - `test/registry/jq.json`, `test/l15a1-s10.test.mjs`
  - `test/cases/l15a1-s10/**`, `test/parity/l15a1-s10.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Other command families, .track/**, generated files, shared registry machinery, exclusions and divergence records
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel paths listed in §3, including limits, inputs, VFS and memory containers
- **Exception process**:
  - Record BR15a-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
The review changes only this document, the query lexer and parser, the S10 parity
wrapper and the new group 41c recordings. The registered CLI and its tests remain in scope
for the full PR. The linked core adds 52,514 B gzip over S10c, above the S10 stop line.
The conductor owns the size decision.
Target R1 ≤ 49, R6 ≤ 21, R10 ≤ 266 and zero new panic sites.

## Plan / Todo (lot-based)
- [x] Lot 0 — Measure S9, the PR base and the registered command before the fix.
- [x] Lot 1 — Verify CLI linkage and record lexical errors and valid operator controls.
- [x] Lot 2 — Run both release library configurations, build WASM, replay parity and check size.
