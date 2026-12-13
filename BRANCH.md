# Feat: L9a-2 S1 — same-fiber argv entry, return and unwind

## Objective
Run one nested command on the requesting fiber itself (§3.1): a `CmdFrame` asks for an owned argv,
the VM parks the wrapper on a budgeted continuation, enters an isolated child scope, dispatches the
argv through the existing resolver/builtin/invoke paths and hands the wrapper exactly one status.

## Scope / Guardrails
- Scope limited to the nested-command request, the VM continuation and the child-scope unwind.
- Make-only workflow; branch work in worktree `tmp/l9a2-s1`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Slice budget: spec L9a-2 §2 plans 850 changed lines and 1.5 KiB gzip for S1; commits stay under
  150 hand-written lines each (recorder snapshots excepted).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/mod.rs` — the `CmdPoll::Request` outcome and its owned argv payload.
  - `kernel/src/fiber.rs` — parking a requesting frame on first and resumed poll.
  - `kernel/src/fiber/vm.rs` — `Frame::Nested`, `Vm` nested state, the phase machine and unwind.
  - `kernel/src/fiber/{fdio,fd_sched,cond,test_builtin,testcmd}.rs` — the I/O bookkeeping that moves
    with the parked wrapper and the test-only `__nested`/`__nestede` requester.
  - `kernel/src/fiber/nested_tests.rs` — scoped VM/frame tests for this slice.
  - `test/cases/l9a2-s1/**`, `test/parity/l9a2-s1.test.mjs` — recorded oracle cases and runner.
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs` (the conductor owns caps and raises)
  - `host/**`, `packages/**`, WIT and build scripts
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, `test/cases/**` outside `test/cases/l9a2-s1/`,
    `tools/parity-record.mjs` and the reference material
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only with conductor approval.
- **Exception process**:
  - Declare exception ID `L9a2S1-EXn` in `## Feedback Loop` before touching any conditional/forbidden
    path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` on L6a-3 `exec_script` / `enter_child_program` / `Frame::ScriptEnd`:
  absent on this base, so `Dispatch::Script` still reports 127 and `command`/`builtin`/`exec` remain
  unimplemented (L6a owns them). Reported in `tmp/REPORT.md`, no local workaround.
- conductor/owner: `clarification` on the core gzip delta: S1 costs +3.8 KiB against the base CI
  build, above the 1.5 KiB planning stop line and above the no-growth row. The PR rows pass under
  the existing caps; only the conductor can raise or re-scope.
- conductor/carbon: review `review-163-r1-carbon` raised four blocking findings. Finding 1 was a
  real defect (a suspended builtin left the marker on the next phase with an empty command word) and
  is fixed forward; findings 2–4 describe behaviour this slice already had, now pinned by direct
  tests and by the recorded child-scope case. No divergence row, no exclusion row, no size raise.
  Finding 1's ordering claim holds for the reference, but the divergence it points at sits in the
  top-level `dispatch()`: recorded probes show just-bash resolving a `PATH` script before a regular
  builtin (`echo` shadowed by an executable `/work/echo`) and after a special one (`export`
  unaffected), while this kernel has always run `PRE` → functions → `POST` → `LOOK` and the nested
  path mirrors it on purpose (§3.1 runs the same resolver). Moving `LOOK` ahead of `POST` belongs to
  `dispatch()` and to the lot that can run a VFS script (`Dispatch::Script`, L6a-3); inside
  `step_nested` alone it would make `__nested echo` disagree with `echo` in the same shell, and
  before L6a-3 every shadowed regular builtin would answer 127 instead of running.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9a2-s1`, base `ba090cfa56`, shared cargo target via `dist/target`.
  - [x] Confirm scope boundaries; no exception needed.
  - [x] Record the oracle case with `tools/parity-record.mjs` and the just-bash adapter.
- [x] **Lot 1 — Request and parking**
  - [x] `CmdPoll::Request { argv, stdin }` and the `NestedStdin` input policy.
  - [x] `Fiber::park_nested` on first and resumed poll, moving the stdin lease and I/O bookkeeping.
- [x] **Lot 2 — Child scope and dispatch**
  - [x] `Frame::Nested` continuation with the `N_INIT`/`N_PRE`/`N_POST`/`N_LOOK`/`N_DISPATCH`/`N_END`
        phases, the resumable `PathSearch` and the `nested_resolve`/`nested_cache` handoff.
  - [x] `ShellState` save/restore kept on `Vm::nested_state`, `maxCommandCount`/`maxExecDepth` charges.
- [x] **Lot 3 — Return and unwind**
  - [x] One status back to the wrapper, `retarget_marker` for builtins that push frames, `exit`,
        `return` and fatal failures stopping at the nested boundary.
- [x] **Lot 4 — Tests and parity**
  - [x] `kernel/src/fiber/nested_tests.rs` (fuel 1 and host-response cases).
  - [x] `test/cases/l9a2-s1/child-scope-fd-lease.*` recorded from the oracle, `test/parity/l9a2-s1.test.mjs`.
- [x] **Lot 5 — Final validation**
  - [x] `cargo test -p sentropic-bash-kernel --lib --features test-commands` green (824 tests).
  - [x] `node tools/build.mjs`, `node test/parity/l9a2-s1.test.mjs`, `make size` (PR rows).
  - [ ] Full `make check` is CI's job; owner review and merge.
- [x] **Lot 6 — Review 163 R1 (blocking findings)**
  - [x] Finding 1: a builtin that suspended inside the child scope left the marker on the *next*
        phase with an empty command word, so the resume answered `bash: : command not found` (127).
        The marker now keeps the phase in flight and moves to `N_DISPATCH` once the builtin has
        parked its own frame; test 06 runs both fuel budgets over a host mount.
  - [x] Finding 2: the nested command word never consults `self.vm.functions` (test 11), and both
        input policies leave the wrapper's redirection and its open-file position alone (test 07).
  - [x] Finding 3: a nested command inside a pipeline stage and a child scope opening its own nested
        scope resume through the same `step_command` path (test 08).
  - [x] Finding 4: `return`, `exit` and loop jumps stop at the nested boundary; the child scope and
        its `maxExecDepth` charge are restored (tests 09, 10).
  - [x] Recorded case `test/cases/l9a2-s1/child-scope-return-and-state.*` pins the child-scope
        return/exit/state semantics on the just-bash 3.6.0 oracle.
