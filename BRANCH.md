# Branch `perf/m4-grep-count-fast-path`

Speed up `M4_grep` by counting exact-literal matches across complete short lines in a single input chunk.

**Base** `cbdd5300eb3d2cc719fa7ac71ccdf63a7fa35730`

## Scope boundaries

- **Allowed Paths**
  - `BRANCH.md`
  - `kernel/src/cmd/grep.rs`
  - `tmp/REPORT-perf-m4-grep.md`
- **Forbidden Paths**
  - `.track/**`, `kernel/src/regex/**`, `kernel/src/cmd/sed_core/**`
  - `tmp/refs/**`, `tmp/bench-engines/**`, `node_modules/**`
  - All other paths outside the allowlist
- **Conditional Paths**
  - None
