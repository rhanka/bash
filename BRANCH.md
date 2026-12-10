# Feature: L6a-1 scope extensions and declarations

## Objective
Implement `declare`/`typeset` scalar declarations per `spec/lots/L6a.md` §5.1 (slice L6a-1, §2.4): full option parsing with invalid-option and invalid-identifier diagnostics, attribute flags (`-i`/`-l`/`-u`/`-r`/`-x`/`-n` and their `+` forms, `+a` literal suppression), scalar and bare operands, fatal direct readonly assignment, and function-local binding with `-g`. `local` (§5.2), declaration subscript and array-target operands, array-literal conversion checks, nameref resolution on declaration writes, and declared-unset/`SavedCell` attribute restoration moved to `tmp/local-array-followup.patch` (conductor directed split for the §2.4 slice core caps, round-5 review; V32, V34, V36, V39–V41 deferred). `readonly`/`export` (§5.3–§5.4) moved to the L6a-1b follow-up patch at `tmp/readonly-export-followup.patch` (conductor split for the 1,500-line cap, round-2 review Finding 4); they and `local` keep their pre-L6a-1 legacy paths in `vm.rs`/`scope.rs` here, and declaration array literals run the shared literal fill. The `declare -g` hidden-global update (V31) and the transactional declaration caps with rollback (V33) moved to `tmp/declare-g-caps-followup.patch` (round-3 split for the same cap); `-g` here targets the global when unshadowed and otherwise sets the visible binding, and declaration limits keep the generic kernel failures with no rollback.

