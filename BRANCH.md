# Feature: L16a-1 S16 bzip2 primitives

## Objective
Implement MSB bit I/O, bzip2 CRC, canonical codes, symbol maps and move-to-front ranks for the tar codec.

## Scope / Guardrails
- Work in `tmp/plan-a16` and commit in its lane clone.
- Use `make commit` with the attribution hook enabled.
- Keep oracle fixtures byte-identical and validate the primitives before command registration.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/bz_bits.rs`
  - `kernel/tests/l16a1-s16.rs`
  - `test/l16a1-s16.test.mjs`
  - `test/parity/l16a1-s16.test.mjs`
  - `test/registry/l16a1-s16.json`
  - `test/cases/l16a1-s16/**`
- **Forbidden Paths (must not change in this branch)**
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `size-budget.json`, `harness.profile.json`
  - Other slices' files, spec files, generated bindings, manifests and parity exclusions
- **Conditional Paths**
  - No exceptions requested. A required exception uses a BRxx-EXn entry with rationale, impact and rollback.

## Feedback Loop
- Report verification results and open divergences to the conductor in `tmp/REPORT.md`.

## Plan / Todo (lot-based)
- Confirm branch scope and capture the baseline build.
- Import the recorded 35-packing pair and implement the S16 primitives.
- Run the native slice and kernel tests, check the oracle hash and compare paired builds.
