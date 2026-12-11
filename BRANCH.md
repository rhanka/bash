# Feat: L6b-1 slice S5 — `compgen`

## Objective
Implement `compgen` in the `no_std` Rust/Wasm kernel with `just-bash@3.6.0` parity per
`spec/lots/L6b-1.md` sections 5.6, 6.5 (Cases 36-43), 7 and 9 (row `S-L6b1-2`), including the
shared `completion.rs` tables, the `Frame::CompgenCollect` continuation, and the size gate.

## Scope / Guardrails
- Scope limited to slice S5 of lot L6b-1 (spec section 3.1).
- Make-only workflow; branch work in worktree `tmp/l6b1-s5-compgen`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Measure-first (spec section 3): record the base core gzip size and the section 4.5
  table-byte delta in this file before writing generators.

Base measurement (commit b284057f, `gzip -9c kernel.core.wasm`):
raw 987484 B, gzip 399401 B.
Table measurement (spec 4.5 tables + `KW_TOKS` hoist only, unreferenced):
raw 987484 B, gzip 399400 B (delta ~0; tables are dead-stripped until referenced).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/compgen.rs`, `kernel/src/fiber/compgen_tests.rs` (new)
  - `kernel/src/fiber/completion.rs` (new, shared S5/S6 tables of spec 4.5)
  - `kernel/src/fiber/vm.rs` (dispatch arm, `mod` line, `Frame::CompgenCollect` variant and its
    three delegated arms only, spec 3.2 rule 8)
  - `kernel/src/fiber.rs` (`mod` lines only, next to `mod test_builtin;`)
  - `kernel/src/fiber/shopt.rs` (visibility of `SHOPT_EFF`, `SHOPT_STUBS` only)
  - `kernel/src/fiber/syntax/lexer.rs`, `kernel/src/fiber/syntax.rs` (byte-identical `KW_TOKS`
    hoist and re-export only)
  - `test/cases/l6b1/compgen-*.case.json` and recorded `.snap.json` (Room 1, delegated)
  - `test/cases/l6b1-r1*/**` (round-one cases and recorded snapshots)
  - `test/parity/l6b1-s5.test.mjs`, `test/parity/l6b1-r1.test.mjs`, `test/l6b1-s5-caps.test.mjs`
  - `test/parity/exclusions.json` (own `pending-l6b1-s5` entries; registration, then removal)
  - `DIVERGENCES.md` (Room 1 row for `S-L6b1-2` only, see exception below)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `kernel/src/cmd/**`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/shell.rs`,
    `kernel/src/glue/**`, `host/**`, `wit/**`, `tools/**`, `harness/**`, `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` — covered by `BR06b1-EX1` below (Room 1 registration delegated by the lane brief).
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR06b1-EX1`: the lane brief delegates the Room 1 prerequisite (spec section 1) to this lane:
  record Cases 36-43 against `just-bash@3.6.0`, register the `S-L6b1-2` row in `DIVERGENCES.md`
  with the next free `V` number, and add-then-remove `pending-l6b1-s5` entries in
  `test/parity/exclusions.json`. Reason: no Room 1 lane exists for this dispatch. Impact: one
  divergence row and one transient exclusions entry. Rollback: revert the registration commits;
  the strict cases then replay without the row.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm worktree `tmp/l6b1-s5-compgen` and scope boundaries.
  - [ ] Base size measured above; table-byte delta recorded before generators.
- [ ] **Lot 1 — Room 1 oracle cases (Cases 36-43)**
  - [ ] Case files, recorded snapshots, divergence row, pending entries (own commits).
- [ ] **Lot 2 — `compgen` implementation**
  - [ ] `completion.rs` tables, `compgen.rs` generators, `CompgenCollect` frame.
  - [ ] Native unit tests (>= 18), parity test, caps test.
- [ ] **Lot 3 — Final validation**
  - [ ] Merge `origin/main`, `make size` gate green except no-growth-over-base (reported).
  - [ ] Bundle for the conductor; report in `tmp/REPORT.md`.

## PR #138 round-one follow-up

- Replay the completion review cases, then fix word parsing, IFS delimiters, brace
  expansion, work accounting, completion reply collection and the mount grant probe.
- Allow `kernel/src/fiber/syntax/{parser,word}.rs` and `kernel/src/fiber/syntax.rs` for the
  existing standalone word parser entry point. Allow `kernel/src/fiber.rs` and
  `kernel/src/fiber/vm.rs` for the completion exit path.
- Preserve main's divergence IDs. Reserve V42 for the S-L6b1-2 candidate cap
  authorized in BR06b1-EX1 and remove the unauthorized completion exit exclusion.
- Validate the touched Rust and Node suites and the base-judged size gate.