## Scope / Guardrails
- Scope limited to the declaration builtins in the `no_std` kernel; zero host JavaScript bytes.
- Branch work in worktree `tmp/l6a-1` on `feat/l6a-1`; commits land through a local clone bundle (conductor fetches).
- No AI/agent attribution in commits; English messages; each commit at most 150 changed lines.
- Zero Python. Release builds only, one cargo compilation machine-wide.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/scope.rs`
  - `kernel/src/fiber/array.rs`
  - `kernel/src/fiber/xform.rs`
  - `kernel/src/fiber/vars.rs`
  - `kernel/src/fiber/decl.rs` (new)
  - `kernel/src/fiber/decl_tests.rs` (new)
  - `test/cases/l6a/**`
  - `test/parity/l6a.test.mjs` (new)
  - `test/parity/exclusions.json` (append decided V31–V41 rows only)
  - `DIVERGENCES.md` (append decided V31–V41 rows only)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `Cargo.toml`
  - `Cargo.lock`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `host/**`
  - `wit/**`
  - `tools/**`
  - `harness/**`
  - `kernel/src/limits.rs`
  - `kernel/src/mem/**`
  - `kernel/src/glob/**`
  - `kernel/src/regex/**`
  - `kernel/src/num/**`
  - `kernel/src/format/**`
  - `kernel/src/fs.rs`
  - `kernel/src/shell.rs`
  - `kernel/src/cmd/**`
  - `kernel/src/glue/**`
  - `kernel/src/fiber/syntax/**`
  - `kernel/src/fiber/sites.rs`
  - `test/cases/**` outside `test/cases/l6a/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber.rs` (only for a `Fail` variant if `CmdLimit` proves insufficient; declared here, not expected)
- **Exception process**:
  - Declare exception ID `BR06a1-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `BR06a1-EX1`: `kernel/src/fiber/subst_tests.rs` (one assertion). Reason: L6a §5.1.2 makes assignment to a readonly variable through `declare` fatal (oracle-pinned, Case `l6a/05`), superseding the pre-L6a recoverable expectation. Impact: test-only, one expected stdout value. Rollback: revert the single assertion.
- `BR06a1-EX2`: withdrawn in the round-3 split. The `kernel/src/fiber.rs` `Fail::DeclLimit` variant and its `end_fail` finish mode moved with the transactional caps (V33) to `tmp/declare-g-caps-followup.patch`; `fiber.rs` is unchanged from `main` here. Re-declare this exception when that patch lands.
- Split seam (spec §2.4 pre-authorized): `-f`/`-F` function listing formatters deferred to L6a-1b (V35), `declare -p`/bare `-a`/`-A` listing formatters deferred to L6a-1b (V37), and bare `declare`/`typeset` listings deferred to L6a-1b (V38); the parse rejects `-f`/`-F`/`-p` (declare/typeset) as invalid options with no side effects until L6a-1b, and the bare listings print nothing. Bare `local` listings stay (scope.rs print_locals, L5-owned). Case `l6a/04` covers spec step 4#0 (`-g`) only; oracle steps 4#1–4#4 live in `l6a/04b` (V35). Case `l6a/02` keeps the oracle `-p` steps under V37; Cases 1, 4, 5, 16 keep their non-listing coverage strict.
- Split seam (conductor, round-2 review Finding 4): the whole `readonly`/`export` L6a semantics (Cases 08–11, 44, 48 and their native tests) move to the L6a-1b follow-up patch `tmp/readonly-export-followup.patch`; here they run the restored pre-L6a-1 legacy paths (`DeclareFlags`/`apply_declare_item` in `vm.rs`, `local_prelude` in `scope.rs`). V32/V33/V38 texts are trimmed to the `declare`/`typeset`/`local` scope that stays.
- Split seam (conductor, round-3 review): the `declare -g` hidden-global block (`mutate_hidden` and the binding swap in `decl.rs`, the hidden-cell helpers in `scope.rs`, Case 43 and the hidden-global native tests, V31) and the transactional caps block (undo logs, prefixed limit diagnostics, `Fail::DeclLimit`, the caps tests, V33) move to `tmp/declare-g-caps-followup.patch`. The `SavedCell` unset-lifecycle fields (`local_declared`, `fully_unset`, `temp_env_revealed`) and the shared-quoting refactor in `xform.rs` move with them (`xform.rs` stays at its `main` form here). Apply the round-5 patch first in L6a-1b, then the round-3 patch, then the round-2 `readonly`/`export` patch on top of it.
- Split seam (conductor, round-5 review): the whole `local` L6a completion (Cases 06, 07, V39), declaration subscript operands (Cases 05b, 16, 52; V34, V36, V40), scalar writes to array targets, array-literal conversion checks and fatal literal readonly handling (Cases 03, 05; V40), nameref resolution on declaration writes including readonly-referent, circular-chain and inert-nameref marking (V32), and declared-unset with `SavedCell` declared/exported restoration (V41) move to `tmp/local-array-followup.patch`; here `local` runs its L5 legacy path, declaration subscript operands reject as invalid identifiers (exit 1, no store), scalar writes to array names store beside the array, and array literals run the shared literal fill. Their native tests and direct parity tests move with them. Before/after core bytes by the review file method in `tmp/REPORT-fix5.md`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l6a-1` on `feat/l6a-1` and scope boundaries.
  - [x] Baseline build; record core gzip size and R4 panic-site count.
- [x] **Lot 1 — Declarations (L6a-1)**
  - [x] `VarAttrs::DECLARED`/`INERT_NAMEREF`, extended `SavedCell` in `scope.rs` (declared/exported restoration; shared quoting moved to the round-3 follow-up patch with the deferred listings).
  - [x] New `decl.rs`: option parsing, operand apply (scalar, subscript, literal). (`-f`/`-F` formatters deferred to L6a-1b, V35; associative subscripts keep the raw key, V36; `-p`/bare `-a`/`-A` listings deferred to L6a-1b, V37; bare `declare` listings deferred to L6a-1b, V38; `readonly`/`export` in the L6a-1b follow-up patch; hidden-global `-g` update, V31, and transactional caps, V33, in `tmp/declare-g-caps-followup.patch`.)
  - [x] Rewire `vm.rs` dispatch (`try_shell_builtin`, `exec_assign_builtin`); remove L4 `DeclareFlags` scaffolding.
  - [x] Oracle cases in `test/cases/l6a/` with recorded snapshots; `test/parity/l6a.test.mjs`.
  - [x] Lot gate (narrow): release build, `cargo test` for touched modules, `node --test test/parity/l6a.test.mjs`.
- [x] **Lot fix3 — Round-3 second split (hidden `-g` + caps out)**
  - [x] Move the hidden-global and caps blocks, their cases and tests, and the `xform.rs` quoting refactor to `tmp/declare-g-caps-followup.patch`; V31/V33 recorded as deferred.
  - [x] Shrink kept code: inline `elem0`, shared `assoc_elem`, clear-mask-only `apply_flag_attrs`, dead test helpers removed.
- [x] **Lot fix4 — Round-4 gzip shrink (no behaviour change)**
  - [x] Fold element lookup, final-value and store tails into shared helpers; share diagnostics and dispatch prechecks; unify the assign-builtin operand loop; sort the local listing by name without paired clones. Before/after core bytes in `tmp/REPORT-fix4.md`.
- [x] **Lot fix5 — Round-5 directed split for the §2.4 slice core caps**
  - [x] Keep `declare`/`typeset` scalar declarations only; route `local` back to the legacy assign-builtin path and move subscript operands, array-target scalar writes, literal conversions, nameref resolution (with inert marking), and declared-unset/`SavedCell` attribute restoration, with Cases 03, 05, 05b, 06, 07, 16, 52 and their tests, to `tmp/local-array-followup.patch`; V32/V34/V36/V39–V41 recorded as deferred. Before/after core bytes in `tmp/REPORT-fix5.md`.
- [x] **Lot N — Final validation**
  - [x] Release build green; gzip size delta and R4 delta recorded in `tmp/REPORT.md`.
  - [x] Lane-clone commits (at most 150 lines each) bundled to `tmp/lane.bundle` for the conductor.
