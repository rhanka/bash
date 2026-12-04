# Perf: Restore Gate L2 B_cold and M1 budgets on the default entry

## Objective
- Bring the default entry (`@sentropic/bash`) back under its unchanged Gate L2 budgets
  (`B_cold <= 58,000`, `B_total <= 75,000`, `Z_cold <= 30,000`, `Z_total <= 50,000`, `T <= 110,000`,
  `M1 <= 25.0 ms`) stacked on `perf/gate-l2-restore`, with zero behaviour change and no relaxed
  budget.

## Scope / Guardrails
- Scope limited to host JS size reduction and lazy deferral, ABI table packing, Node adapter
  first-use deferral, cold-branch outlining in the Rust kernel for V8 Liftoff startup, bundler/build
  wiring, tests, and `plan/reports/GATE_L2.md`.
- No change to the frozen WIT (`wit/**`) or public TypeScript declarations (`types/**`).
- Default-deny holds. Zero Python. No Docker. All new text in English.
- Branch work in worktree `tmp/gl2-size`; commits of 150 changed lines or fewer (`BRANCH.md`
  excepted), no AI or agent attribution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `host/**`
  - `kernel/src/**`
  - `tools/abi-descriptors.mjs`
  - `tools/bundle.mjs`
  - `tools/build.mjs`
  - `test/**`
  - `plan/reports/GATE_L2.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `wit/**`
  - `types/**`
  - `packages/**`
  - `spec/**`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- Baseline stacked on `perf/gate-l2-restore` (`7538a53`): `B_cold = 62,478 B` (budget 58,000),
  `B_total = 74,372 B` (budget 75,000), `M1 = 28.37 ms` matched vs GO `24.06 ms` (+4.20 ms:
  import +0.42, new +0.78, first exec +2.81).
- Profiling of first exec (`echo hi`) shows +2.65 ms inside `fiber.run`: V8 Liftoff lazily compiles
  165,478 B of WASM bytecode (vs 97,938 B in GO), dominated by monolithic `Fiber::run_vm` (33.0 kB),
  `Lexer::run` (19.0 kB), `parse_word_impl` (7.1 kB), `Parser::parse_command` (5.9 kB),
  `Argument::run` (5.9 kB), `step_out` (5.8 kB), `Scalar::run` (4.4 kB), `Fiber::advance` (4.3 kB).

- Result (`perf/gl2-size`): `B_cold = 57,582 B` (+418 headroom under 58,000; −45 B vs GO),
  `Z_cold = 23,093 B`, `B_total = 71,120 B`, `Z_total = 37,437 B`, `T = 100,370 B`. Liftoff lazy
  bytecode on `echo hi` dropped from 165,478 B to 93,976 B (below GO's 97,938 B). `measure-l2`
  passes all budgets (`M1 = 24.731 ms` under load 18.7–21.8); 90 matched interleaved rounds show
  −0.437 ms vs GO and −3.641 ms vs split. `make check` green (687 pass, 0 fail).

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & profiling**
  - [x] Declare this `BRANCH.md` and profile M1 and JS cold-path bytes against GO `20dbf9d`.
- [x] **Lot 1 — Kernel M1 cold-branch outlining**
  - [x] Outline rare/cold branches in `vm.rs`, `lexer.rs`, `word.rs`, `parser.rs`, `expand.rs`,
        `fiber.rs`, `syntax.rs`, `echo.rs`, and `adapt.rs` with `#[inline(never)]` so Liftoff
        compiles only the hot path on first exec.
- [x] **Lot 2 — Node adapter deferral**
  - [x] Defer `OverlayFs` and `ReadWriteFs` (`dist/js/node/adapters.js`) to first use while
        preserving synchronous construction, `instanceof`, and `entries.test.mjs`.
- [x] **Lot 3 — ABI table packing and browser JS size reduction**
  - [x] Pack `host/core/abi/tables.js` (`tools/abi-descriptors.mjs` + `layout.js`).
  - [x] Compact `limits.js`, `facade.js`, `fs.js`, `driver.js`, `binding.js`, `bytes.js`, and move
        cold-unused helpers (`raceExec`, `sanitizeMessage`, `shellQuote`) to `ext.js`.
- [x] **Lot 4 — Verification & Gate L2 rerun**
  - [x] Full `make check` green (including LA1 15/15 and `test/measure-l2.test.mjs`).
  - [x] Full `node tools/measure-l2.mjs --variant committed` and matched interleaved rounds against
        GO `20dbf9d` with load reported.
  - [x] Update `plan/reports/GATE_L2.md`.
