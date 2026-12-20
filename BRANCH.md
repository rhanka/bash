# Feat: jq builtins PR 2 (formats, codepoints, regex, search)

## Objective
Implement the next group of missing jq builtins per `spec/lots/JQB.md` and the lane task:
format strings (`@base64`, `@base64d`, `@uri`, `@csv`, `@tsv`, `@sh`, `@html`, `@json`, `@text`),
codepoints (`ascii`, `explode`, `implode`), regex builtins (`test`, `match`, `capture`, `scan`,
`sub`, `gsub`, `splits`), search (`index`, `rindex`, `indices`), and `ltrimstr`/`rtrimstr`/`tonumber`
edge cases, reusing `crate::base64` and `crate::regex`. Keep total diff vs `feat/jq-builtins-1`
under 1,000 changed lines (including compact case/snapshot JSON).

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/jq_core/**`, `test/cases/jqb2/**`, `test/parity/jqb2.test.mjs`, and `spec/lots/JQB.md`.
- Commits inside `tmp/lane-clone`, atomic, `<= 150` changed lines each, no AI attribution.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/**`
  - `test/cases/jqb2/**`
  - `test/parity/jqb2.test.mjs`
  - `spec/lots/JQB.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `kernel/src/mem/**`
  - `kernel/src/glue/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
- [ ] **Lot 1 — Format strings & codepoints (`@*`, `ascii`, `explode`, `implode`)**
- [ ] **Lot 2 — Search (`index`, `rindex`, `indices`) & `ltrimstr`/`rtrimstr`/`tonumber` edges**
- [ ] **Lot 3 — Regex builtins (`test`, `match`, `capture`, `scan`, `sub`, `gsub`, `splits`)**
- [ ] **Lot 4 — Tests, oracle snapshots, `JQB.md` update, size & R4 verification**
- [ ] **Lot 5 — Final build, remove `BRANCH.md`, bundle `tmp/lane.bundle`**
