# SZ-BC2 S3a — Port D arithmetic and conditions

## Objective
Port stage D arithmetic and conditions to the candidate engine: `$(( ))` with the remaining operators, precedence and short-circuit effects, the `(( ))` command, and `[[ ]]` conditions with `!`, `&&`, `||`, groups, string, pattern and integer comparisons, `-z`/`-n` and `=~` through the existing regex engine. Check precedence, short-circuit side effects, division by zero, overflow and error diagnostics. Every construct the candidate does not model returns `sh2: unsupported`; invalid scripts give the shipped diagnostic.

## Scope / Guardrails
- Stack `feat/szbc2-s3a` on `origin/feat/szbc2-s2b` (PR #330) in `tmp/szbc2-s3a`. Commit in the local clone. Merge the PR #330 work-accounting fix before delivery if it moved.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- Use at most 850 changed lines in this slice and 150 per commit, merge commit excluded. Use only Rust, Node and shell.
- Bounded work per poll (16 × max(fuel, 16) ticks), no recursion on input-controlled depth, no panic paths, no `core::fmt`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs`
  - `test/szbc2.test.mjs`
  - `test/cases/szbc2/**`
  - `test/parity/szbc2.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
  - `size-budget.json`
  - `.track/**`
  - `bench/**`
  - `tools/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/**`
  - `test/**`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.
  - S3a-EX1 `kernel/src/fiber/param.rs`: `push_escaped` becomes `pub(crate)` so the candidate reuses the shared pattern and regex escape. Impact: visibility only, the shipped core stays byte-identical. Rollback: revert the one line and its candidate caller.

## Feedback Loop
Slice S3a of SZ-BC2 §6.2. Stop at the last fully tested seam if the slice does not fit, with a measured split proposal.

## Plan / Todo (lot-based)
- [x] Lex `((`, `[[` operators and widen `$(( ))` to every operator the shared evaluator accepts.
- [x] Lower `(( ))` and `[[ ]]` with short-circuit jumps, patterns and `=~`; kernel tests per seam.
- [x] Record oracle snapshots for stage D cases and replay them on both cores at every fuel, with a stage D fuzz.
- [x] Rebuild, verify byte-identical release output and R4 delta, run parity and size tests.
- [x] Merge the PR #330 work-accounting fix: `TEST` arithmetic, pattern, integer and regex calls run under `bc_step`.
- [x] Resolve review-332-r1: command-like or blank-run `(( ))` bodies and `-z`/`-n` before a binary operator are
  unsupported; pattern escapes and `(( ))` bodies escape `maxStringLength`; rows replay shipped vs candidate at fuel 1, 7, 4096 and max.
- [x] Merge the PR #330 round-3 fix: `TEST` shared calls run to completion as the one crossing step, so no
  `sh2: unsupported` appears after an effect; long arithmetic, integer, pattern and `<` rows after `echo before; foo;`
  replay on both cores at every fuel.
- [x] Resolve review-332-r2: `[[ ]]` primaries write a private truth register published at the closing mark;
  `<`/`>` skip their common prefix one charged chunk per tick; a regex operand over one scan step and more than one
  scan step of pending `&&`/`||` sites are unsupported at compile time.
