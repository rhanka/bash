# Feature: L16b S5 (N5) curl argument parsing

## Objective
Parse curl requests into owned options for N6, N8 and N9. Keep network access
and command registration unchanged. Pin the 08-parse case from the lot design.

## Scope / Guardrails
- Work in tmp/plan-n5 and commit in its tmp/lane-clone via make commit with hooks.
- English text, zero Python, no attribution trailers or new dependencies.
- Target 740 changed lines outside cases, split before 950, hard limit 1000.
- No growth in shipped gzip-9 core bytes. No host requests or VFS access.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/curl_args.rs`
  - `test/parity/l16b-s5.test.mjs`
  - `test/cases/l16b-s5/08-parse.case.json` (unchanged import)
  - `test/cases/l16b-s5/08-parse.snap.json` (unchanged import)
- **Forbidden Paths (must not change in this branch)**:
  - All other paths including other slices, registry, host, WIT, generated files,
    budgets, exclusions, manifests, Makefile, LICENSE, Dockerfile*, docker-compose*.yml,
    .github/workflows/** and .githooks/**.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None planned.
- **Exception process**:
  - Record BR16b-EXn with reason, impact and rollback before any exception.

## Feedback Loop
Round 1 of PR #259 covers help precedence, short bundles, redirect counts,
silent parse errors and the bare dash. Regressions live in curl_args.rs.
Round 2 checks all 14 value-taking short options against just-bash 3.6.0,
including attached, separate and bundled forms and diagnostics for bundled dashes.
Keep the 08-parse pair unchanged and exercise the scanner with native regressions.
No exceptions requested. Refer ambiguities to the conductor.

## Plan / Todo (lot-based)
- [x] Measure origin/main and import the unchanged oracle pair.
- [x] Implement bounded option parsing, ordered actions, help and errors.
- [x] Check native limits, snapshots, both library feature sets and release size.
- [x] Audit paths and commits for the lane bundle. CI and scope file removal belong to integration.
