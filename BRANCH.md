# Feature: L6a-3 command dispatch and runtime programs

## Objective
Implement the L6a-3 dispatch, exec replacement, child-script isolation, and bounded runtime program reads specified in L6a.

## Scope / Guardrails
- Use the clean committed stack on top of `origin/feat/l6a-2`, which carries `origin/main`.
- Record Room 1 snapshots with the black-box oracle. Build in release mode with shared Cargo targets.
- Commit in the lane clone and deliver a verified local bundle.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/fiber.rs`, `kernel/src/fiber/{vm,array,program,scope,vars,dispatch_builtins,dispatch_tests}.rs`
  - `test/{parity/l6a,l6a-caps,l6a-security,l6a-coverage}.test.mjs`
  - `test/l5-eval-source.test.mjs` for superseded runtime limit diagnostics.
- **Forbidden Paths**
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `host/**`, `wit/**`, `tools/**`, `size-budget.json`, `kernel/src/limits.rs`
- **Conditional Paths**
  - `test/cases/l6a/**`, `DIVERGENCES.md`, `test/parity/exclusions.json` for Room 1 registration.
  - `kernel/src/fiber/{builtins,errexit,expand,fd_sched,host_read,opts,redir,shopt,source_io,unset}.rs` for L6a-3 wiring only.
  - `kernel/src/fiber/{opts_tests,redir_tests}.rs` for updated exec and shopt behavior.

## Merge
- `feat/l6a-3` merges `origin/feat/l6a-2` (`5c9992f8a`, `origin/main` included).
- Divergence rows `V42`-`V47` and `V48`-`V51` belong to the branches merged in (`l16ca`, `l6b1`/train 3, L6a-2). This branch owns rows `V52`-`V59`, renumbered from `V46`-`V53`.

## Feedback Loop
- BR06a-EX1. The lane brief delegates Room 1 case recording and divergence registration. These artifacts add no shipped bytes and roll back with the slice.
- BR06a-EX2. Existing VM helper modules hold the builtin table, exec redirection policy, source resolver, read loop, expansion, trap handling and shopt behavior. Limit changes there to L6a-3 wiring. Measure the byte change with the slice and revert the changes with it.

## Plan / Todo (lot-based)
- [x] Lot 0. Clone the committed stack and merge origin/main.
- [x] Lot 1. Record and register the 17 slice cases.
- [x] Lot 2. Implement dispatch, exec replacement and bounded child and source programs.
- [x] Lot 3. Run scoped native and parity tests, run the size gate, and verify the bundle.
- [x] Lot 4. Merge `origin/feat/l6a-2`, renumber the divergence rows, and re-verify the L6a suites.
