# Feature: L16a-1 S4 gzip family options and reports

## Objective
Implement A4 parsing and reporting for gzip, gunzip and zcat before A19 file handling
and A5 registration. Preserve the five original oracle pairs from the design branch.
Address review B1–B3 on PR #237 with quiet integrity, help precedence and output cap tests.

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
  - test/cases/l16a1-s4/ (original pairs unchanged, review regressions only)
- **Forbidden Paths (must not change in this branch)**
  - Makefile, package.json, LICENSE, .githooks/**, .github/workflows/**
  - Dockerfile*, docker-compose*.yml, size-budget.json, spec/**, registry infrastructure
  - All other paths, including other slices, bindings, manifests and exclusions
- **Conditional Paths (allowed only with explicit exception)**
  - None requested.
- **Exception process**
  - Record BRxx-EXn with reason, impact and rollback before any scope change.

## Feedback Loop
BR04-EX1 adds local oracle pairs for B1 and B2 per owner request. Only A4 probes
consume them. Revert the matching fix commit to remove each pair and its checks.

## Plan / Todo (lot-based)
- [x] Confirm paired base measurements and restore pinned inputs.
- [x] Implement resumable options, help, diagnostics and reports.
- [x] Check snapshot hashes and native behavior, both kernel suites and release size.
- [ ] Verify the review fixes with both kernel suites, build, Node tests and size checks.
- [ ] Remove the temporary scope file and hand off the verified bundle.
