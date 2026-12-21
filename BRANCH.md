# fix: sort repeated -o clearing (B1) and registry test expectations

## Objective
Fix PR #402 round-1 finding B1 in `kernel/src/cmd/sort.rs`: a repeated `-o`/`--output` whose last value is empty or missing must clear the earlier output file (write to stdout). Also update the three CI registry test expectations shifted by adding `-c` and `-o` to `sort` `SPEC[0].flags`.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/sort.rs` and the three registry test files listed below (plus `BRANCH.md` removed before merge).
- Commits in local clone on `feat/sort-check-output` from `809a189bdb0`; each commit <= 150 changed lines; author/committer Fabien Antoine; no AI attribution.
- Zero Python. All new text in English.
- Do not change `-t`/separator clearing behaviour.
- Do not edit `size-budget.json` or `.track/**`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/sort.rs`
  - `test/l2.test.mjs`
  - `test/l9b-s1-direct.test.mjs`
  - `test/l9b-s2-direct.test.mjs`
  - `test/registry/index.mjs` (shared `flagTail`/`BASE_FLAGS` source for the three tests above)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/cmd/support/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- PR #402 round-1 review B1 (`review-sort-co-r1.out.md`); 3 CI registry failures caused by `-c`/`-o` in `SPEC[0].flags`.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Clone workspace and check out `feat/sort-check-output` at `809a189bdb0`.
  - [x] Link shared cargo targets; declare scope above.
- [ ] **Lot 1 — Fix B1 repeated `-o` clearing**
  - [ ] On every `-o`/`--output` occurrence set `output = Some(non-empty value)` or `None` (empty/missing), both short and long forms.
  - [ ] Add unit coverage in `output_option_and_clusters` for `-o a.txt -o '' file` and `-o a.txt -o` at end.
  - [ ] Lot gate: `cargo test --release --locked --offline -p sentropic-bash-kernel --lib cmd_sort`.
- [ ] **Lot 2 — Fix 3 CI registry test failures**
  - [ ] Run `test/l2.test.mjs`, `test/l9b-s1-direct.test.mjs`, `test/l9b-s2-direct.test.mjs`; update assertions minimally per repo conventions.
- [ ] **Lot 3 — Final validation & bundle**
  - [ ] Build with `tools/build.mjs`; run the 4 node test files (0 failed); check r1/r3/r4/r5/r6/r10 ceilings, attribution, diff size.
  - [ ] Remove `BRANCH.md` in final commit, write and verify `tmp/lane.bundle`, delete `tmp/lane-clone`, write `tmp/REPORT-fix.md`.
