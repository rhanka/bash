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

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & oracle cases**
  - [x] Confirm scope boundaries and record `test/cases/l9a2-s2/06..10` with black-box `adapter-just-bash.mjs`.
- [x] **Lot 1 — `bash`/`sh` command & VM script entry**
  - [x] Implement `kernel/src/cmd/bash.rs`, `SourceLoad` script reading, `nested_init`, and `enter_nested_script`.
  - [x] Wire `$0` expansion, `call_stack` barrier, `DeferredSyntax` catch, and `prior_source_tail` cleanup.
- [x] **Lot 2 — Unit tests, parity, registry & size gate**
  - [x] Zero-R4-delta unit tests in `nested_tests.rs`, parity suite, registry tests, merge `origin/main`, and `make size`.
