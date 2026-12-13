# Feat: L9a-2 S6 — time command and virtual pipeline reports

## Objective
Implement and register `time` (L9a-2 slice S6) on top of S1–S5, sharing one integer-millisecond virtual-time formatter between keyword `PipelineEnd` reports and the registered `time` command (`-p`, `-v`, `-f`, `-o`, `-a`), with coverage flag `-p`, unit tests, and parity cases 24–29.

## Scope / Guardrails
- Scope limited to `time` command registration, `PipelineEnd` virtual elapsed sampling, `Fiber::time_vfs` / `Frame::Nested` state handoff, registry/coverage test updates, S6 unit tests, and S6 oracle cases/parity runner.
- Work and commits in local clone `tmp/lane-clone` from worktree `tmp/l9a2-s6`.
- Commits <= 150 hand-written lines each (recorder snapshots excepted); no AI/agent attribution.
- Zero Python. All new text in English.
- Slice budget: spec L9a-2 §2 plans 630 changed lines and 0.5 KiB core gzip delta for S6; R6 <= 21 and R10 <= 266.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/time.rs` — `time` `SPEC`, option scan, report formatting, `-o`/`-a` write, and unit tests.
  - `kernel/src/cmd/mod.rs` — coverage feature count assertion (`346` -> `347`).
  - `kernel/src/fiber.rs`, `kernel/src/fiber/vm.rs`, `kernel/src/fiber/scope.rs` — `PipelineEnd::start_ms` virtual elapsed sample, `Frame::Nested` `source` passthrough for `script == 0`, and `Fiber::time_vfs`.
  - `test/cases/l9a2-s6/**`, `test/parity/l9a2-s6.test.mjs` — black-box recorded oracle cases (`24..29`), parity runner, and direct tests.
  - `test/{l1b-exec,l2,l9b-s1-direct,l9b-s2-direct}.test.mjs` — exact registry and coverage feature expectation updates.
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`
  - `host/**`, `packages/**`, WIT and build scripts
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, `test/cases/**` outside `test/cases/l9a2-s6/`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only with conductor approval.
- **Exception process**:
  - Declare exception ID `L9a2S6-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- Size measurements (`kernel.core.wasm` gzip-9 via `gzip -9c`): S5 baseline `546951` B -> S6 `550176` B (`+3225` B).
- `size-gate.mjs` vs `upstream/main` (`17724143`, already ancestor of `feat/l9a2-s6`): `core=550113/570839`, `eager=22474/23501`, `lazy=9510/9530`, `js-graph=31984/33031`, `p-total=661597/683370`, `p-cold=572587/594340`, `R4=3573/3599` (delta `0`), `r1=42/49`, `r3=41/61`, `r5=0/6`, `r6=21/21`, `r10=266/266` (`compareBase` requires built base artefacts; S1–S5 are absent on `main`).
- Validation: `cmd::cmd_time::tests` (3/3), `cmd::cmd_timeout::tests` (2/2), `cmd::tests::registry_is_sorted_and_unique` (1/1), `node --test` S1–S6 parity + registry/coverage (`72` passed, `0` failed, `1` intentional S3 skip), `l4` + `l5` parity (`135` passed, `0` failed, `30` existing skips), `check-attribution`, `check-no-python`, `check-no-deps` OK.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm local clone `tmp/lane-clone`, disk symlinks, and scope boundaries.
- [x] **Lot 1 — S6 oracle cases (`24..29`)**
  - [x] Write `test/cases/l9a2-s6/*.case.json` and record snapshots with `adapter-just-bash.mjs`.
- [x] **Lot 2 — Kernel implementation (`time` command & virtual `PipelineEnd`)**
  - [x] Implement `kernel/src/cmd/time.rs`, `PipelineEnd` elapsed sampling, and `Frame::Nested` / `Fiber::time_vfs` wiring.
- [x] **Lot 3 — Unit tests, parity, registry updates & size gate**
  - [x] Add unit tests, `test/parity/l9a2-s6.test.mjs`, update registry assertions, verify `upstream/main` ancestry and `size-gate.mjs`.
