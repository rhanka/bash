# Feat: jq extra math functions (slice 7)

## Objective
Implement the 34 oracle-accepted extra jq math functions (`abs`, `ceil`, `round`, `trunc`, `log2`, `log10`, `exp`, `exp2`, `logb`, `nearbyint`, `drem`, `cbrt`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`, `expm1`, `log1p`, `hypot`, `fabs`, `copysign`, `fmax`, `fmin`, `fdim`, `fma`, `remainder`, `scalbln`, `modf`) reusing the compact `no_std` helpers in `kernel/src/num/math.rs`, with oracle-recorded parity snapshots and documented 1-ulp divergences.

## Scope / Guardrails
- Scope limited to jq math builtins, shared `num` helpers, parity cases, and divergence rows.
- Make-only workflow; branch work in worktree `tmp/jq-math-extra` (branch `feat/jq-math-extra`).
- Commits via `git commit` with author/committer Fabien Antoine; no AI/agent attribution (hook + CI).
- Zero Python, no Docker, no `/tmp` writes (worktree `tmp/` only). Clean room: oracle adapter run black-box only.
- Total PR <= 1,000 changed lines excluding `BRANCH.md`; atomic commits <= 150 lines each.
- Keep rule counts `r1<=49, r3<=61, r4<=3599, r5<=6, r6<=21, r10<=266`; zero new panic sites, zero `unsafe`, zero new dependencies.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/num/math.rs`
  - `kernel/src/num/mod.rs`
  - `kernel/src/cmd/jq_core/eval/builtins.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/math.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/dispatch.rs`
  - `kernel/src/cmd/jq_core/eval/builtins/tests.rs`
  - `test/parity/jq-math-extra.test.mjs`
  - `test/cases/jq-math-extra/**`
  - `DIVERGENCES.md`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/jq_core/eval/builtins/dates.rs` (only if the `builtins` list must change; oracle probe shows it stays at 135 entries, so no exception is expected)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- Oracle probes (black-box, 2026-12-21): unary input-only functions ignore args unevaluated; binary-input functions (`drem`, `hypot`, `copysign`, `fmax`, `fmin`, `fdim`, `remainder`, `scalbln`) take the input plus one `to_num`-coerced argument and return `null` without evaluating the argument when the input is not a number; `fma` takes input plus two arguments with JS `+` semantics on the addend; `atan2` takes two numeric arguments and ignores the input (like `pow`). `builtins` stays at 135 entries on the oracle.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/jq-math-extra` on `feat/jq-math-extra` from `origin/main`.
  - [x] Confirm scope boundaries; no exceptions declared.
- [ ] **Lot 1 — Rounding and basic unary functions**
  - [ ] `abs`, `fabs`, `ceil`, `round`, `nearbyint`, `trunc`, `modf` in `num/math.rs` plus jq wiring and kernel tests.
  - [ ] Lot gate: `cargo test --release --locked --offline -p sentropic-bash-kernel --lib jq` (after waiting for cargo and touching jq sources).
- [ ] **Lot 2 — Exp, log, and root functions**
  - [ ] `exp`, `exp2`, `log2`, `log10`, `logb`, `expm1`, `log1p`, `cbrt` plus jq wiring and kernel tests.
- [ ] **Lot 3 — Trig, inverse trig, and hyperbolic functions**
  - [ ] `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh` plus jq wiring and kernel tests.
- [ ] **Lot 4 — Binary functions**
  - [ ] `hypot`, `copysign`, `fmax`, `fmin`, `fdim`, `fma`, `remainder`, `drem`, `scalbln` plus jq wiring and kernel tests.
- [ ] **Lot 5 — Parity snapshots and divergences**
  - [ ] Add `test/parity/jq-math-extra.test.mjs` with oracle-recorded snapshots in `test/cases/jq-math-extra/`.
  - [ ] Document 1-ulp `no_std` differences in `DIVERGENCES.md` after `V130` if observed.
- [ ] **Lot 6 — Final validation**
  - [ ] `cargo test`, `node tools/build.mjs`, `node --test test/parity/jqb*.test.mjs test/parity/jq-math-extra.test.mjs test/parity/l15a1-s10.test.mjs`, rule counts, core gzip-9 delta vs `origin/main`, `./tools/check-attribution.sh origin/main..HEAD`.
  - [ ] Write `tmp/REPORT.md` and `tmp/lane.bundle` (verified); remove `BRANCH.md` in the last commit before merge. No push, no PR.
