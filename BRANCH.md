# Feat: L16a-2 slice S5 — `diff` renderers and label quoting

## Objective
Land slice S5 of lot L16a-2 (`spec/lots/L16a-2.md` §2–§4, §5.2, §6, §9): shared change-range grouping, normal/unified/context/brief/identical renderers, and label quoting in test-only `diff::render` with native format tests.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/diff/render.rs`, test module wiring in `kernel/src/cmd/mod.rs` (§3), and this `BRANCH.md`.
- No command registration or discovery change (`diff.rs` and parity replay belong to S6).
- Commits via `tmp/lane-clone`; no AI/agent attribution; <= 150 lines/commit; <= 1,000 lines total.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/diff/render.rs`
  - `kernel/src/cmd/mod.rs` (test-only `mod render;` wiring)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `size-budget.json`, `tools/**`, `kernel/src/fs.rs`, `kernel/src/mem/**`
  - `host/**`, `wit/**`, `packages/**`, `harness/**`, `test/parity/**`, `DIVERGENCES.md`
  - `kernel/src/cmd/diff.rs`, `kernel/src/cmd/diff/input.rs`, `kernel/src/cmd/diff/edit.rs`
- **Conditional Paths (allowed only with explicit exception)**: none.

## Feedback Loop
- No `BRxx-EXn` exception needed: all edits stay within §3 allowed paths.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline and constraints**
  - [x] Confirm branch `feat/l16a2-s5`, baseline `1,331,087` B raw / `533,308` B `gzip -9c`, R4 `3,511`.
  - [x] Declare S5 scope and allowed/forbidden paths in `BRANCH.md`.
- [x] **Lot 1 — Label quoting, range formatting, and `DiffRender` state machine**
  - [x] Implement `needs_quote`, resumable label/line writers, and shared range formatter.
  - [x] Implement resumable brief/identical, normal, unified, and context renderers with preflight + flush.
- [x] **Lot 2 — Native format, quoting, and limit tests**
  - [x] Pin normal coordinates, newline markers, context pure edits/windows, CR/NUL, `-i` context, all §5.2 quoting controls, and low-fuel/output limits.
- [x] **Lot 3 — Final validation**
  - [x] `cargo test` (`cmd::diff` 10/10) and `make size` (vs `origin/feat/l16a2-s4`) pass: `1,331,087` B raw (+0 B), `532,622` B gate gz (+0 B), R4 `3,511/3,599` (0 delta), R1 `42/49`, R3 `41/61`, R5 `0/6`, R6 `21/21`, R10 `266/266`.
