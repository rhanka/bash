# Branch `perf/m3bw-arith-fast-path`

Reduce arithmetic evaluation and formatting cost in the `M3bW` while-loop benchmark, applying owner-approved Track decision `01MAYW2KRP1FJWJK25QKEQFQ93` (`sizeRaise: { node: "core", bytes: 600 }`, exact measured growth with zero extra margin, 2026-12-28 12:28 EST, verbatim "Oui, fusionner (Recommandé)", no npm publish).

**Base** `origin/main` at `0654f68ba1677a2cf05a70a54fafbc99f2e38f5f` (with `track/raise-442` to be merged first)

## Scope boundaries

- **Allowed Paths**
  - `BRANCH.md`
  - `kernel/src/fiber/arith.rs`
  - `kernel/src/fiber/pattern.rs`
  - `kernel/src/num/mod.rs`
  - `size-budget.json`
  - `tmp/REPORT-perf-m3bw-arith.md`
- **Forbidden Paths**
  - `.track/**`, `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`
  - `kernel/src/regex/**`, `kernel/src/cmd/sed_core/**`, and `kernel/src/cmd/grep.rs`
  - All other paths outside the allowlist
- **Conditional Paths**
  - None
