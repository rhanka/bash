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
- Baseline (`feat/l9a2-s5`): `kernel.core.wasm` gzip-9 `546951` B, `r1=42/49`, `r3=41/61`, `r4=3573/3599`, `r5=0/6`, `r6=21/21`, `r10=266/266`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm local clone `tmp/lane-clone`, disk symlinks, and scope boundaries.
- [ ] **Lot 1 — S6 oracle cases (`24..29`)**
  - [x] Write `test/cases/l9a2-s6/*.case.json` and record snapshots with `adapter-just-bash.mjs`.
- [ ] **Lot 2 — Kernel implementation (`time` command & virtual `PipelineEnd`)**
  - [ ] Implement `kernel/src/cmd/time.rs`, `PipelineEnd` elapsed sampling, and `Frame::Nested` / `Fiber::time_vfs` wiring.
- [ ] **Lot 3 — Unit tests, parity, registry updates & size gate**
  - [ ] Add unit tests, `test/parity/l9a2-s6.test.mjs`, update registry assertions, merge `origin/main`, and verify `make size`.
