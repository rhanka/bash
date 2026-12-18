# Feature: jq core — L15a-1 slice S5b (comparisons, boolean policy, conditionals, try/optional)

## Objective
Close the remainder of row S5 of `spec/lots/L15a-1.md` (§5.3, §5.4) after S5a: the six comparisons with
the reference ordering, the boolean policy `and`/`or`/`//`/`not`, the `if`/`elif`/`else`/`end`
conditional, the error forms (`error(...)`, the unknown call, the empty-program diagnostic) and
optional evaluation (`try`/`catch`, postfix `?`), with the carried debt of splitting `Tok::Op` so
comparison diagnostics name the token as the reference does. `jq_core` keeps test-only linkage: the
shipped core must stay byte-identical (0 B raw and gzip-9).

## Scope / Guardrails
- Scope limited to slice S5b of lot L15a-1 (spec §3 allowed paths).
- Round 2 works in `tmp/fix-215` and commits in `tmp/lane-clone` with the attribution hook enabled.
- Zero Python. All new text in English.
- Rust builds release only, `nice -n 19`, `CARGO_BUILD_JOBS=4`, one compilation at a time
  in the existing memory scope using the shared target.
- Iterative parsing and evaluation (explicit stacks), spec limits (§7) and no panic paths.
- No new generic abstraction and no duplicated table: reuse the S1–S3 value model, decoder, renderer,
  budget and meter.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/**` (query, eval, tests; the value/JSON/render modules only if a shared
    helper is genuinely missing)
  - `test/cases/l15a1-s5/**` (including signed calls recorded with the oracle adapter)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `size-budget.json`, `kernel/src/limits.rs`, `kernel/src/cmd/mod.rs`, `kernel/src/cmd/jq.rs`
  - `DIVERGENCES.md`, `test/parity/exclusions.json` (no new divergence is expected in this slice)
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/parts/y_io.rs` (BR15a1-S5b-EX1 only)
  - `test/parity/l15a1-s5.test.mjs` (the gate for the case directory; it already covers 16–18)
- **Exception process**:
  - Declare exception ID `BR15a1-S5b-EXn` in `## Feedback Loop` before touching any
    conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- BR15a1-S5b-EX1 covers the two exhaustive matches in `kernel/src/cmd/parts/y_io.rs` added
  on main. S5b adds `QueryFail::Raise` to the shared error type. Propagate it from the JSON
  reader and map it to exit 5 in the yq test probe. Revert both arms if the variant is removed.
- The S5a file `test/parity/l15a1-s5.test.mjs`, which already hashes every case under
  `test/cases/l15a1-s5` and reports the shell steps as not covered while `jq` is unregistered (S10).
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Size
- Goal: slice under the 950-line seam. Stopping there delivers only the part before it and records
  the remainder as S5c in `tmp/REPORT.md`.
- Core gzip-9 and panic-site (R4) deltas are measured before and after; both must be 0 B and 0 sites.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/l15a1-s5b`, branch `feat/l15a1-s5b`, shared cargo target symlinked, lane clone.
  - [x] Baseline core raw and gzip-9 measured, R4 counted (3,593 sites).
- [x] **Lot 1 — Comparison tokens and the comparison level**
  - [x] Split `Tok::Op` into the six comparison tokens; lex `==`, `!=`, `<`, `<=`, `>`, `>=`.
  - [x] Parse one comparison per level (nonassoc), so `1<2<3` reports `Unexpected token LT at
        position 3` as the reference does.
  - [x] Evaluate `==`/`!=` through the metered structural equality and the ordering with the
        reference rules (numbers by binary64, strings by UTF-16, other pairs equal).
- [x] **Lot 2 — Boolean policy and conditionals**
  - [x] `//` keeps the truthy left results and runs the fallback only when there are none.
  - [x] `and`/`or` short-circuit per left result and emit booleans; `not` negates truthiness.
  - [x] `if`/`elif`/`else`/`end` with the omitted-else input rule and one branch run per condition
        result.
- [x] **Lot 3 — Errors and optional evaluation**
  - [x] `error` (arity 0 and 1) with the first-result argument and the empty-stream payload.
  - [x] Unknown calls raise `Unknown function: <name>` at evaluation.
  - [x] `try F catch C` and `F?` roll back every result of `F`, keep fatal limits uncatchable, and
        run the catch on the payload.
- [x] **Lot 4 — Proof and gates**
  - [x] Replay cases 16a–18b natively against the recorded snapshots plus direct tests.
  - [x] Lot gate: `cargo test -p sentropic-bash-kernel --lib` (with and without `test-commands`),
        `node tools/build.mjs`, `node --test` on the five named files; core delta 0 B.
- [x] **Lot 5 — Review round r1 (CHANGES-REQUIRED, B1–B9)**
  - [x] B1/B2: `try` and `catch` each take one prefix term, so a nested body binds its own catch.
  - [x] B3: `not` is a bare term and refuses an argument list (`not(...)`).
  - [x] B4: `f()` is a call with no argument, and `()` stays an empty group.
  - [x] B5: core `empty` ignores its arguments and answers nothing.
  - [x] B6: ordered comparison of non-finite numbers follows the sign of their difference.
  - [x] B7: `error(empty)` raises a null payload with an empty diagnostic detail.
  - [x] B8: an `if` section and a chained comparison name the keyword or closer they want.
  - [x] B9: a sign before an `if` group negates the term the group answers.
  - [x] Cases `20a`–`20i` recorded by running the oracle adapter and replayed natively.
- [ ] **Lot 6 — Review round 2 (B10)**
  - [ ] Keep the argument list attached to a signed call through the closing parenthesis.
  - [ ] Record and replay signed error, empty and unknown calls, including empty argument lists.
- [ ] **Lot N — Final validation**
  - [ ] Run both release library suites, the build, S5 parity and the requested Node gates.
  - [ ] Compare core gzip-9 and R4 with main and check R6 and R10.
  - [ ] Write the round 2 report and verify the fast-forward bundle before removing the clone.
