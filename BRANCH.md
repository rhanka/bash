# Branch `perf/m3bw-arith-fast-path`

Reduce arithmetic evaluation and formatting cost in the `M3bW` while-loop benchmark.

**Base** `cbdd5300eb3d2cc719fa7ac71ccdf63a7fa35730`

## Scope boundaries

- **Allowed Paths**
  - `BRANCH.md`
  - `kernel/src/fiber/arith.rs`
  - `kernel/src/fiber/pattern.rs`
  - `kernel/src/num/mod.rs`
  - `tmp/REPORT-perf-m3bw-arith.md`
- **Forbidden Paths**
  - `.track/**`
  - `kernel/src/regex/**`, `kernel/src/cmd/sed_core/**`, and `kernel/src/cmd/grep.rs`
  - All other paths outside the allowlist
- **Conditional Paths**
  - None
