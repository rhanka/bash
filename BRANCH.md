# PR 4: Companion FS utilities (cmp, realpath, unlink, install)

## Objective
Add the four FS utility commands `cmp`, `realpath`, `unlink`, `install` to
`@sentropic/bash-companion` as lazy `LazyCommand` descriptors with `trusted: false`,
behaviour grounded in the GNU coreutils / diffutils man pages, on the sandbox VFS.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Make-only workflow; branch work in worktree `tmp/companion-fs`.
- Commits via lane clone; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `packages/bash-companion/**`
  - `test/companion*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`
  - `host/**`
  - `wit/**`
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none declared
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/companion-fs` and scope boundaries.
  - [x] No `BRxx-EXn` exceptions needed.
- [ ] **Lot 1 — FS utility implementations**
  - [ ] `src/utils/cmp.js` (exit 0/1/2, `-b`/`-l`/`-s`/`-i`/`-n`, EOF messages)
  - [ ] `src/utils/realpath.js` (`-e`/`-m`/`-s`, `--relative-to`, `--relative-base`)
  - [ ] `src/utils/unlink.js` (exactly one operand)
  - [ ] `src/utils/install.js` (`-d`/`-m`/`-D`/`-t`/`-T`/`-v`/`-C`)
  - [ ] Wire into `src/index.js` as lazy descriptors, `trusted: false`
- [ ] **Lot 2 — Tests**
  - [ ] `packages/bash-companion/test/utils-fs.test.mjs` (per option and error path)
  - [ ] `test/companion-pr4.test.mjs` (registration, core byte-identity)
- [ ] **Lot N — Final validation**
  - [ ] `node tools/build.mjs` (core byte-identical), `node --test` companion + l1b-exec
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
