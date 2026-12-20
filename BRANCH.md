# Feature: jq builtins parity (PR 1)

## Objective
Document the full roadmap for the 122 jq builtins missing vs just-bash 3.6.0 in `spec/lots/JQB.md`, and implement PR 1 (highest-usage core builtins) in `kernel/src/cmd/jq_core/**` with full fuel/work accounting and differential parity tests.

## Scope / Guardrails
- Scope limited to `jq_core` builtins, `spec/lots/JQB.md`, and jq parity/unit tests.
- Clean-room Rust/WASM; no reference source read; oracle run black-box only.
- Atomic commits <= 150 changed lines, author/committer Fabien Antoine, no AI attribution.
- Zero Python. All new text in English. Zero new R4 panic sites.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/**`
  - `kernel/src/cmd/jq.rs`
  - `spec/lots/JQB.md`
  - `test/**jq**`
  - `test/cases/jqb*/**`
  - `test/parity/jqb*.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths**: none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & spec**
  - [ ] Write `BRANCH.md` and `spec/lots/JQB.md` (all 122 missing builtins, yq sharing check, size estimates).
- [ ] **Lot 1 — Core PR 1 builtins**
  - [ ] Implement compact, metered native builtins in `kernel/src/cmd/jq_core/builtins*.rs` and wire into `eval.rs`.
- [ ] **Lot 2 — Parity & unit tests**
  - [ ] Record black-box oracle snapshots under `test/cases/jqb1/` and add `test/parity/jqb1.test.mjs`.
  - [ ] Add fuel-invariance and error checks.
- [ ] **Lot 3 — Final validation**
  - [ ] Build with `node tools/build.mjs`, run touched cargo and parity tests, measure size/R4 delta.
  - [ ] Remove `BRANCH.md` in final commit; write `tmp/REPORT.md` and bundle.
