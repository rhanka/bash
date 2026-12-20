# Docs: host programs guide — round-1 review fixes

## Objective
Address the round-1 review (CHANGES-REQUIRED) of `docs/host-programs.md` and
`test/docs-host.test.mjs`: positional/subcommand allow-lists, cwd containment with
`path.resolve`/`realpath`, a shared UTF-8 byte counter for stdout+stderr, and SIGKILL on abort
with a test proving the child is gone. Documentation and its test only.

## Scope / Guardrails
- Scope limited to `README.md`, `docs/**`, `test/docs-host*.test.mjs`.
- Make-only workflow; branch work in worktree `tmp/fix-362`.
- Commits via a local lane clone; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `README.md`
  - `docs/**`
  - `test/docs-host*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/**`, `host/**`, `types/**`, `size-budget.json`, `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/fix-362` and scope boundaries.
  - [x] No `BRxx-EXn` exception needed.
- [ ] **Lot 1 — Review fixes**
  - [ ] Fix 1: explicit positional/subcommand allow-list in both examples.
  - [ ] Fix 2: cwd containment with `path.resolve`/`realpathSync`, root + `path.sep` prefix check.
  - [ ] Fix 3: one shared UTF-8 byte counter (`Buffer.byteLength`) for stdout+stderr.
  - [ ] Fix 4: `killSignal: "SIGKILL"` on abort + test proving the child is gone (ESRCH).
  - Lot gate: `node --test test/docs-host.test.mjs` green; build still passes.
- [ ] **Lot 2 — Final validation**
  - [ ] Bundle `refs/heads/docs/host-programs`; report in `tmp/REPORT-fix.md`.
  - [ ] Remove `BRANCH.md` in the last commit.
