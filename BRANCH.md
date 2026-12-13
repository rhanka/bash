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
  - `kernel/src/cmd/mod.rs` — coverage feature count assertion update.
  - `kernel/src/cmd/support/**` — shared helper only if reused by >= 2 callers (none if unnecessary).
  - `kernel/src/num/mod.rs` — exposing existing `is_js_ws_cp` / `next_utf8_recovery` if reused by `xargs`.
  - `kernel/src/fiber/nested_tests.rs` — scoped S4 nested/host/limit unit tests if placed there.
  - `test/cases/l9a2-s4/**`, `test/parity/l9a2-s4.test.mjs` — black-box recorded oracle cases and runner.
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
- [ ] **Lot 0 — Baseline & oracle cases**
  - [ ] Record `test/cases/l9a2-s4/11..15` with black-box `adapter-just-bash.mjs`.
- [ ] **Lot 1 — `xargs` kernel implementation**
  - [ ] Implement `kernel/src/cmd/xargs.rs` with bounded scanner, `-0`/`-d`/`-I`/`-n`/`-P`/`-t`/`-r`/`--help`, and register `SPEC`.
- [ ] **Lot 2 — Unit tests, parity, registry updates & size gate**
  - [ ] Add unit tests, `test/parity/l9a2-s4.test.mjs`, update registry assertions, verify `size-gate.mjs` and `origin/main` merge.
