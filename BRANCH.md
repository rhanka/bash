# SZ-BC2 S5a — Arrays and attribute scopes in the candidate engine

## Objective
Complete arrays and attribute scopes in the bc2 candidate: indexed and associative arrays (`a=(...)`, `a[i]=w`, `${a[i]}`, `${a[@]}`, `${a[*]}`, `${#a}`, `${#a[i]}`, `${#a[@]}`), and the `declare`/`typeset`/`local`/`readonly`/`export` attributes with their scoping through the existing stage save/restore.
Check `maxArrayElements` on every array build and expansion, keep empty fields distinct, and restore scope on every unwind. Every construct the candidate does not model returns `sh2: unsupported` at compile time; invalid scripts give the shipped diagnostic.

## Scope / Guardrails
- Stack `feat/szbc2-s5a` on `origin/feat/szbc2-s2b` (PR #330, stage B). Commit in the local clone `tmp/lane-clone`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time (`--features bc2`).
- Use at most 900 changed lines in this slice and 150 per commit, merge commit excluded. Use only Rust, Node and shell.
- Bounded work per poll (16 × max(fuel, 16) ticks), no recursion on input-controlled depth, no panic paths, no `core::fmt`.
- New engine code goes in a new module `kernel/src/fiber/bc2/arrays.rs` where possible, so the parallel S2c-1 redirection lane merges cleanly.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs` (only `#[cfg(feature = "bc2")]` items)
  - `test/szbc2-s5a.test.mjs`
  - `test/cases/szbc2-s5a/**`
  - `test/parity/szbc2-s5a.test.mjs`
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
  - `test/szbc2.test.mjs` (owned by the parallel S2c-1 lane)
  - `test/cases/szbc2/**` and `test/parity/szbc2.test.mjs` (owned by the parallel S2c-1 lane)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/**`
  - `test/**`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
Slice S5a of SZ-BC2 §6, row S5a. Stop at the last fully tested seam if the slice does not fit, with a measured split proposal.

## Plan / Todo (lot-based)
- [x] BRANCH.md with the slice's allowed paths (first commit).
- [x] Merge the `origin/feat/szbc2-s2b` base fixes (review-330 r1/r2/r3): every shared one-shot call, subscript assignment and `#` length included, runs to completion through `bc_step` as the one crossing step.
- [x] Arrays, subscript assignment, `@`/`*`/`#` expansions and declare/local/readonly/export attributes in bc2 (`arrays.rs`), with `maxArrayElements` on every build and expansion and scope restore on every unwind; `-p` listings reject at compile time.
- [x] Rust bc2 tests and differential node tests (status/stdout/stderr/env, fuels 1/7/4096/max) plus a random fuzz.
- [x] Oracle case + snapshots + parity test; shipped core byte-identical to the base (gzip delta 0), R4 delta 0.
- [x] Merge the S2a-2 round-1 fixes and keep the S2a-3 pipeline proofs green under the unsupported contract.
- [ ] Lower and execute stage B constructs seam by seam, each with kernel tests and differential rows.
- [x] Record oracle snapshots for stage B cases and replay them on both cores.
- [x] Merge the S2a-3 round-2 fixes and resolve every review-330-r1 finding with differential tests across fuel 1, 4096 and max.
  - Aborts skip inline bodies; a capture status stays with its command; `[[ ! ...` and unary left operands are unsupported.
  - The validator checks substitution targets.
- [x] Resolve review-330-r2/r3: no deferred work debt and no mid-run `sh2: unsupported`. A shared one-shot call
  (arithmetic, shell builtin, glob) starts with slice credit and runs to completion on the true work account: it is the
  one crossing step `s_last` of SZ-BC2 §3.2 #4, so a poll spends at most 16 × max(fuel, 16) ticks plus s_last and
  maxWorkUnits trips at one point for every fuel. Differential rows cover calls past one slice after prior effects.
- [x] Rebuild, verify byte-identical release output and R4 delta, run parity and size tests.
- [x] Resolve review-334-r1 (B1 element-0 append, B2 readonly/export literals, B3 subscript arithmetic errors) and the
  literal divergences found while testing: literals are staged (indexed) or built in place with rollback (associative),
  words keep all their fields, associative words pair, declare conversions and statuses match shipped. Keys with a
  side effect and keyed words that read the target are rejected at compile time. Rows run at fuels 1/7/4096/max.
- [x] Resolve review-334-r2 (byte parity with the shipped engine): B4 a plain `$name`/`${name}` of an indexed literal's
  own target reads the literal being built (element 0) unless the target was an array or an unquoted old value would
  glob; words mixing that read with other expansions or quoting reject at compile time. B5 a readonly violation in a
  pipeline stage or substitution ends only that stage with status 1. `readonly`/`export` ignore subscript operands.
  Rows and a fuzz run at fuels 1/7/4096/max; shipped-vs-just-bash differences are reported, not coded.
