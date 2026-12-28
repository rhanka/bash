# Branch `perf/m4-sed-exact-prefilter`

Accelerate bounded sed substitution for full ASCII literals with plain replacements. Validate the M4_sed output and timing, panic-site and function-size ceilings, and core gzip-9 no-growth gate.

**Base** `origin/main` at `cbdd5300eb3d2cc719fa7ac71ccdf63a7fa35730`

## Scope boundaries

- **Allowed Paths** — `BRANCH.md`, `kernel/src/regex/engine.rs`, `kernel/src/regex/mod.rs`, `kernel/src/regex/tests.rs`, `kernel/src/cmd/sed_core/exec.rs`, and `tmp/REPORT-perf-m4-sed.md`.
- **Forbidden Paths** — `.track/**`, `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`, `size-budget.json`, and all other paths outside the allowlist.
- **Conditional Paths** — none.

Run source checks locally. GitHub CI owns the full build, test, size, and benchmark gates.
