# Feature: L6a-2 `unset` and scope-unwind invariants

## Objective
Land slice L6a-2 of `spec/lots/L6a.md` (§2.4, §4.1 item 5, §5.5, §6 Cases `12`-`15`,
`40`, `42`, `47`, `57`): the `unset` builtin (`-v`, `-f`, `-n`, variable-first
rule, same-frame value-unset, cross-frame cell retire with a `fully_unset`
tombstone, prefix temp-env peel, associative and sparse indexed subscripts) on
the existing `no_std` kernel, stacked on `feat/l6a-1b` (PR #132).

## Scope / Guardrails
- Scope limited to `unset` and the scope-unwind state it needs; zero host JavaScript bytes.
- Branch work in worktree `tmp/l6a-2` on `feat/l6a-2`; commits land through a local clone bundle (conductor fetches).
- No AI/agent attribution in commits; English messages; each commit at most 150 changed lines.
- Zero Python. Release builds only, one cargo compilation machine-wide.
- PR budget: at most 1,300 changed lines (target) / 1,500 (hard cap); core cap `<= +4,500 B` raw / `<= +1,800 B` gzip over the stacked base (gzip 446,695 by `gzip -9c`).
- Divergence rows `V42` (`D-L6a-2`), `V43` (`P-L6a-2`), `V44` (`P-L6a-11` + `S-L6a-5`), `V45` (`P-L6a-13`) are registered here (next free numbers on the stacked base).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/unset.rs`, `kernel/src/fiber/unset_tests.rs` (new), `kernel/src/fiber/decl_tests.rs` (`check` visibility only)
  - `kernel/src/fiber/scope.rs`, `kernel/src/fiber/vm.rs`, `kernel/src/fiber/array.rs`, `kernel/src/fiber/decl.rs` (`ref_end` visibility), `kernel/src/fiber/xform.rs` (`${r@a}` on a nameref)
  - `kernel/src/fiber.rs` (module declarations only)
  - `test/cases/l6a/**`
  - `test/parity/l6a.test.mjs`, `test/parity/exclusions.json` (rows `V42`-`V45` and any minimal deferral)
  - `test/l6a-security.test.mjs`
  - `DIVERGENCES.md` (rows `V42`-`V45` only)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `Cargo.toml`, `Cargo.lock`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `host/**`, `wit/**`, `tools/**`, `harness/**`, `size-budget.json`
  - `kernel/src/limits.rs`, `kernel/src/mem/**`, `kernel/src/glob/**`, `kernel/src/regex/**`
  - `kernel/src/shell.rs`, `kernel/src/cmd/**`, `kernel/src/glue/**`
  - `kernel/src/fiber/syntax/**`, `kernel/src/fiber/sites.rs`
  - `test/cases/**` outside `test/cases/l6a/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/builtins.rs`, `kernel/src/fiber/xform.rs`, `kernel/src/fiber/vars.rs`
- **Exception process**:
  - Declare exception ID `BR06a2-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Merge `origin/main`; baseline release build; core gzip 446,695.
- [x] **Lot 1 — Oracle cases and divergence rows**
  - [x] Cases `12`-`15`, `40`, `42`, `47`, `57` recorded with the black-box adapter; rows `V42`-`V45`.
- [x] **Lot 2 — `unset` implementation**
  - [x] Variable-first, flags, nameref, subscripts, cell retire, temp-env peel.
  - [x] Native tests (`>= 20`), parity file wiring, direct divergence assertions.
- [ ] **Lot N — Final validation**
  - [ ] Merge `origin/main`; size gate as CI does; release build green.
  - [ ] Gzip and R4 delta recorded in `tmp/REPORT.md`; bundle written to `tmp/lane.bundle`.
