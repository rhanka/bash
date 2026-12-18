# Feat: L9a-2 S10 — find -exec

## Objective
Implement §5.3 synchronous and queued find actions with the §3 same-fiber
request path and §5.4 sampling, pruning and trace order. Cover cases 44–49.

## Scope / Guardrails
- Branch feat/l9a2-s10 in tmp/plan-s10, based on S9 with origin/main merged.
- Local clone commits via make commit with attribution hook, English only.
- Zero Python, clean room, shared release targets, no new dependencies.
- Plan for 900 lines, split after semicolon at 950, hard limit 1,000 outside cases.
- Review stop at 768 B gzip increase. Keep size-budget.json unchanged.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/find.rs` and `kernel/src/cmd/find/**`
  - `kernel/src/{cmd/mod,fiber}.rs` only at the existing find trace seam
  - `test/cases/l9a2-s10/**`
  - `test/parity/l9a2-s10.test.mjs`
  - `test/registry/index.mjs` only for exact find registry assertions
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, tools, host, WIT, packages, bindings, benchmarks
  - spec, plan, rules, VFS, matching engines and unrelated lots or tests
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` and `test/parity/exclusions.json` require conductor approval.
- **Exception process**:
  - Record BR10-EXn below with reason, impact and rollback before a scope change.

## Feedback Loop
- Report size, validation and pending decisions to the conductor in tmp/REPORT.md.
- No S10 pairs exist on origin/spec/remaining or origin/main. Record missing
  cases with the pinned black-box adapter. Case 49 is direct only.

## Plan / Todo (lot-based)
- [x] Confirm the S9 base, merge main and declare scope.
- [ ] Record S10 cases and run strict replay.
- [ ] Implement semicolon execution, then plus queues in expression order.
- [ ] Verify release tests, direct limits, WASM build, size rules and bundle.
