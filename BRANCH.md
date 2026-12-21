# Feature: jq builtins PR 2 (strings, regex, formats)

## Objective
Bring jq builtins PR 2 (`@base64`, `@base64d`, `@uri`, `@csv`, `@tsv`, `@sh`, `@html`, `@json`, `@text`, `ascii`, `explode`, `implode`, `index`, `rindex`, `indices`, `test`, `match`, `capture`, `scan`, `splits`, `sub`, `gsub`) from `origin/feat/jq-builtins-2` onto `origin/main`.

## Scope / Guardrails
- Scope limited to `jq_core` builtins, `CompiledRegex::group_names`, `JQB.md`, `DIVERGENCES.md` (if needed), and `jqb2` parity tests.
- Work in `tmp/lane-clone`; commits authored as Fabien Antoine; no AI/agent attribution.
- Zero Python. All new text in English. Shared cargo target only.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/eval/builtins.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/**`
  - `kernel/src/regex/mod.rs`
  - `spec/lots/JQB.md`
  - `DIVERGENCES.md`
  - `test/cases/jqb2/**`
  - `test/parity/jqb2.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/jq_core/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Measure baseline core wasm gzip and rule counts on `origin/main`.
- [ ] **Lot 1 — Merge PR 2 builtins onto main**
  - [ ] Merge `origin/feat/jq-builtins-2`, keeping `origin/main` structure for PR 1 builtins.
  - [ ] Reuse `js_string` / existing helpers and keep R1/R3/R4/R5/R6/R10 within ceilings.
- [ ] **Lot 2 — Final validation**
  - [ ] Verify `cargo test -p sentropic-bash-kernel`, `node tools/build.mjs`, `node --test test/parity/jqb*.test.mjs`, and `size-gate.mjs` rules.
  - [ ] Remove `BRANCH.md` in the final commit and write `tmp/lane.bundle` + `tmp/REPORT.md`.
