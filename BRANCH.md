# Feat: L4-2 parameter expansion, arrays in expansion, nounset, IFS splitting and quote removal

## Objective
Land Slice L4-2 of `spec/lots/L4.md`: all `ParamOp` operators over scalars, positional parameters, indexed and associative arrays, the word-producing `"$@"` / `"${a[@]}"` matrix, exact `nounset` checks, `IFS` word splitting and quote removal, evaluated in the kernel with explicit stacks. Group B (18 parity cases) passes and cases 50-52 match their bash-correct `V11`, `V12`, `V14` witnesses.

## Scope / Guardrails
- Scope limited to Slice L4-2 (`kernel/src/fiber*`, `test/parity/l4.test.mjs`, `DIVERGENCES.md`, `test/parity/exclusions.json`, and `BRANCH.md`).
- Make-only workflow; branch work in worktree `tmp/l4-2` (`feat/l4-2`), from `main` 522d43d.
- Commits via `make commit`; no AI/agent attribution (hook + CI); each commit at most 150 changed lines.
- Zero Python, zero third-party dependencies/crates, no writes to `/tmp`, all new text in English.
- Kernel-only change: `+0 B` of host JS (`B_cold <= 58,000`, `M1 <= 25 ms`).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/**`
  - `test/parity/l4.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `test/cases/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- **BR05-EX1** (owner-decided conditional paths `DIVERGENCES.md` and `test/parity/exclusions.json`):
  - **Reason:** The owner decisions of 22/11 (Q1, Q2, Q4) require the `V11`, `V12` and `V14` rows (spec §3.4) and their `divergences` map entries; the 21 `pending-l4-2` case exclusions must be removed once Group B passes.
  - **Impact:** Adds three rows to `DIVERGENCES.md`; adds `"V11": "sandbox"`, `"V12"` and `"V14": "upstream-defect"`, and removes the `pending-l4-2` entries from `test/parity/exclusions.json`. Only `l4/*` cases are affected.
  - **Rollback:** Revert both files to `main`.

- **BR05-EX2** (conditional path `kernel/src/glob/engine.rs` and `kernel/src/glob/tests.rs`, review of PR #49):
  - **Reason:** `${x//pat/rep}` restarted an NFA scan at every start position (quadratic CPU before the work limit); the fix belongs in the glob engine.
  - **Impact:** `replace_glob` First/All modes use one leftmost-longest forward scan per match, carry the step counter, and charge at least 1 unit per search; results are unchanged.
  - **Rollback:** Revert both files to `main`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/l4-2`, branch `feat/l4-2` from `main` 522d43d; hooks installed.
  - [x] Scope boundaries and `BR05-EX1` declared.
- [x] **Lot 1 — Parameter operators (`param.rs`)**
  - [x] Explicit-stack word evaluator for operand words (no Rust recursion on nesting).
  - [x] Default/assign/error/alternative, length, substring, pattern removal/replacement, case modification, transforms, indirection, keys, prefix names, `nounset`.
- [x] **Lot 2 — Word-producing matrix and `IFS` splitting (`split.rs`)**
  - [x] Quoted and unquoted `$@`, `$*`, `${a[@]}`, `${a[*]}` with prefix/suffix, `smartWordSplit`, quote removal.
  - [x] Literal `declare -a z=(1 $v)` splits `$v`; pipeline stages keep their own shell state.
- [x] **Lot 3 — Tests, divergences and final validation**
  - [x] Native unit tests, Group B parity, `V11`/`V12`/`V14` witnesses in `test/parity/l4.test.mjs`.
  - [x] `make check` green; WASM size delta and `measure-l2` reported.

## Validation
- Group B: 18/18 parity cases pass; cases 50-52 match their `V11`/`V12`/`V14` witnesses (21/21).
- `make check` green (762 pass, 0 fail); `B_cold` 57,646 (+0 B JS); `M1` median 24.5 ms.
- WASM `kernel.core.wasm` 793,657 → 892,068 B (+98,411 B).
