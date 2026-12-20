# feat(szbc2): remove candidate-only AST refs and prove S8b parity (S8b)

## Objective
Remove the last candidate-only AST references in `kernel/src/fiber/sites.rs` and
`kernel/src/fiber/syntax.rs` under `--features bc2`, fix all residual
site-span-only diffs from S8a (`REPORT-fix-350d.md`), and investigate/prove
parity of `analyzeSites`, trace and coverage between shipped and candidate.

## Scope / Guardrails
- Lot: SZ-BC2 slice S8b (`spec/lots/SZ-BC2.md` §6.2), hard cap 800 changed lines
  vs `origin/feat/szbc2-s8a`.
- Default release (`dist/js/kernel/kernel.core.wasm`) must stay byte-identical.
- Prefer new modules where appropriate; keep edits to shared files minimal and
  put S8b differential tests in `test/szbc2-s8b.test.mjs`.
- No AI/agent attribution, zero Python, no `/tmp`, shared cargo target only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/sites.rs`
  - `kernel/src/fiber/syntax.rs`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/sites.rs`
  - `kernel/src/fiber/bc2/dispatch.rs`
  - `kernel/src/fiber/bc2/dispatch/**`
  - `kernel/src/fiber/bc2/compile.rs`
  - `kernel/src/fiber/bc2/compile/**`
  - `kernel/src/fiber/bc2/arrays.rs`
  - `kernel/src/fiber/bc2/code.rs`
  - `kernel/src/fiber/vm.rs`
  - `test/szbc2-s8b.test.mjs`
  - `test/cases/szbc2-s8b/**`
  - `test/parity/szbc2-s8b.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
- **Conditional Paths**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare `BRxx-EXn` in `## Feedback Loop` before touching any forbidden or
    conditional path, with reason, impact and rollback strategy.

## Feedback Loop
- **BR08b-EX1** (conditional path `DIVERGENCES.md`): Round-4 review Note 1 and conductor instruction ask to record the pre-existing shipped-vs-oracle divergence on valueless subscript declare operands (`declare a[0]`, etc.) as a known shipped gap to close at S9, without changing shipped behaviour in this PR. Impact: docs-only row `V110` in `DIVERGENCES.md`. Rollback: revert the `DIVERGENCES.md` commit.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/szbc2-s8b`, base `origin/feat/szbc2-s8a` (`60da30ea7bc`), shared target links.
  - [ ] Measure baseline shipped/candidate core gzip, R4 count, and exact corpus/sweep diffs (`anaDiff`, `covDiff`, `traceDiff`).
- [ ] **Lot 1 — Remove candidate-only AST refs**
  - [ ] Gate `Ast::parse_analysis` in `kernel/src/fiber/syntax.rs` and AST-walking code (`fold`, `Fold`, `Folded`, `Edge`, `Walker`, `Report::walk`) in `kernel/src/fiber/sites.rs` behind `not(feature = "bc2")` (preserving unit tests).
- [ ] **Lot 2 — Zero `anaDiff` on corpus and S8a sweep**
  - [ ] Fix `declare -a/-A` compound-literal argument folding.
  - [ ] Fix duplicate arith-error opaque spans (`arith-errors-recoverable`).
  - [ ] Fix eval-nesting `for ((i=0;...))` opaque spans.
  - [ ] Fix `coproc (( 1 ))` and trailing whitespace spans.
  - [ ] Fix duplicate opaque spans on invalid command + opaque parameter expansion.
- [ ] **Lot 3 — Coverage parity & tests**
  - [ ] Inspect and resolve coverage parity diffs (`covDiff`) within the 800-line cap (or document exact split if exceeding cap).
  - [ ] Add `test/szbc2-s8b.test.mjs` proving full parity.
- [ ] **Lot 4 — Validation & bundle**
  - [ ] Verify `cargo test --lib` (default, `test-commands`, `bc2`), `node tools/build.mjs`, Node tests, size delta, R4 delta, and write `tmp/lane.bundle` + `tmp/REPORT.md`.
