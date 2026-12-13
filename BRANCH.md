# Feat: L9a-2 S3 — env COMMAND via S1 and L9b-1 S4

## Objective
Complete the `env [OPTION]... [NAME=VALUE]... [COMMAND [ARG]...]` command form on top of S1/S2's same-fiber `Frame::Nested` continuation, delivering L9b-1 S4 once with exact replacement environment semantics (`P-L9b1-2`, `P-L9b1-16`), pre-scan `--help`, `bash:builtin:command` nested coverage, and S3 parity/unit tests.

## Scope / Guardrails
- Scope limited to `env` command-form execution, replacement `Env` handoff, nested `bash:builtin:command` and `EXT`-builtin coverage hits, unit tests, S3 oracle cases/parity runner, and updating `test/l9b1-env.test.mjs` / `test/l9b1-coverage.test.mjs` from interim S1-S3 error to S4 behavior.
- Make-only workflow; branch work in local clone from worktree `tmp/l9a2-s3`.
- Commits <= 150 hand-written lines each (recorder snapshots excepted); no AI/agent attribution.
- Zero Python. All new text in English.
- Slice budget: spec L9a-2 §2 plans 540 changed lines and 0.5 KiB core gzip delta for S3; R6 <= 21 and R10 <= 266.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/env.rs` — pre-scan `--help` (`support::wants_help`), command-form dispatch via `ctx.env_poll`.
  - `kernel/src/cmd/mod.rs` — `CmdCtx::env_poll` helper.
  - `kernel/src/fiber.rs` — transient `nested_env` / `nested_cmd_hit` fields on `Fiber`.
  - `kernel/src/fiber/{vm,builtins}.rs` — `Frame::Nested` replacement `Env` and `cmd_hit` (`bash:builtin:command`), plus `EXT` builtin coverage hit in `step_nested`.
  - `kernel/src/fiber/nested_tests.rs` — scoped S3 unit tests.
  - `test/cases/l9a2-s3/**`, `test/parity/l9a2-s3.test.mjs` — black-box recorded oracle cases and runner.
  - `test/{l9b1-env,l9b1-coverage}.test.mjs` — L9b-1 S4 acceptance and coverage updates (replacing S1-S3 interim error checks).
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`
  - `host/**`, `packages/**`, WIT and build scripts
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, `test/cases/**` outside `test/cases/l9a2-s3/`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only with conductor approval.
- **Exception process**:
  - Declare exception ID `L9a2S3-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- Note on `L6a-3` (`Dispatch::Script`): `origin/main` does not yet include `L6a-3` (`exec_script` / `Frame::ScriptEnd`), so `Dispatch::Script` still returns 127; non-executable `./run` (126 `Permission denied`) and missing `./missing` (127 `No such file or directory`) are covered in case 18, while executable script dispatch (`chmod +x run`) remains blocked on `L6a-3` landing on `main`.
- `P-L9b1-2` and `P-L9b1-16` case 17 is recorded against `just-bash` 3.6.0, excluded locally in `test/parity/l9a2-s3.test.mjs` (keeping `test/parity/exclusions.json` untouched), and asserted directly for stdout, stderr, exitCode, env, and coverage.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & oracle cases**
  - [x] Record `test/cases/l9a2-s3/16..18` with black-box `adapter-just-bash.mjs`.
- [x] **Lot 1 — `env COMMAND` kernel implementation**
  - [x] Wire `env_poll`, replacement `Env` handoff, `bash:builtin:command` and `EXT` builtin coverage hits, and pre-scan `--help`.
- [x] **Lot 2 — Unit tests, parity, L9b-1 S4 & size gate**
  - [x] Add `nested_tests.rs` unit tests, `test/parity/l9a2-s3.test.mjs`, update `test/l9b1-{env,coverage}.test.mjs`, verify `size-gate.mjs` (`+178 B` gzip, `R4=3573/3599`, `R6=21/21`, `R10=265/266`), and verify `origin/main` already merged.
