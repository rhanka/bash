# Feature: L5-1 program handle, function frames, `local` cell stack, `return`, loop control, namerefs

## Objective
Slice L5-1 of `spec/lots/L5.md` (§2): share the parsed program through `Vm.cur: KRc<Program>` and
`FuncBody` (behaviour-neutral), replace `Frame::FuncCall` with `FuncFrame`, run `local` as a dynamic-scope
cell stack, add `return`, carry `break`/`continue` across function frames and pipeline stages, and resolve
namerefs on assignment with the fixed 100-link chain cap.

## Scope / Guardrails
- Scope limited to the kernel interpreter (`kernel/src/fiber.rs`, `kernel/src/fiber/**` as §3.1 lists)
  and the L5 test files.
- Branch work in worktree `tmp/l5-1`, branch `feat/l5-1`, from `main` `149f45a`.
- Commits ≤ 150 changed lines each (BRANCH.md excepted); no AI/agent attribution (hook + CI).
- Zero Python. All new text in English. Clean room (Room 2): no reference source is read or run.
- Slice size: target ≤ 1 300 changed lines, cap 1 500, tests included. Core Wasm share ≤ +15 KB (§8.2).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/scope.rs`, `kernel/src/fiber/scope_tests.rs`
  - `kernel/src/fiber/testcmd.rs`
  - `kernel/src/fiber/program.rs`
  - `kernel/src/fiber/vars.rs`, `kernel/src/fiber/param.rs`, `kernel/src/fiber/expand.rs`,
    `kernel/src/fiber/array.rs`, `kernel/src/fiber/subst.rs`, `kernel/src/fiber/redir.rs`
    (only where scopes and namerefs reach them)
  - `test/l5-*.test.mjs`, `test/parity/l5.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `host/**`, `wit/**`, `harness/**`, `tools/**`
  - `kernel/src/glob/**`, `kernel/src/regex/**`, `kernel/src/num/**`, `kernel/src/format/**`,
    `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/src/shell.rs`,
    `kernel/src/cmd/**`, `kernel/src/glue/**`, `kernel/src/fiber/sites.rs`
  - `DIVERGENCES.md`, `test/cases/**`, `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/syntax/**` (L5-1 needs no grammar change)
  - `kernel/Cargo.toml`, `Cargo.lock`
- **Exception process**:
  - Declare exception ID `BR07-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- BR07-EX1 (kernel/src/cmd/mod.rs, forbidden): merging main brought PR #62, whose fiber/cond.rs and
  fiber/test_builtin.rs call kbox_unsize!, which #![forbid(unsafe_code)] in fiber.rs rejects. A 4-line
  safe helper cmd::dyn_frame keeps the unsafe block in cmd. Impact: none on behaviour. Rollback: revert the helper and the two call sites.
- BR07-EX2 (test/parity/exclusions.json, forbidden): excludes the L5 oracle case 06, whose script pipes
  through env and sort (a later lot). Impact: the case is not replayed until then. Rollback: drop the entry.
- attention: the Room-1 snapshots of §6 Group A (`test/cases/l5/*`) are not on `main`; Room 2 may not
  record them (§1). Gate 2 for cases 1-14 and 65 waits for Room 1; the slice asserts the spec text in
  `test/l5-*.test.mjs` and native tests meanwhile.
- attention (review note, private renames allowed by §4): `FuncFrame` carries no `loop_base` (the loop
  depth is counted dynamically over the frame stack) and `SavedCell` no `attrs` (attributes are global,
  §5.2 item 6). `break`/`continue` bad arguments end the script through `Flow::Exit` after a `diag`
  line instead of a `Fail::LoopArg` variant: the formatted failure cost about 9 KB of core Wasm.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/l5-1`, hooks on, scope declared.
- [x] **Lot 1 — Program handle (behaviour-neutral)**
  - [x] `Vm.cur: Option<KRc<Program>>`, `FuncBody { prog, body, redirs }`, explicit frame-popping `Drop`.
- [x] **Lot 2 — Function frames and scopes**
  - [x] `FuncFrame`, `FUNCNAME` / `BASH_LINENO` / `BASH_SOURCE` views.
  - [x] `local` cell stack, `declare`/`typeset` local inside functions.
  - [x] `return`, `break`/`continue` across frames, bad-argument fatals.
  - [x] Namerefs on assignment, 100-link cap, invalid targets.
- [x] **Lot 3 — Tests and gates**
  - [x] ≥ 25 native tests, `maxCallDepth` caps test, 10 000-deep drop test.
  - [x] `make check`, size delta, M1 back to back against `main`.
- [x] **Lot 4 — L5-1 pre-merge fixes (§9.3)**
  - [x] Subshell `parent_in_loop` unwinding on `(break; ...)` / `(continue; ...)` with trailing commands.
  - [x] `inner_loops == 0` checked before `break`/`continue` arg validation, `+N` support, and `unwind_scope_exit`.
  - [x] Pre-charged `restore_credit` (no `set_cap(u64::MAX)`), `maxArrayElements` on `call_stack`/`opts.args`, `#![forbid(unsafe_code)]`, 10 000-depth reached/reused tests, and `M1` hot-path outlining.
- Results: core Wasm 856 223 B (gzip 336 820 B) against 838 704 B on `main`; `l5-perf` median 12.71 ms (ceiling 25 ms); JS budgets equal to `main`.
