# feat: declare listings (V35, V37, V38, V41, V110)

## Objective
Implement `declare -p`, `declare -f`/`-F`, bare `declare`/`typeset` listings and reject valueless subscript operands (`declare a[0]`) matching just-bash 3.6.0, retiring V35, V37, V38, V41 and V110.

## Scope / Guardrails
- Scope limited to declaration builtins in the kernel (native and bc2 paths) plus parity cases and divergence bookkeeping.
- Size-first: reuse existing shell var/func table formatting and quoting helpers; no new dependencies.
- Commits via local lane clone bundle; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/decl.rs`
  - `kernel/src/fiber/decl_tests.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/arrays.rs`
  - `kernel/src/fiber/bc2/s7a_tests.rs`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
  - `test/parity/declare-list.test.mjs`
  - `test/parity/l6a.test.mjs`
  - `test/cases/declare-list/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/scope.rs`
  - `kernel/src/fiber/xform.rs`
  - `kernel/src/fiber/bc2/dispatch.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm worktree `tmp/<slug>` and `harness check branch`.
  - [ ] Confirm scope boundaries and declare `BRxx-EXn` exceptions if needed.
- [ ] **Lot 1 — Declare listings**
  - [ ] Implement `declare -p` scalar/array formats, filters and missing-variable diagnostic.
  - [ ] Implement `declare -f`/`-F` function listings and bare `declare`/`typeset` listings.
  - [ ] Reject valueless subscript operands (`declare a[0]`) in native and bc2 paths.
  - [ ] Lot gate: `cargo test` (touched tests) + `node tools/build.mjs` + parity tests
- [ ] **Lot N — Final validation**
  - [ ] `tools/size-gate.mjs` per namedBuild recipe; attribution check green.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
