# SZ-BC2 S2c-2 — Device, host-mount and descriptor redirections

## Objective
Second half of row S2c (`spec/lots/SZ-BC2.md` §6.2) in the candidate engine: redirections whose
literal target is `/dev/*` or a host mount, with host I/O resumable across polls, descriptor
duplication and closing (`n>&m`, `n<&m`, `n>&-`, moves), `&>`, `&>>`, `<>` and `>|` with
`noclobber`. Targets stay literal: dynamic targets remain compile-time rejections.

## Scope / Guardrails
- Work in the local clone under `tmp/szbc2-s2c2/tmp/lane-clone` on `feat/szbc2-s2c2`.
- The shipped engine stays the default; every kernel change is behind `#[cfg(feature = "bc2")]`
  (shipped core gzip delta 0). The candidate reuses the shared redirection services.
- `sh2: unsupported` only at compile time, before any effect.
- Shared cargo target, one compilation at a time. Commits within 150 changed lines.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`, `kernel/src/fiber/bc2/**`
  - `kernel/src/fiber/vm.rs`: one `#[cfg(feature = "bc2")]` module declaration at the end of the file, so
    the bridge reaches the VM-private redirection helpers and no shipped source line moves
  - `test/szbc2-s2c2.test.mjs`, `test/szbc2.test.mjs` (rows now admitted)
  - `test/cases/szbc2-s2c2/**`, `test/parity/szbc2-s2c2.test.mjs`
- **Forbidden Paths (must not change in this branch)**
  - `size-budget.json`, `.track/**`, `bench/**`, `tools/**`
  - `Makefile`, `package.json`, `LICENSE`, `.github/workflows/**`, `.githooks/**`
  - shipped-engine sources outside `#[cfg(feature = "bc2")]`
- **Conditional Paths (allowed only with explicit exception)**
  - `DIVERGENCES.md`, `test/parity/exclusions.json` for a justified oracle divergence
- **Exception process**
  - Declare BRS2C2-EXn in the feedback loop with reason, impact and rollback before expanding scope.

## Feedback Loop
No exceptions declared.

## Integration with S5a (PR #334)
`feat/szbc2-s5a` is merged into this branch (merge commit only, both sides kept). Its scope joins the allowed paths:
`test/szbc2-s5a.test.mjs`, `test/cases/szbc2-s5a/**`, `test/parity/szbc2-s5a.test.mjs`, `test/parity/exclusions.json`.
Shared helpers keep the S2c-2 redirection services; `step_tok` keeps the S2c-2 signature (no `cwd`/`noclobber`).

## Plan / Todo (lot-based)
- [x] Lot 0 — Branch scope.
- [x] Lot 1 — Lexer and compiler: new operators, literal-target rule, fd 0 duplication guard.
- [x] Lot 2 — Dispatch: shared redirection services, host suspension and resume, host write flush.
- [x] Lot 3 — Differential tests, fuzz, oracle snapshot and parity test.
- [x] Lot 4 — Kernel tests in both configurations, release build, Node suites, size report.
