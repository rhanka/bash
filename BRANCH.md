# Feat: L16a-2 slice S6 — `diff` command integration, replay, and direct tests

## Objective
Land slice S6 of lot L16a-2 (`spec/lots/L16a-2.md` §2–§9): option parser, resumable `DiffFrame`, and `diff` registration in `kernel/src/cmd/diff.rs`, oracle parity replay (`test/parity/l16a2.test.mjs`), registry checks, and direct VFS/limit tests.

## Scope / Guardrails
- Scope limited to §3 S6 allowed paths and this `BRANCH.md`.
- Commits via `tmp/lane-clone`; no AI/agent attribution; <= 150 lines/commit; <= 1,000 lines total.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/diff.rs`
  - `kernel/src/cmd/diff/input.rs`, `kernel/src/cmd/diff/edit.rs`, `kernel/src/cmd/diff/render.rs`
  - `kernel/src/cmd/mod.rs`
  - `test/parity/l16a2.test.mjs`
  - `test/l16a2-direct.test.mjs`
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `size-budget.json`, `tools/**`, `kernel/src/fs.rs`, `kernel/src/mem/**`
  - `host/**`, `wit/**`, `packages/**`, `harness/**`, `test/parity/exclusions.json`, `DIVERGENCES.md`
- **Conditional Paths (allowed only with explicit exception)**: none.

## Feedback Loop
- No `BRxx-EXn` exception needed: all edits stay within §3 allowed paths.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline and constraints**
  - [x] Confirm branch `feat/l16a2-s6`, baseline `1,331,087` B raw / `533,309` B `gzip -9c` (`532,622` B gate gz), R4 `3,511/3,599`, R6 `21/21`, R10 `266/266`.
  - [x] Declare S6 scope and allowed/forbidden paths in `BRANCH.md`.
- [x] **Lot 1 — `diff` command parser, frame, and registration**
  - [x] Implement `kernel/src/cmd/diff.rs` and wire `cmd/mod.rs`.
- [x] **Lot 2 — Parity replay, Group D controls, registry, and direct tests**
  - [x] Add `test/parity/l16a2.test.mjs`, `test/l16a2-direct.test.mjs`, and registry updates.
- [x] **Lot 3 — Final validation**
  - [x] Merged `origin/main` (`25a5b9e466`); `cargo test --release --lib cmd::` (65/65) and `node --test` (`l1b-exec`, `l2`, `parity/l16a2` 20/20 strict + 4 Group D controls, `l16a2-direct` 4/4, `parity/l9b-s3`) pass.
  - [x] Core size: `1,351,572` B raw (+20,485 B vs S5 / +20,943 B vs `origin/main`), `542,863` B `gzip -9c` (+9,554 B vs S5), `542,445` B gate gz (+9,823 B vs S5, under `570,839` B cap); R4 `3,511/3,599` (+0), R1 `42/49`, R3 `41/61`, R5 `0/6`, R6 `21/21`, R10 `266/266`.

## Review log
- 2026-12-14 — GPT r1 review (CHANGES-REQUIRED, review-178-r1-gpt.out.md.DEGRADED-DOM.md): B1 (frame cancellation leaks) fixed by owning the buffers in the frame, B2 (option scan uncharged) charges per scanned byte, B3 (unbounded folded-line flush) checkpoints per `STEP_BYTES`; the Myers coordinate bounds are documented rather than re-checked. Core `1,352,115` B raw (+543), `543,017` B `gzip -9c` (+154), R4 `3,511/3,599` (+0), R1 `42/49`, R3 `41/61`, R5 `0/6`, R6 `21/21`, R10 `267/266` (+1, the frame's single drop glue; the cap decision stays with the conductor).
