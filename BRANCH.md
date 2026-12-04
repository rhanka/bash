# Feat: LA1-E agent slice bounded command-site analysis

## Objective
Analyze command sites from the runtime parser and expose the bounded report through `Bash.analyze`.

## Scope / Guardrails
- Implement LA1 increments 12–14 in order. Run each RED before its implementation.
- Keep git metadata read-only. Deliver atomic patches of at most 150 changed lines each, excluding this file.
- Use the LA1 spec as the source of behavior. All new text is in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/syntax.rs`
  - `kernel/src/fiber/sites.rs`
  - `kernel/src/fiber/syntax/ast.rs`
  - `kernel/src/fiber/syntax/parser.rs`
  - `kernel/src/fiber/syntax/word.rs`
  - `kernel/src/fiber/syntax/lexer.rs`
  - `kernel/src/fiber/syntax/tests.rs`
  - `kernel/src/glue/mod.rs`
  - `kernel/src/glue/analysis.rs`
  - `host/core/analysis.js`
  - `host/core/facade.js`
  - `host/core/abi/binding.js`
  - `tools/abi-check.mjs`
  - `types/core.d.ts`
  - `test/la1-analysis.test.mjs`
  - `test/pack.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`
  - `.github/workflows/**`, `.githooks/**`, `docker-compose*.yml`, `Dockerfile*`
  - WIT, generated bindings and Room 1 recordings
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - All other versioned paths
- **Exception process**:
  - Declare a `BRxx-EXn` ID, rationale, impact and rollback in the Feedback Loop before editing.

## Feedback Loop
- BR13-EX1 allows `kernel/src/fiber/syntax/cond.rs` to pass conditional operands through the origin-aware word parser and retain source ranges for reconstructed operand buffers. The change keeps the same word flags. Roll back the conditional parser hunk to restore its prior operand path.
- BR13-EX2 allows `kernel/src/fiber/vm.rs` to exclude analysis-only coprocess nodes from runtime scheduling. Roll back the coprocess AST, parser, walker and VM changes together to restore the prior command variants.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm the lane and allowed paths.
- [x] **Lot 1 — LA1-E**
  - [x] Increment 12. Carry command-name source ranges and fold static argv.
  - [x] Increment 13. Traverse reachable sites, classify opaque forms and enforce caps.
  - [x] Increment 14. Transport bounded reports through the private core ABI and public analyzer.
- [x] **Lot 2 — Final validation**
  - [x] Run `make check` and verify ordered patches against HEAD.
