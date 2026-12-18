# Feature — L15b-1 S7 yq registration

## Objective
Register yq as a standard command, connect the shared jq evaluator to YAML and JSON,
and replay the recorded L15b-1 cases with terminal limit checks.

## Scope / Guardrails
- Work in tmp/plan-y7 on feat/l15b1-s7. Commit in the lane clone with the message hook.
- English text, zero Python, no new dependencies or attribution.
- Measure core growth against main, J10 and the merged prerequisites. The owner approved growth beyond the 13,600 B stop.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`, `kernel/src/cmd/yq.rs`, `test/registry/yq.json`
  - `test/l15b1-s7.test.mjs`, `test/parity/l15b1-s7.test.mjs`, `kernel/tests/l15b1-s7.rs`
  - `test/cases/l15b1-s7/**` including the original 13-stream pair unchanged
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `Dockerfile*`, `docker-compose*.yml`, `spec/**`, `size-budget.json`, `.track/**`
  - Other command rows, generated files, exclusions and divergence records
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/cmd/parts/y_yaml.rs` for the poll split and document boundaries
  - `kernel/src/cmd/parts/y_emit.rs` for the R6 function size limit
  - `test/parity/fix-297b.test.mjs` for optional yq format coverage
  - `harness/parity/replay.mjs`, `host/core/bytes.js`, `test/bytes-decode.test.mjs`
- **Exception process**:
  - Record BR15b-EXn with rationale, impact and rollback before applying any exception.

## Feedback Loop
- Keep the parser refactoring from J10 and the Y5 path grouping fix and regression test
  when resolving the prerequisite merges. Keep the main budget unchanged.

- BR15b-EX1 — The owner requested outlining YamlReader::poll for R6. Limit changes in
  Y3 to outlining cursor work, preserving its charges and phase transitions. Revert
  the reader changes to restore the original poll loop. Keep R1 ≤ 49, R6 ≤ 21 and R10 ≤ 266.
- J10 now exposes the shared jq core in production and adapters use json::message.

- BR15b-EX2 — The owner requested strict replay of all registered YAML cases.
  Route missing exclusions through the existing resolver. Preserve initial U+FEFF
  in valid kernel text and count its bytes. Revert the decoder and harness fixes
  separately to restore the prior decoding and explicit exclusions requirement.
- BR15b-EX3 — A comment cannot start a document. Restrict slurp collection to
  started documents. Revert the boundary change to restore the extra null entry.
- BR15b-EX4 — After the jq merge, 22 functions exceed 6,000 bytes. Keep the
  YAML payload step separate from its caller to meet R6 without changing output
  or fuel accounting. Remove the inlining attribute to roll back.
- BR15b-EX5 — The mixed adapter regression also runs when only YAML and JSON
  are linked. Check unavailable writer calls explicitly while native tests
  compare all outputs. Full shell parity resumes as each dispatcher lands.

- PR #305 review B1 and B2 — Resolve null input, in-place output, front matter
  and slurp precedence in the command frame after argument validation. Keep
  the scanner, format adapters and shared jq evaluator unchanged.

## Plan / Todo (lot-based)
- [x] Lot 0 — Merge Y5 and main and identify paired size baselines.
- [x] Lot 1 — Register the frame and replay the recorded inputs.
- [x] Lot 2 — Check release library tests, WASM, parity, limits, registry and size rules.
- [x] Lot 3 — Merge the J10 vector change, fix strict replay and check the full Node suite.
- [x] Lot 4 — Fixed B1 and B2. The 428 flag probes and 24 front matter probes matched.
  R1 47, R6 21 and R10 251 meet their ceilings. R4 stayed at 3,593. The shipped
  core grew by 2 bytes under gzip -9. The existing core and package cap failures remain.
