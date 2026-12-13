# Feat: L16a-2 slice S4 — bounded VFS read seam and `diff` input/edit foundation

## Objective
Land slice S4 of lot L16a-2 (`spec/lots/L16a-2.md` §2–§4, §7–§9): the opt-in bounded-read variant on `VfsAccess` and the test-only `diff` line, key-normalization, comparison, and Myers search foundation with native unit tests.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/mod.rs`, `kernel/src/cmd/diff/{input,edit}.rs`, lateral case-predicate sharing in `kernel/src/cmd/uniq.rs` + `kernel/src/cmd/support/utf8.rs` (§3), and this `BRANCH.md`.
- No command registration or discovery change (`diff.rs` and `render.rs` belong to S5–S6).
- Commits via `tmp/lane-clone`; no AI/agent attribution; <= 150 lines/commit; <= 1,000 lines total.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/diff/input.rs`
  - `kernel/src/cmd/diff/edit.rs`
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/cmd/uniq.rs` (lateral scope §3)
  - `kernel/src/cmd/support/utf8.rs` (lateral scope §3)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `size-budget.json`, `tools/**`, `kernel/src/fs.rs`, `kernel/src/mem/**`
  - `host/**`, `wit/**`, `packages/**`, `harness/**`, `test/parity/**`, `DIVERGENCES.md`
  - `kernel/src/cmd/diff.rs`, `kernel/src/cmd/diff/render.rs`
- **Conditional Paths (allowed only with explicit exception)**: none.

## Feedback Loop
- No `BRxx-EXn` exception needed: all edits stay within §3 allowed and lateral paths.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline and constraints**
  - [x] Confirm branch `feat/l16a2-s4`, baseline `1,330,629` B raw / `533,288` B `gzip -9c`.
  - [x] Declare S4 scope and allowed/forbidden paths in `BRANCH.md`.
- [ ] **Lot 1 — Bounded VFS read seam and shared case predicates**
  - [ ] Add `VfsAccess::read_chunk` (`Req::ReadChunk`, `VfsReply::Chunk`) in `kernel/src/cmd/mod.rs`.
  - [ ] Share `is_cased` and `is_case_ignorable` between `uniq.rs` and `support/utf8.rs`.
- [ ] **Lot 2 — `diff/input.rs` and `diff/edit.rs` with native tests**
  - [ ] Two-slot acquisition, line indexer, `-i` key normalizer, and aligned streaming compare.
  - [ ] Resumable forward Myers search, triangular trace, retrace, and 961-pair + tie tests.
- [ ] **Lot 3 — Final validation**
  - [ ] Narrow `cargo test`, `node tools/build.mjs`, `make size`, attribution and bundle checks.
