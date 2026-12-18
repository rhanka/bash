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
  cases with the pinned black-box adapter. Keep direct probes for binary data and limits.

## Plan / Todo (lot-based)
- [x] Merge S9 round two and retain the S10 scope for PR #313.
- [x] B1. Check the last failing action across deletes, children and pruning.
- [x] Confirm the S9 base, merge main and declare scope.
- [x] Record S10 cases and run strict replay.
- [x] Implement semicolon execution, then plus queues in first-use order (45, step 3).
- [x] Verify release tests, direct limits, WASM build, size rules and commit scope.

## Review
- All ten S10 snapshots pass without exclusions. The 501-path queue runs once.
- B1 follows the last failure in execution order. All 1,792 status probes
  match, including trace and file changes. Section 5.3 needs a wording update.
- Both release suites passed (1,467 and 1,513). The full build and 123 Node
  tests passed. R1 47, R4 3,593, R6 21 and R10 231 are within the ceilings.
- Explicit paths use the existing command lookup mode. Its extra command
  coverage hit needs a separate VM decision.
- The final gzip core is 777,653 B, up 2,868 B on S9 and 7,538 B on main.
  The 768 B review threshold is exceeded. No budget change requested in code.
