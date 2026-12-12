# Feature: L6a-4 stream input builtins

## Objective
Implement read, mapfile, and readarray and verify the final L6a slice against the recorded oracle.

## Scope / Guardrails
- Apply spec/lots/L6a.md and the conductor's lane brief.
- Commit in the lane clone using the repository hooks and measure the release Wasm.
- Zero Python. All new text is in English.

## Branch Scope Boundaries
- **Allowed Paths**: BRANCH.md, kernel/src/fiber.rs, kernel/src/fiber/{vm,read_builtin,read_tests,fdtab,subst,array,program,scope,vars,dispatch_builtins,dispatch_tests,unset,unset_tests}.rs, test/parity/{l6a.test.mjs,exclusions.json}, test/l6a-{caps,coverage,security,perf,fuzz}.test.mjs, test/l5-eval-source.test.mjs, DIVERGENCES.md.
- **Forbidden Paths**: host/**, wit/**, tools/**, Makefile, package.json, kernel/src/limits.rs, .github/workflows/**, .githooks/**, LICENSE, size-budget.json.
- **Conditional Paths**: test/cases/l6a/** for Room 1 snapshot registration; kernel/src/fiber/{builtins,errexit,expand,fd_sched,host_read,opts_tests,redir,redir_tests,shopt,source_io,xform}.rs for the merged L6a-3 and L6a-4 wiring.

## Merge
- `feat/l6a-4` merges `origin/feat/l6a-3` (`1c5faf614`), which carries `origin/feat/l6a-2` and `origin/main`.
- Divergence rows `V42`-`V59` belong to the branches merged in (`l16ca`, `l6b1`/train 3, L6a-2, L6a-3). This branch owns rows `V60`-`V64`, renumbered from `V55`-`V59`.

## Feedback Loop
- The brief delegates Room 1 snapshot recording and divergence registration.
- The merge keeps L6a-3's row numbering for the shared cases and moves this branch's stream rows to `V60`-`V64`.

## Plan / Todo
- [x] Merge origin/main and declare the slice scope.
- [x] Record the slice's oracle cases and register decided divergences.
- [x] Implement descriptor reads and transactional stream assignments.
- [x] Merge origin/feat/l6a-3 and reconcile the divergence numbering on the union.
- [ ] Verify scoped Rust and parity suites, release build and size gate, then bundle the branch.
