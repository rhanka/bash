# Feature: L6a-1 scope extensions and declarations

## Objective
Implement `declare`/`typeset` and `local` per `spec/lots/L6a.md` §5.1–§5.2 (slice L6a-1, §2.4): full option parsing, extended `SavedCell` state, `declare -g` hidden-global updates, nameref resolution with readonly referent checks, and transactional declaration caps. `readonly`/`export` (§5.3–§5.4) moved to the L6a-1b follow-up patch at `tmp/readonly-export-followup.patch` (conductor split for the 1,500-line cap, round-2 review Finding 4); they keep their pre-L6a-1 legacy paths in `vm.rs`/`scope.rs` here.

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
  - `test/parity/exclusions.json` (append decided V31–V38 rows only)
  - `DIVERGENCES.md` (append decided V31–V38 rows only)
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
- `BR06a1-EX2`: `kernel/src/fiber.rs` `Fail::DeclLimit` variant and `end_fail` finish mode. Reason: L6a §4.2 item 5 / Gate 3 require completed statements to stay in `res.env` after a transactional declaration limit failure; early finishes discard the live env. Impact: declaration string caps and declaration element caps (mapped from `Fail::Elements` at the decl entry points) finish with scope unwind and the live env; external-command `Fail::CmdLimit` and all other failures finish early as before. Rollback: remove the variant, map declaration caps back to `CmdLimit`/`Elements`, and restore the early finish.
- Split seam (spec §2.4 pre-authorized): `-f`/`-F` function listing formatters deferred to L6a-1b (V35), `declare -p`/bare `-a`/`-A` listing formatters deferred to L6a-1b (V37), and bare `declare`/`typeset` listings deferred to L6a-1b (V38); the parse rejects `-f`/`-F`/`-p` (declare/typeset) as invalid options with no side effects until L6a-1b, and the bare listings print nothing. Bare `local` listings stay (scope.rs print_locals, L5-owned). Case `l6a/04` covers spec step 4#0 (`-g`) only; oracle steps 4#1–4#4 live in `l6a/04b` (V35). Case `l6a/02` keeps the oracle `-p` steps under V37; Cases 1, 4, 5, 16 keep their non-listing coverage strict.
- Split seam (conductor, round-2 review Finding 4): the whole `readonly`/`export` L6a semantics (Cases 08–11, 44, 48 and their native tests) move to the L6a-1b follow-up patch `tmp/readonly-export-followup.patch`; here they run the restored pre-L6a-1 legacy paths (`DeclareFlags`/`apply_declare_item` in `vm.rs`, `local_prelude` in `scope.rs`). V32/V33/V38 texts are trimmed to the `declare`/`typeset`/`local` scope that stays.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l6a-1` on `feat/l6a-1` and scope boundaries.
  - [x] Baseline build; record core gzip size and R4 panic-site count.
- [x] **Lot 1 — Declarations (L6a-1)**
  - [x] `VarAttrs::DECLARED`/`INERT_NAMEREF`, shared quoting in `xform.rs`, extended `SavedCell` in `scope.rs`.
  - [x] New `decl.rs`: option parsing, operand apply (scalar, subscript, literal), transactional rollback, `declare -g` hidden-global update. (`-f`/`-F` formatters deferred to L6a-1b, V35; associative subscripts keep the raw key, V36; `-p`/bare `-a`/`-A` listings deferred to L6a-1b, V37; bare `declare` listings deferred to L6a-1b, V38; `readonly`/`export` in the L6a-1b follow-up patch.)
  - [x] Rewire `vm.rs` dispatch (`try_shell_builtin`, `exec_assign_builtin`); remove L4 `DeclareFlags` scaffolding.
  - [x] Oracle cases in `test/cases/l6a/` with recorded snapshots; `test/parity/l6a.test.mjs`.
  - [x] Lot gate (narrow): release build, `cargo test` for touched modules, `node --test test/parity/l6a.test.mjs`.
- [x] **Lot N — Final validation**
  - [x] Release build green; gzip size delta and R4 delta recorded in `tmp/REPORT.md`.
  - [x] Lane-clone commits (at most 150 lines each) bundled to `tmp/lane.bundle` for the conductor.
