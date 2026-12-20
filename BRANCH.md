# Perf: Remove Ast::parse* from bc2::pexp, bc2::brace, and candidate arithmetic

## Objective
Size precursor SH7a (`spec/lots/SZ-BC2.md` §6): on the switched build (`default = ["bc2"]`, measured locally only), remove `Ast::parse_word` / `Ast::parse_arg_word` / `Ast::parse_arith_only` calls from `bc2::pexp`, `bc2::brace`, and the arithmetic path used by the candidate (`fiber::arith::parse_arith_scratch`), using compact bc2 parsers instead. Keep the shipped core (`default = []`) byte-identical. Do not touch `alias.rs` or `compgen.rs` (S7b/S7c in review).

## Scope / Guardrails
- Worktree: `/home/antoinefa/src/bash/tmp/szbc2-sh7a`, branch `feat/szbc2-sh7a` (base `ef0730a7db`).
- Commits built in `tmp/lane-clone` (<= 150 changed lines each, no AI attribution).
- Zero Python. Shared cargo target only (`/home/antoinefa/src/bash/tmp/cargo-target`).
- Hard cap: 850 changed lines total.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/arith.rs`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/arith_parse.rs`
  - `kernel/src/fiber/bc2/brace.rs`
  - `kernel/src/fiber/bc2/pexp.rs`
  - `kernel/src/fiber/bc2/sh7a_tests.rs`
  - `test/szbc2-sh7a.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/src/fiber/alias.rs`
  - `kernel/src/fiber/compgen.rs`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/Cargo.toml` (only edited temporarily during local switched measurement, never committed)

## Feedback Loop
- Baseline switched build (`ef0730a7db`, `default = ["bc2"]`): raw `2,274,967 B`, Node gzip-9 `924,587 B`, `fiber::syntax` `95,343 B opt`.
- Remaining callers of `Ast::parse` in switched twin: `compgen_ast_parse` (S7c, forbidden), `program::parse_and_enter_kind` (S7b).
- Remaining callers of `Ast::parse_word` in switched twin: `bc2::pexp::parse`, `compgen_parse_piece` (S7c, forbidden).
- Remaining caller of `Ast::parse_arith_only`: `fiber::arith::parse_arith_scratch`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
- [ ] **Lot 1 — `bc2::arith_parse` + `fiber::arith` cfg switch**
- [ ] **Lot 2 — Direct word/brace builder in `bc2::brace`**
- [ ] **Lot 3 — Direct param-expand builder in `bc2::pexp`**
- [ ] **Lot 4 — Tests, parity, switched call-graph & size delta**
