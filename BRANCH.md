# Feature — L15b-2 S2 XML output for yq

## Objective
Emit XML from the shared query arena and verify 03-xml-out and the mixed-content regressions from review 280.
Leave dispatch and command replay to X6.

## Scope / Guardrails
- Work in tmp/plan-x2 on feat/l15b2-s2 with the lane clone and shared build targets.
- Commit with make commit and the repository hook. English text and zero Python.
- Keep core growth at zero bytes gzip-9. Target 500 lines outside oracle data.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/y_xml_out.rs`
  - `kernel/tests/l15b2-s2.rs`
  - `test/l15b2-s2.test.mjs`
  - `test/parity/l15b2-s2.test.mjs`
  - `test/registry/l15b2-s2.json`
  - `test/cases/l15b2-s2/**` (keep 03 verbatim, add review cases)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `spec/**`
  - All unlisted paths, including other codecs, dispatch, exclusions and manifests.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None.
- **Exception process**:
  - Record BR15b-EXn with rationale, impact and rollback before changing scope.

## Feedback Loop
- BR15b-EX1. The owner authorized additional X2 oracle probes to resolve the review findings.
  Preserve the pinned pair and limit new cases to XML output. Roll back by removing the additional pair and its tests.

## Plan / Todo (lot-based)
- [x] Confirm baseline size and pinned case identity.
- [x] Implement bounded arena traversal, attributes, text, arrays and escaping.
- [x] Run release tests, validate oracle hashes and compare built core sizes.
- [ ] Preserve mixed text order and handle null content according to just-bash 3.6.0.
