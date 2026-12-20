# Docs: host programs guide — round-2 review fixes

## Objective
Address the round-2 review (CHANGES-REQUIRED) of `docs/host-programs.md` and
`test/docs-host.test.mjs`: `hostNode` must require `args[0] === "-e"` with exactly 2
arguments (no script-file bypass), `exposeTools` must check subcommands and their allowed
arguments as a set per subcommand, plus the listed precision fixes (stderr total bytes,
test precision). Documentation and its test only; no kernel/host/types change.

## Scope / Guardrails
- Scope limited to `README.md`, `docs/**`, `test/docs-host*.test.mjs`.
- Branch work in worktree `tmp/fix-362b`, commits via a local lane clone.
- No AI/agent attribution (hook + CI). Zero Python. All new text in English.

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
  - [x] Confirm worktree `tmp/fix-362b` and scope boundaries.
  - [x] No `BRxx-EXn` exception needed.
- [ ] **Lot 1 — Review fixes**
  - [ ] Fix 1: `hostNode` requires `args[0] === "-e"` and `args.length === 2`; drop the
    unreachable `--input-type=module`; tests for `<file> -e`, `-e -e` and
    `--input-type=module -e` bypass attempts.
  - [ ] Fix 2: `exposeTools` checks subcommands and their allowed arguments as a set per
    subcommand; TOOLS table and prose aligned; unit tests on allowed and denied invocations.
  - [ ] Fix 3: precision items — stderr total bytes vs `maxOutputSize`, sibling-cwd test
    reaching the `root + sep` check, abort test child that ignores `SIGTERM`, raw Buffer
    concatenation without per-chunk UTF-8 decoding.
  - Lot gate: `node --test test/docs-host.test.mjs` green; build still passes.
- [ ] **Lot 2 — Final validation**
  - [ ] Bundle `refs/heads/docs/host-programs`; report in `tmp/REPORT-fix.md`.
  - [ ] Remove `BRANCH.md` in the last commit.
