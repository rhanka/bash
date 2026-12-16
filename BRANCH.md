# Feature: L14a S5 — AWK associative arrays, branches, loops, and flow signals

## Objective
Implement slice S5 of lot L14a (`spec/lots/L14a.md` §2 row S5 and §6 case groups `02d, 05c, 11c, 13, 20b, 23b, 29b, 31b, 33-40, 41b, 42c, 43, 73c`): associative arrays and tuple keys, `if/else`, loops (`while`, `do/while`, `for`, `for-in`), `delete`, flow signals (`break`, `continue`, `next`, `nextfile`, `exit`, `return`), and AWK coverage hits.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/awk.rs`, `kernel/src/cmd/awk/**`, and S5 tests/cases.
- Every fixed behaviour is recorded from just-bash 3.6.0 (black box) before implementation.
- Size: gzip of the shipped core reported before and after; `R4 <= 3599`, `R6 <= 21`, `R10 <= 266`; `size-budget.json` is read-only.
- Release builds only, one cargo compilation machine-wide, no private Rust target.
- Commits are atomic and <= 150 changed lines; no AI attribution. Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk.rs`
  - `kernel/src/cmd/awk/**`
  - `test/cases/l14a-s5/**`
  - `test/parity/l14a-s5.test.mjs`
  - `test/l14a-s5.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
  - the frozen S1-S4 acceptance material: `test/cases/l14a-s1/**`, `test/cases/l14a-s2/**`, `test/cases/l14a-s3/**`, `test/cases/l14a-s4/**`, `test/parity/l14a-s1.test.mjs`, `test/parity/l14a-s2.test.mjs`, `test/parity/l14a-s3.test.mjs`, `test/parity/l14a-s4.test.mjs`, `test/l14a-s4.test.mjs`
  - `kernel/src/fs.rs`, `kernel/src/fiber.rs`, `kernel/src/mem/**`, `kernel/src/glue/**`
- **Conditional Paths (declared `BR14a-S5` exceptions below if needed)**:
  - `kernel/src/cmd/mod.rs`
- **Exception process**: declare `BRxx-EXn` in `## Feedback Loop` before touching a conditional or forbidden path.

## Feedback Loop
- `BR14a-S5-EX1` (fix round 1, review-192-r1 B1-B6): governing brief directs the new oracle cases under `test/cases/l14a-s5-fix/**` with `test/parity/l14a-s5-fix.test.mjs` and direct resource tests at `test/l14a-s5-fix.test.mjs`, outside the frozen S5 lists above. No frozen S1-S5 acceptance material changes; `size-budget.json` stays read-only.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & oracle cases**: S4 base `591,894 B` gzip (`R4 3590`, `R1 43`, `R3 44`, `R5 0`, `R6 20`, `R10 265`); 21 S5 cases recorded from `just-bash@3.6.0` in `test/cases/l14a-s5/`.
- [x] **Lot 1 — Lexer & parser**: S5 keywords, `if/else`, loops, `delete`, flow signals, `a[k]`, `a[k1,k2]`, `in`, and `Tuple`.
- [x] **Lot 2 — Runtime**: flat associative array arena (zero new `drop_in_place`), `ARGV`/`ENVIRON` views, `for-in` snapshot/mutation, flow signals, `maxAwkIterations`, `maxArrayElements`, and coverage hits.
- [x] **Lot 3 — Validation**: `cargo test`, `node tools/build.mjs`, size/rule gates, L14a suites, `test/size-gate`, `test/l5-security`, bundle and `tmp/REPORT.md`.
