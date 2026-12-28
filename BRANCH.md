# Branch `perf/m4-sed-grep-combined`

Combine the reviewed `M4_sed` (`#437`, `020a8cfe7b`, `0.071×`, `+308 B gz-9`) and `M4_grep` (`#438`, `3b972449be`, `0.071×`, `+275 B gz-9`) fast paths on a single CI pass, applying owner-approved Track decision `01MAYEJ3YQHSH6TNK0C1VX4472` (`sizeRaise: { node: "core", bytes: 583 }`, 2026-12-28T13:43:10Z, verbatim "Oui, les trois (Recommandé)", no npm publish).

**Base** `origin/main` at `cbdd5300eb3d2cc719fa7ac71ccdf63a7fa35730` (to be updated with `#439` before push)

## Scope boundaries

- **Allowed Paths** — `BRANCH.md`, `kernel/src/regex/engine.rs`, `kernel/src/regex/mod.rs`, `kernel/src/regex/tests.rs`, `kernel/src/cmd/sed_core/exec.rs`, `kernel/src/cmd/grep.rs`, and `size-budget.json`.
- **Forbidden Paths** — `.track/**`, `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`, `tmp/refs/**`, `tmp/bench-engines/**`, `node_modules/**`, and all other paths outside the allowlist.
- **Conditional Paths** — none.

Run source checks locally. GitHub CI owns the full build, test, size, and benchmark gates.
