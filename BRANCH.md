# fix: name the real cause of a failed `sort -o` write

## Objective
Fix PR #402 round-2 finding B1: a failed `sort -o FILE` write must report the cause required by
`spec/lots/L9a-1.md` section 5.3.2 instead of always `No such file or directory`.

## Scope / Guardrails
- Exit status 1, empty stdout and untouched files stay as they are. Read failures keep their fixed text.
- `-t` clearing is unchanged (review note N1, predates this PR).
- `size-budget.json` and `.track/**` are not edited.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/sort.rs`
  - `test/l9a1-s3-host-fs.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/support/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- PR #402 round-2 review, finding B1.

## Plan / Todo (lot-based)
- [ ] **Lot 1 — Map the write error code**: kernel fix and in-memory unit case.
- [ ] **Lot 2 — Host filesystem tests**: directory target, read-only file, read-only mount.
- [ ] **Lot 3 — Validation**: build, tests, rule counts, core gzip delta, attribution; remove `BRANCH.md`.
