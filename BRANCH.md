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
  - `kernel/src/fiber/{errexit,redir_3b,scope,unset}.rs` — nested child containment and stack boundaries.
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
- `L9a2S1-EX2` (conditional paths `DIVERGENCES.md` and `test/parity/exclusions.json`, R3 brief):
  record the existing oracle differences surfaced by the R3 probes. Impact is limited to the
  matching parity cases and their exclusions. Roll back with those cases and exclusions together.
- `L9a2S1-EX1` (conditional paths `DIVERGENCES.md` and `test/parity/exclusions.json`, review 163 R2
  finding 1, conductor instruction): reason — L9a-2 §1.4 needs a published divergence and parity
  exclusion for an observable difference this slice cannot close. Impact — one new `V64` row and one
  new `divergences` entry, no budget, gate or behaviour change. Rollback — revert both files; the
  recorded case then fails parity, which is the pre-registration state.
- subagent/agent: `blocked` on L6a-3 `exec_script` / `enter_child_program` / `Frame::ScriptEnd`:
  absent on this base, so `Dispatch::Script` reports 127 and `command`/`builtin`/`exec` remain
  unimplemented (L6a owns them). Registered as divergence `V64` (`pending-l6a-3`) with the recorded
  case `test/cases/l9a2-s1/path-lookup-order.*` and the exclusion entry, per L9a-2 §1.4.
- conductor/owner: `clarification` on the core gzip delta: S1 costs +3.8 KiB against the base CI
  build, above the 1.5 KiB planning stop line and above the no-growth row. The PR rows pass under
  the existing caps; only the conductor can raise or re-scope.
- conductor/carbon: review `review-163-r1-carbon` raised four blocking findings. Finding 1 was a
  real defect (a suspended builtin left the marker on the next phase with an empty command word) and
  is fixed forward; findings 2–4 describe behaviour this slice already had, now pinned by direct
  tests and by the recorded child-scope case. No divergence row, no exclusion row, no size raise.
  Finding 1's ordering claim holds for the reference, but the divergence it points at sits in the
  top-level `dispatch()`: recorded probes show just-bash resolving a `PATH` script before the
  commands this kernel resolves through its registry (`echo`, `pwd` shadowed by an executable
  `/work/echo`) and after a special one (`export` unaffected), while regular builtins (`test`,
  `type`) win in both engines. Moving `LOOK` ahead of `POST` belongs to `dispatch()` and to the lot
  that can run a VFS script (`Dispatch::Script`, L6a-3); inside `step_nested` alone it would make
  `__nested echo` disagree with `echo` in the same shell.
- conductor/gpt: review `review-163-r2-gpt` filed two blocking findings. Finding 2 (child `EXIT`
  traps discarded on `Frame::Nested`) is a real defect and is fixed (§3.1 resolves traps inside the
  active child scope); finding 1's observable part is the missing L6a-3 dispatch, now registered as
  `V64` with the recorded case and the exclusion entry. No dispatch reorder, no cap raised.
  The round-2 note on the `fd_sched` `CmdPoll::Request` arm has no producer on this base (the only
  requester is the test-only `__nested`, which a child scope cannot resolve), so that regression
  lands with S3/S4, whose `env`/`xargs` are the first registered requesters.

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
- [x] **Lot 7 — Review 163 R2 (blocking findings)**
  - [x] Finding 2: `exit_fire_for` never recognised `Frame::Nested`, so a trap the child scope set
        was dropped by the `N_END` restore. `step_nested` now runs the child's `EXIT` action with
        the child's status before it restores the wrapper's trap table (test 12:
        `child-exit:3`, `wrapper:3`, then the parent trap at script end only).
  - [x] Finding 1: L6a-3 is absent, so no dispatch order changes here. Registered `V64`
        (`pending-l6a-3`) in `DIVERGENCES.md`, the `test/parity/exclusions.json` entry and the
        recorded `test/cases/l9a2-s1/path-lookup-order.*` case (exception `L9a2S1-EX1`), with exact
        kernel assertions in `div_v64_executable_files_wait_for_l6a_3` and its negative controls
        (`type`/`export` builtins and a non-executable file agree with the oracle).
  - [x] The R2 note on partial-read cursors has no reachable command on this base (`read` and
        `mapfile` are still unimplemented PRE entries, and `head` pulls whole input chunks), so the
        shared-cursor evidence stays test 07; noted in `tmp/REPORT-fix-r2.md`.
- [x] **Lot 8 — Review 163 R3 (blocking findings)**
  - [x] Read the final child status after the EXIT handler and continue command lookup when a
        builtin is unavailable. Park the return phase before a builtin can unwind.
  - [x] Contain fatal errors, invalid loop jumps, variable scope scans and subshell loop detection
        at the nested boundary. Restore parked wrapper state during fatal unwind.
  - [x] Record the reference probes and test the real same-fiber requester at fuel 1. Reuse V29
        for traps and register the pre-existing builtin and lexer gaps as V65 and V66.
