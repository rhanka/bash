# Feat: L6b-2 simple builtins (shift, directory stack, type, wait; cd/pwd fixes)

## Objective
Bring the L6b-2 simple builtins to just-bash parity: add `shift`, `dirs`/`pushd`/`popd`, `type` and
`wait`, and fix `cd` (error target, option parsing, CDPATH, HOME fallback) and `pwd -P`/`-L`.
Already-parity members (`:`, `true`, `false`) and the minimal set returning 127 in the reference
(`ulimit`, `umask`, `times`, `caller`, `enable`, `fc`, `jobs`, `fg`, `bg`, `disown`, `suspend`, `kill`)
need no change. `hash` and `help` are deferred (see report).

## Scope / Guardrails
- Scope limited to the L6b-2 builtin surface in the kernel fiber and the `pwd` kernel command.
- Make-only workflow; branch work in worktree `tmp/l6b-2`.
- Commits via lane clone bundle; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Oracle behaviour recorded black-box through `tools/parity-record.mjs` into `test/cases/l6b2/`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/**`
  - `kernel/src/cmd/pwd.rs`
  - `test/cases/l6b2/**`
  - `test/parity/l6b2.test.mjs`
  - `harness/parity/l6b2-adapter.mjs`
  - `BRANCH.md`
  - `tmp/REPORT.md` (not committed)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` (only if a justified oracle divergence is recorded)
  - `test/parity/exclusions.json` (only if a justified oracle divergence is recorded)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree and branch scope.
  - [x] Inventory lot builtins against the oracle (black-box probes).
- [ ] **Lot 1 — shift, wait, cd/pwd fixes**
  - [ ] `shift` semantics (parse, errors, positional sync).
  - [ ] `wait` accepts all arguments with status 0.
  - [ ] `cd` target error message, `-L`/`-P`/`-e`/`--` parsing, HOME fallback, CDPATH.
  - [ ] `pwd -P` physical path, `-L` logical.
  - Lot gate: `cargo test` for touched modules.
- [ ] **Lot 2 — Directory stack (dirs/pushd/popd)**
  - [ ] Stack state in the fiber, saved/restored with subshell state.
  - [ ] Oracle flag and error behaviour.
- [ ] **Lot 3 — type**
  - [ ] Classification (keyword, function, builtin, file), `-a`/`-t`/`-p`/`-P`.
- [ ] **Lot 4 — Parity cases and final validation**
  - [ ] Record oracle snapshots under `test/cases/l6b2/`; add `test/parity/l6b2.test.mjs`.
  - [ ] Rebuild with `node tools/build.mjs`; run narrow tests; report size delta.
