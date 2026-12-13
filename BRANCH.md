# Fix: L6a-3 review round 1 (PR #145)

## Objective
Close every blocking finding of the round-1 review of slice L6a-3: pin the three wrapper/`source`
observations that already follow the spec with recorded oracle cases, fix the single real host-read
defect, and keep the size gate under the existing caps.

## Scope / Guardrails
- Scope limited to the host-read trust gate, the L6a test suites and four new oracle cases.
- Branch work in worktree `tmp/l6a-3` on `feat/l6a-3`; commits land through a local clone bundle
  (the conductor fetches it).
- No AI/agent attribution in commits; English messages; each commit at most 150 changed lines.
- Zero Python. Release builds only, one cargo compilation machine-wide.
- No behaviour change beyond the untrusted `st.size` gate: the wrapper and `source` paths keep the
  semantics already recorded by cases 01-66.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/host_read.rs`, `kernel/src/fiber/dispatch_tests.rs`
  - `test/l6a-security.test.mjs`
  - `test/cases/l6a/67-*` through `test/cases/l6a/70-*` (case and snapshot pairs)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `Cargo.toml`, `Cargo.lock`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `tools/size-gate.mjs`
  - `host/**`, `wit/**`, `harness/**`
  - `kernel/src/**` other than the two files listed above
  - `test/cases/**` outside `test/cases/l6a/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`, `spec/lots/L6a.md` (only when a finding proves a divergence row or a spec
    sentence is wrong, never to relax a recorded behaviour)
- **Exception process**:
  - Declare exception ID `BR145R1-EXn` in `## Feedback Loop` before touching any conditional or
    forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Open: none. Findings 1-4 are spec-conformant (cases 67-70); finding 5 is fixed here; the host-side
  `maxLiveBytes` refusal of a lying `st.size` is host policy, out of this slice.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/l6a-3` on `feat/l6a-3` (PR #145); shared cargo target through `dist/target`.
  - [x] Baseline core gzip 539,441 bytes, R4 3,511 panic sites of the 3,599 ceiling.
- [x] **Lot 1 — Findings 1-4: refute with the oracle**
  - [x] Case 67 `command` bare `-` and empty queries; case 68 `source` on a directory target.
  - [x] Case 69 `command -v` slash function and shadowing; case 70 wrapper nesting and operands.
  - [x] Direct `dispatch_case!` rows for `exec command -v`, `builtin -n` and `command -`.
- [x] **Lot 2 — Finding 5: untrusted `st.size`**
  - [x] `usize::try_from(size)` and the live-bytes charge stay inside `trusts_size`.
  - [x] Security test: a host script is capped on its bytes, never on the size its mount reports.
- [x] **Lot 3 — Final validation**
  - [x] `node tools/build.mjs` green; `cargo test --lib -- wrapper_ host_read` 38 passed.
  - [x] `node --test test/l6a-security.test.mjs test/parity/l6a.test.mjs test/l6a-caps.test.mjs
    test/l6a-coverage.test.mjs` 84 tests, 70 passed, 14 excluded, 0 failed.
  - [x] `origin/main` (`b2ef553b1e`, the L14a spec only) merged; `make size`: every cap and every
    named rule passes (R4 3,511/3,599, r1 43/49, r3 41/61, r5 0/6, r6 21/21, r10 265/266).
  - [x] No-growth rows: core, p-total and p-cold stay 6,461 B above the base CI build, the growth the
    stacked L6a-2 parent already carried; the lane brief reserves `size-budget.json` to the conductor,
    so no budget or judge was edited and this round's own delta is -16 B.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
