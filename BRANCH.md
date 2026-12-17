# Feature: L16a-1 S4 gzip family options and reports

## Objective
Implement A4 parsing and reporting for gzip, gunzip and zcat before A19 file handling
and A5 registration. Preserve the five original oracle pairs from the design branch.

## Scope / Guardrails
- Work in tmp/plan-a4 with a local commit clone and shared release targets.
- Use make commit with the attribution hook, English text and no Python.
- Split before 950 changed lines outside cases. Allow no core gzip growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - BRANCH.md (temporary)
  - kernel/src/cmd/parts/gz_options.rs
  - kernel/tests/l16a1-s4.rs
  - test/l16a1-s4.test.mjs
  - test/parity/l16a1-s4.test.mjs
  - test/registry/l16a1-s4.json
  - test/cases/l16a1-s4/ (identical checkout from origin/spec/remaining)
- **Forbidden Paths (must not change in this branch)**
  - Makefile, package.json, LICENSE, .githooks/**, .github/workflows/**
  - Dockerfile*, docker-compose*.yml, size-budget.json, spec/**, registry infrastructure
  - All other paths, including other slices, bindings, manifests and exclusions
- **Conditional Paths (allowed only with explicit exception)**
  - None requested.
- **Exception process**
  - Record BRxx-EXn with reason, impact and rollback before any scope change.

## Feedback Loop
No exceptions requested.

## Plan / Todo (lot-based)
- [ ] Confirm paired base measurements and restore pinned inputs.
- [ ] Implement resumable options, help, diagnostics and reports.
- [ ] Check snapshot hashes and native behavior, both kernel suites and release size.
- [ ] Hand off the verified bundle. Remove the scope file before integration.
