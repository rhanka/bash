# Feat: SZ A2 — bounded decimal parser in `num`, core `dec2flt` removed

## Objective
Replace every `f64::from_str` call site of the kernel with a bounded, correctly rounded decimal parser
owned by `num`, so that `core` `dec2flt` (`decimal_seq`, `lemire`, `slow`, `common` and the
`POWER_OF_FIVE_128` table) leaves `kernel.core.wasm`. Spec: `spec/lots/SZ.md` section 5.3 and the section
9.3 row A2 (target about 11.5 KB gzip).

## Scope / Guardrails
- Scope limited to `kernel/src/num/`, plus the one `f64` call site that lives outside it (exception
  `BR79-EX1` below).
- Output parity with just-bash: every input the call sites accept returns the same bits as before.
- Zero recursion, no `unsafe`, no new crate, no `core::fmt` in the new parser, no panicking operation in
  kernel code (`get`, `get_mut`, `checked_*`, saturating arithmetic; limits are results).
- Make-only workflow; branch work in worktree `tmp/sz-a2`; no benchmark and no full `make check` on this
  machine (GitHub CI is the gate).
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/num/**`
  - `BRANCH.md`
  - `tmp/REPORT.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `spec/**`
  - `plan/**`
  - `Cargo.toml`, `kernel/Cargo.toml`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/format/printf.rs` (used under exception `BR79-EX1`)
- **Exception process**:
  - Declare exception ID `BR79-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: none raised.
- conductor/owner: none raised.
- `BR79-EX1` — `kernel/src/format/printf.rs`: the grep over `kernel/src` found a third `parse::<f64>()`
  site there (`LeadingInt::step`, the numeric-width scan of `%d`/`%i`/`%o`/`%u`/`%x`), which alone keeps
  `dec2flt` linked. Reason: the slice cannot meet its goal otherwise. Impact: 3 lines, one call replaced
  by `decimal_binary64(&raw[start..self.offset], 0, false)`, one import added. Rollback: restore the
  two-line `core::str::from_utf8(..).and_then(parse)` expression.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Worktree `tmp/sz-a2`, branch `spike/sz-a2`.
  - [x] Baseline `dist/js/kernel/kernel.core.wasm`: 1,041,997 B raw / 419,572 B gzip-9.
  - [x] Named baseline (symbols kept) for per-function attribution of `dec2flt`.
- [x] **Lot 1 — Bounded decimal parser in `num`**
  - [x] `decimal_binary64`: exact decimal to `mantissa * 10^power`, exact `5^p` product or division on
    `BigUint`, half-to-even against half a unit, ties resolved by the division remainder.
  - [x] Replace the `f64::from_str` call sites: `PrintfIntScan` and `PrintfFloatScan::finish` in `num`,
    and `LeadingInt` in `format/printf.rs` (`BR79-EX1`).
  - [x] Lot gate: `cargo test --manifest-path kernel/Cargo.toml --lib num` (28 passed).
- [x] **Lot 2 — Native edge-case tests (parser edge cases)**
  - [x] `parse_f64_rounds_ties_to_even`: the exact midpoints of `1.0` and of both subnormal boundaries.
  - [x] `parse_f64_matches_reference_corpus`: 2,000 seeded decimal strings, up to 60 digits and
    exponents to `+-800`, checked bit for bit against the reference parser.
  - [x] Long-digit and exponent cases already covered by `printf_float_rounds_long_mantissas_and_exponents`.
  - [x] Lot gate: `cargo test --manifest-path kernel/Cargo.toml --lib num` (28 passed).
- [x] **Lot 3 — Final validation**
  - [x] `make build`; `kernel.core.wasm` 1,025,956 B raw / 405,799 B gzip-9.
  - [x] Named rebuild: 0 `dec2flt` function bodies (baseline: 6 bodies, 2,333 B).
  - [x] `cargo clean --manifest-path kernel/Cargo.toml`.
  - [ ] PR body = this `BRANCH.md`; CI green on the PR.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
