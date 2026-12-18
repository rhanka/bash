# Feature — L15a-1 S10 jq command

## Objective
Shrink the jq core on feat/l15a1-s10. Link the command only on feat/l15a1-s10-reg.
Follow L15a-1 §§4.3, 5.1–2, 6–9 on feat/l15a1-s10.

## Scope / Guardrails
- Work in tmp/plan-j10 and commit in its local clone with make commit and the message hook.
- English text, zero Python, no new dependencies or attribution.
- Keep the original CLI changes separate from the owner-requested size follow-up.
- Report registration against +32,000 raw and +11,300 gzip bytes. Leave budgets unchanged.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `kernel/src/cmd/jq.rs`, jq production code and native tests under `kernel/src/cmd/jq_core/**`
  - `test/registry/jq.json`, `test/cases/l15a1-s10/**`
  - `test/parity/l15a1-s10.test.mjs`, `test/l15a1-s10.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`
  - Other command families, .track/**, generated files, shared registry machinery, exclusions and divergence records
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Shared kernel paths listed in §3, including limits, inputs, VFS and memory containers
- **Exception process**:
  - Record BR15a-EXn below with rationale, impact and rollback before any exception.

## Feedback Loop
The S10 oracle is recorded. Preserve groups 34–41 and replay all jq slices when linked.
Target R1 ≤ 49, R6 ≤ 21, R10 ≤ 266 and zero new panic sites.

BR15a-EX1 covers `kernel/src/mem/vec.rs`. Reuse the vector destructor and release test
from main (e394e55b75, 828fd5f5a5) to share release of jq streams and their budgets.
This affects all vectors on the older PR base. Revert the backport to restore its drop glue.

## Plan / Todo (lot-based)
- [ ] Measure main, S9 and the current registration.
- [ ] Split evaluator and parser families, share diagnostics and release paths.
- [ ] Test both configurations and deliver both refs in the local bundle.
