# Feat: L9a-2 S5 — timeout and sleep integration

## Objective
Implement and register `timeout` (L9a-2 slice S5) on top of S1–S4's same-fiber `Frame::Nested` continuation, integrating fiber-local virtual elapsed time, `sleep` deadline checks and `real-sleep` request clipping, stdout/stderr capture with discard-on-expiry, outermost tied-deadline unwind, coverage flags, unit tests, and parity cases 19–23.

## Scope / Guardrails
- Scope limited to `timeout` command registration, `sleep` deadline/clip integration, fiber-local elapsed counter, `Frame::Nested` capture/flush/unwind, registry/coverage test updates, S5 unit tests, and S5 oracle cases/parity runner.
- Make-only workflow; branch work in local clone `tmp/lane-clone` from worktree `tmp/l9a2-s5`.
- Commits <= 150 hand-written lines each (recorder snapshots excepted); no AI/agent attribution.
- Zero Python. All new text in English.
- Slice budget: spec L9a-2 §2 plans 900 changed lines and 1.0 KiB core gzip delta for S5; R6 <= 21 and R10 <= 266.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/timeout.rs` — `timeout` `SPEC`, help, option/duration scan, and unit tests.
  - `kernel/src/cmd/sleep.rs` — shared `parse_interval`, deadline check, `real-sleep` clipping, and expiry trigger.
  - `kernel/src/cmd/mod.rs` — `CmdCtx` timeout/elapsed helpers and coverage feature count assertion (`342` -> `346`).
  - `kernel/src/fiber.rs`, `kernel/src/fiber/vm.rs`, `kernel/src/fiber/scope.rs`, `kernel/src/fiber/fd_sched.rs` — fiber-local `elapsed_ms`, `Frame::Nested` deadline, capture/flush, and bounded timeout unwind.
  - `kernel/src/fiber/nested_tests.rs` — unit tests for nested deadlines, expiry unwind, tiny fuel, and host-mount flush.
  - `test/cases/l9a2-s5/**`, `test/parity/l9a2-s5.test.mjs` — black-box recorded oracle cases (`19..23`), parity runner, and direct tests.
  - `test/{l1b-exec,l2,l9b-s1-direct,l9b-s2-direct}.test.mjs` — exact registry and coverage feature expectation updates.
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`
  - `host/**`, `packages/**`, WIT and build scripts
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, `test/cases/**` outside `test/cases/l9a2-s5/`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only with conductor approval.
- **Exception process**:
  - Declare exception ID `L9a2S5-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- L9a2S5-EX1: The round-one review brief authorizes `test/cases/l9a2-s5-fix/**` and `test/parity/l9a2-s5-fix.test.mjs` for the two oracle regressions. Roll back by removing those fixtures and their runner.
- Size measurements (`kernel.core.wasm` gzip-9): S4 baseline `544231` B -> pre-merge S5 `546924` B (`+2693` B) -> post-`origin/main`-merge S5 `547439` B (cap `570839` B; `+3208` B over S4).
- `make size` caps & rules (merged `origin/main` vs PR): `core=547439/570839`, `eager=22473/23501`, `lazy=9510/9530`, `js-graph=31983/33031`, `p-total=658922/683370`, `p-cold=569912/594340`, `R4=3573/3599`, `r1=42/49`, `r3=41/61`, `r5=0/6`, `r6=21/21`, `r10=266/266` (`compareBase` fails against unmerged `origin/main` where S1–S4 are absent).
- Validation: `cmd::cmd_timeout::tests` (2/2), `cmd::tests::registry_is_sorted_and_unique` (1/1), `fiber::vm::nested_tests` (24/24), `node --test` S1–S5 parity + registry/coverage/membrane (91 passed, 0 failed, 1 intentional S3 skip), `check-attribution`, `check-no-python`, `check-no-deps` OK.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm local clone `tmp/lane-clone`, disk symlinks, and scope boundaries.
- [x] **Lot 1 — S5 oracle cases (`19..23`)**
  - [x] Write `test/cases/l9a2-s5/*.case.json` and record snapshots with `adapter-just-bash.mjs` (`19..22`, direct tests for Case 23).
- [x] **Lot 2 — Kernel implementation (`timeout`, `sleep`, fiber/VM deadline & capture)**
  - [x] Implement `kernel/src/cmd/timeout.rs`, `sleep.rs` integration, fiber-local `elapsed_ms`, and `Frame::Nested` capture/unwind.
- [x] **Lot 3 — Unit tests, parity, registry updates & size gate**
  - [x] Add unit tests, `test/parity/l9a2-s5.test.mjs`, update registry assertions, merge `origin/main`, and verify `make size`.
