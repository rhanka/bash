# Build: Compute conservative command closures

- **Branch** `build/lazy-closures`
- **Base** Lot 3a at `aef9b757c8`
- **License** Apache-2.0

## Objective

Compute conservative command closures from optimized Wasm, starting with the jq and yq pilot families. Report eager placement and rejected dependencies, with a shipped-artifact delta of `0/0/0`.

## Scope / Guardrails

- Worktree `tmp/lazy-lot3b-graph`.
- Keep closure analysis in standalone Node build tooling and use synthetic in-memory Wasm for local verification.
- Keep the report under the worktree's ignored `tmp/` directory.
- Local implementation and verification only. Use English for code and documentation.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths**
  - `BRANCH.md`
  - `tools/lazy/decode.mjs`
  - `tools/lazy/graph.mjs`
  - `tools/lazy/groups.mjs`
  - `tools/lazy/groups.json`
  - `test/lazy/graph.test.mjs`
- **Forbidden Paths**
  - `kernel/**`, `host/**`, `.github/workflows/**`, `tools/build.mjs`, `tools/wasm-sections.mjs`, `tools/lazy/names.mjs`, `tools/lazy/stage.mjs`, `tools/pins.json`, `tools/components.json`, `tools/size-gate.mjs`, `size-budget.json`, `package.json`, `.track/**`, `Makefile`, `LICENSE`, `.githooks/**`, `docker-compose*.yml`, `Dockerfile*`, `harness.profile.json`
  - All other tracked paths outside the allowlist.
- **Conditional Paths**
  - None.
- **Exception process**
  - Record an approved `BRxx-EXn` scope exception in the feedback loop with its reason, impact and rollback strategy before touching any path outside the allowlist.

## Feedback Loop

No scope exceptions.

## Plan / Todo (lot-based)

- [x] Confirm the Lot 3a base and path boundaries.
- [x] Decode Wasm instructions and initialization references with bounded reads.
- [x] Validate pilot rules and compute eager placement, witnesses and body-byte diffs.
- [x] Verify closure rules and group formatting with synthetic Wasm fixtures.
