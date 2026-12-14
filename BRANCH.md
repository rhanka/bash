# Feat: L9a-2 S2 — bash/sh script entry, VFS/stdin entry, positional/scope state and help

## Objective
Register `bash` and `sh` (`flags: &["-c"]`) on the kernel command table and execute `-c SOURCE [ARG0 [ARG...]]`, `FILE [ARG...]`, and stdin script bodies on the requesting fiber using S1's `Frame::Nested` continuation, fresh script scope state, exact `--help` text, and resource limits.

## Scope / Guardrails
- Scope limited to `bash`/`sh` script entry, VFS/host/stdin script loading, script scope isolation and exit/unwind, unit tests, parity cases, and exact registry assertions.
- Make-only workflow; branch work in local clone from worktree `tmp/l9a2-s2`.
- Commits with no AI/agent attribution (hook + CI); commits <= 150 hand-written lines each (snapshots excepted).
- Zero Python. All new text in English.
- Slice budget: spec L9a-2 §2 plans 820 changed lines and 1.0 KiB gzip for S2.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/bash.rs` — `bash`/`sh` `CommandSpec`, `--help`, `-c`, stdin, and file script entry.
  - `kernel/src/cmd/mod.rs` — `CmdCtx::script_poll` and generated `COVERAGE_FEATURES` test update.
  - `kernel/src/fiber.rs` — `script_mode` dispatch and `utf16_len` helper.
  - `kernel/src/fiber/vm.rs` — `Frame::Nested` script fields, `nested_init`, `enter_nested_script`, `finish_nested`, and `ShellState` script reset/restore.
  - `kernel/src/fiber/{program,errexit,expand,fd_sched,scope,source_io}.rs` — `bash`/`sh` syntax entry, `$0` expansion, `call_stack` barrier, `SourceLoad` script file loading, and `prior_source_tail` move to `FuncFrame`.
  - `kernel/src/fiber/nested_tests.rs` — scoped S2 unit tests.
  - `test/cases/l9a2-s2/**`, `test/parity/l9a2-s2.test.mjs` — black-box recorded oracle cases and runner.
  - `test/{l1b-exec,l2,l9b-s1-direct,l9b-s2-direct}.test.mjs` — exact registry/coverage expectations.
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`
  - `host/**`, `packages/**`, WIT and build scripts
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, `test/cases/**` outside `test/cases/l9a2-s2/`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only with conductor approval.
- **Exception process**:
  - Declare exception ID `L9a2S2-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- Spec §4.1 note vs oracle (`just-bash` 3.6.0): case 10 oracle snapshot confirms `bash`/`sh` inherits exported variables and scalar `READONLY` attributes only (neither unexported scalars nor arrays nor user FDs), resets `SHELLOPTS`/`BASHOPTS`, and sets scalar `$0` as exported in child env; kernel matches oracle strictly (0 exclusions, 0 divergence rows).

- conductor/hydrogen: review `review-169-r1` filed three blocking findings, all real and fixed
  forward. Finding 1: the `exit_fire_for` marker arm and the `N_END` trap site fired the caller's
  `EXIT` action for a marker that never entered a child scope (a `bash FILE` open failure), so both
  now require the scope (`env: Some(_)`); oracle case 11 pins the 127 status, the stderr line and the
  caller continuing, test S2-17 pins the trap. Finding 2: `next_holder`/`peel` crossed the marker and
  retired the caller's prefix temp-env entry or enclosing local; oracle case 12 and test S2-18 pin
  `child:[]` with `parent:[orig]` and `after:[global]`. Finding 3: the `parent_in_loop` scans in
  `vm.rs` and `fd_sched.rs` crossed the marker, so `(break; ...)` in a child subshell aborted; oracle
  case 13 and test S2-19 pin the no-op. No divergence row, no exclusion row, no cap raised.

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
- conductor/merge-169: merged `origin/main` (326 commits, through #185) into the branch; `bash`/`sh`
  are now the first registered frame-less `CmdPoll::Request` producer, so the `fd_sched` request arm
  is S2's `park_request` again. main refactored the same-fiber nested machinery (wrapper `env`,
  stdin and search parked on the saved scope, `restore_nested`, no `N_DISPATCH`); S2 was ported onto
  it: `Frame::Nested` carries `source`/`depth`/`script`, `enter_nested_script` and its saved VM
  fields (`script_reset`) are unchanged, the terminal phase is main's `N_END`, and a script that
  cannot be opened still retargets the marker without a scope so the caller `EXIT` trap keeps its
  `env.is_some()` guard. Registry expectations become 337 (334 base + `bash`/`sh` `-c` + main's
  `unalias -a` tail). `DIVERGENCES.md`, `test/parity/exclusions.json` and `size-budget.json` take
  main's side: no divergence or exclusion row added or removed, core cap 593367, `r4` ceiling 3599.
  Measured after the merge: core 554432 B gzip (gate method; `gzip -9c` 555142), `r4` 3588 sites,
  eager 22465, lazy 9510 — all under cap. The raise this branch carried is not in that file:
  decisions `01M9RJMJB1BGZ0SSDN2G04MGHM` (core 4096) and `01M9RJMJPFGQ7725RTV8H1WMZD` (eager 256)
  are recorded on main but absent from its `raise`/`raiseHistory`, so the conductor re-applies them.

- conductor/hydrogen: review `review-169-r3` filed two blocking regressions from the main merge,
  both real and fixed forward. Finding 1: the file loader parked its `N_INIT` marker before
  creating the child scope, so `park_marker` wrote the enclosing shell's saved state; it now
  parks on the frame only at `N_INIT`, and an open failure retargets to the new `N_UNENTERED`
  terminal phase, which takes and restores nothing from `nested_state`. Finding 2: the merge
  dropped the `Fail::DeferredSyntax` arm for isolated scopes in `handle_vm_fail`; restored on
  main layout (diagnostic plus `finish_scope_fail(2)`). Oracle cases 14–15 and unit tests
  S2-20/S2-21 pin both repros at fuel 1 and 100k. Measured: core gzip 555142 B -> 555063 B,
  R4 sites 3588 -> 3588. No divergence row, no exclusion row, no cap raised.

- conductor: review `review-169-r4-sol` filed one blocking finding: `unwind_scopes` skipped
  only `N_INIT`, but a failed script open retargets the marker to `N_UNENTERED`
  (`source_io.rs`), so `unwind_scopes` consumed the enclosing shell's save and the failed
  command's prefix-assignment undo then wrote into the restored parent (`X=inner` instead of
  `X=outer`). Both unentered phases now take nothing from `nested_state`; `step_nested` already
  did, and the unwind path was the last phase consumer. Native repro S2-22 pauses on the real
  missing-file host write at fuel 1 and unwinds there, so this needs no oracle recording. Measured:
  core gzip 555063 B -> 555072 B, R4 sites 3588 -> 3588. No divergence row, no exclusion row, no
  cap raised.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & oracle cases**
  - [x] Confirm scope boundaries and record `test/cases/l9a2-s2/06..10` with black-box `adapter-just-bash.mjs`.
- [x] **Lot 1 — `bash`/`sh` command & VM script entry**
  - [x] Implement `kernel/src/cmd/bash.rs`, `SourceLoad` script reading, `nested_init`, and `enter_nested_script`.
  - [x] Wire `$0` expansion, `call_stack` barrier, `DeferredSyntax` catch, and `prior_source_tail` cleanup.
- [x] **Lot 2 — Unit tests, parity, registry & size gate**
  - [x] Zero-R4-delta unit tests in `nested_tests.rs`, parity suite, registry tests, merge `origin/main`, and `make size`.
- [x] **Lot 3 — Review 169 R1 (blocking findings)**
  - [x] Findings 1–3: the nested marker now bounds the child `EXIT` trap, the `unset` scans and the
        loop-jump scan.
  - [x] Recorded oracle cases 11–13 from `adapter-just-bash.mjs`; no exclusion, no divergence row.
- [x] **Lot 4 — Merge `origin/main` (through #185)**
  - [x] Port S2 onto main's nested layout, keep both sides' arms, re-run the kernel, L9a-2 and
        registry suites.
- [x] **Lot 5 — Review 169 R3 (blocking findings)**
  - [x] Findings 1–2: unentered file markers no longer touch the enclosing save; deferred
        syntax errors are contained at the scope boundary again.
  - [x] Recorded oracle cases 14–15 from `adapter-just-bash.mjs`; no exclusion, no divergence row.
- [x] **Lot 6 — Review 169 R4 (blocking finding)**
  - [x] Finding 1: the fatal unwind now skips `N_UNENTERED` like `N_INIT`, so an unentered file
        marker cannot consume the enclosing shell's save.
  - [x] Native repro S2-22 at fuel 1 on a writable host mount; no oracle recording, no exclusion,
        no divergence row.

### S1 slice (merged from `feat/l9a2-s1`)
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
