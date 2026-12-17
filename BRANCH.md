# Feature — L16a-1 S15 (A15) DEFLATE Huffman trees

## Objective
Build length-limited canonical codes and encode the dynamic header length runs.
Prove the wire bits against both 34-codes observations before S3 integration.

## Scope / Guardrails
- Work in tmp/plan-a15 with commits in its local lane clone via make commit.
- English text, clean-room Rust, no Python, dependencies or new panic sites.
- Stop at zero shipped growth. Keep each commit within 150 changed lines.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/def_tree.rs`
  - `kernel/tests/l16a1-s15.rs`
  - `test/cases/l16a1-s15/34-codes.case.json` (unchanged from origin/spec/remaining)
  - `test/cases/l16a1-s15/34-codes.snap.json` (unchanged from origin/spec/remaining)
  - `test/l16a1-s15.test.mjs`
  - `test/parity/l16a1-s15.test.mjs`
  - `test/registry/l16a1-s15.json`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`, `tools/**`
  - All other rows, registries, generated bindings, exclusions and paths outside the allowlist.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None requested.
- **Exception process**:
  - Declare BRxx-EXn with rationale, impact and rollback in Feedback Loop before any exception.

## Feedback Loop
No exceptions.

## Plan / Todo (lot-based)
- [ ] Compare origin/main and final release core bytes and rule counts.
- [ ] Build S15 and validate the pinned header, limits and one-unit resumptions.
- [ ] Run release library variants and slice tests. Hand off the verified bundle to the conductor.
