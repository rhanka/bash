# Feat: L9a-2 S4 — xargs scan, split, replace and sequential batches

## Objective
Implement and register `xargs` (L9a-2 slice S4) on top of S1–S3's same-fiber `Frame::Nested` continuation with `NestedStdin::Empty`, covering whitespace/`-0`/`-d` bounded splitting, `-I` replacement, `-n`/`-P`/`-t`/`-r` options, pre-scan `--help`, coverage flags, unit tests, and parity cases 11–15.

## Scope / Guardrails
- Scope limited to `xargs` command registration, scanning/splitting/batching/verbose-quoting implementation, registry/coverage test updates, S4 unit tests, and S4 oracle cases/parity runner.
- Make-only workflow; branch work in local clone `tmp/lane-clone` from worktree `tmp/l9a2-s4`.
- Commits <= 150 hand-written lines each (recorder snapshots excepted); no AI/agent attribution.
- Zero Python. All new text in English.
- Slice budget: spec L9a-2 §2 plans 880 changed lines and 1.0 KiB core gzip delta for S4; R6 <= 21 and R10 <= 266.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/xargs.rs` — `xargs` `SPEC`, help, option scan, bounded splitter, `-I`/`-n`/`-t` execution and unit tests.
  - `kernel/src/cmd/mod.rs` — coverage feature count assertion update (`336` -> `342`).
  - `test/cases/l9a2-s4/**`, `test/parity/l9a2-s4.test.mjs` — black-box recorded oracle cases (`11..15`), parity runner, and direct discovery/browser/byte/-P tests.
  - `test/{l1b-exec,l2,l9b-s1-direct,l9b-s2-direct}.test.mjs` — exact registry and coverage feature expectation updates.
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`
  - `host/**`, `packages/**`, WIT and build scripts
  - `spec/**`, `plan/**`, `rules/**`, `bench/**`, `test/cases/**` outside `test/cases/l9a2-s4/`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `test/parity/exclusions.json`, `DIVERGENCES.md` — only with conductor approval.
- **Exception process**:
  - Declare exception ID `L9a2S4-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- Note on `L6a-3` (`Dispatch::Script`): `origin/main` does not yet include `L6a-3` (`exec_script` / `Frame::ScriptEnd`), so `chmod +x run` executable script dispatch via `xargs ./run` / `xargs run` cannot be replayed on `main` yet (same state as S3 case 18). Non-executable `./run` (126 `Permission denied`) and missing `./missing` (127 `No such file or directory`) are tested in case 13.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & oracle cases**
  - [x] Record `test/cases/l9a2-s4/11..15` with black-box `adapter-just-bash.mjs`.
- [x] **Lot 1 — `xargs` kernel implementation**
  - [x] Implement `kernel/src/cmd/xargs.rs` with bounded scanner, `-0`/`-d`/`-I`/`-n`/`-P`/`-t`/`-r`/`--help`, and register `SPEC`.
- [x] **Lot 2 — Unit tests, parity, registry updates & size gate**
  - [x] Add unit tests (`cmd::cmd_xargs::tests`, 0 new panic sites), `test/parity/l9a2-s4.test.mjs`, update registry assertions, verify `size-gate.mjs` (`540462` -> `544231` B core gzip / `+3769 B`, `544256` B in named build gate, `R4=3573/3599`, `r1=42/49`, `r3=41/61`, `r5=0/6`, `r6=21/21`, `r10=266/266`), and confirm `origin/main` already merged.

## Review Log
- `review-175-r1-gpt` (CHANGES-REQUIRED, 2 blocking findings). `P1-01`: multi-byte delimiter comparisons now run in charged, resumable 64-byte windows (`match_delim`, fee per window, `should_yield` between windows). `P1-02`: `-I` searches and substitutions, initial-argument copies and verbose lines are charged per slice and staged across resumptions (`replace_batch`, `fill_args`, `dispatch`), with a `fill_args` bug fix for multi-item batches. Regression tests: `xargs_delim_windows_are_charged_and_resumable`, `xargs_replace_and_verbose_charge_searches_and_resume` (both fail on the round-1 code); oracle cases `16`/`17` replay green. Core gzip `544231 -> 544319` B, R4 panic sites `3573/3599` unchanged.
