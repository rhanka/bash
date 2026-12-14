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
- [x] **Lot 1 — Bounded VFS read seam and shared case predicates**
  - [x] Add `VfsAccess::read_chunk` (`Req::ReadChunk`, `VfsReply::Chunk`) in `kernel/src/cmd/mod.rs`.
  - [x] Share `is_cased` and `is_case_ignorable` between `uniq.rs` and `support/utf8.rs`.
- [x] **Lot 2 — `diff/input.rs` and `diff/edit.rs` with native tests**
  - [x] Two-slot acquisition, line indexer, `-i` key normalizer, and aligned streaming compare.
  - [x] Resumable forward Myers search, triangular trace, retrace, and 961-pair + tie tests.
- [x] **Lot 3 — Final validation**
  - [x] `cargo test` (`cmd::diff` 6/6, `cmd::tests` 1/1, `cmd::support::tests` 16/16) and `test/parity/l9b-s3.test.mjs` (43/43 pass, 7 excluded) green.
  - [x] Core size: `1,331,119` B raw (+490 B), `533,340` B `gzip -9c` (+52 B), `532,618` B gate gz (+172 B); R4 `3,511/3,599` (0 delta), R1 `42/49`, R3 `41/61`, R5 `0/6`, R6 `21/21`, R10 `266/266`.

## Review log — fix lane r1 (PR #173)

- conductor/gpt: review `review-173-r1` filed one blocking finding (B1). `DiffPrep` finished a line with
  one unbounded `hash_step` and one `keys.try_append` over the whole normalized line, outside §4.3's
  16 KiB checkpoint. Both now advance one `STEP_BYTES` window per poll (`fin_pos`, `fin_hash`), with the
  contextual sigma resolved once at the line end and each window charged like the scan pass.
- Evidence: `test/cases/l16a2-fix-r1/f01-ignore-case-long-line` records just-bash 3.6.0 on a
  16,400-byte single line that differs only in letter case (`-i`, `--ignore-case`, `-qi`: status 0, no
  output). Native `prep_meters_the_end_of_line_pass_of_a_long_folded_line` replays the 1 MiB fixture of
  the finding and fails on the pre-fix code.
- `origin/main` was not merged: `git merge-tree HEAD origin/main` conflicts only on the modify/delete of
  this `BRANCH.md`, which `main` resolves by removing the file before a merge. No code path conflicts.
- Core size unchanged, the slice's modules being `#[cfg(test)]`: `1,331,087` B raw and `533,308` B
  `gzip -9c` before and after; R4 `3,511/3,599` (0 delta).
