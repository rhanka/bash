# Feature — L16b S6 curl request bodies

## Objective
Turn N5 options into a bounded, resumable request and encode cookie pairs for the VFS.
Verify the native handoff against the pinned 09-data and 10-meta probes before N9 registration.

## Scope / Guardrails
- Work in tmp/plan-n6 on feat/l16b-s6 with the local bundle workflow and commit hook.
- No network access, command registration, dependencies or shipped core growth.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/parts/curl_body.rs`
  - `kernel/tests/l16b-s6.rs`
  - `test/l16b-s6.test.mjs`
  - `test/parity/l16b-s6.test.mjs`
  - `test/registry/l16b-s6.json`
  - `test/cases/l16b-s6/**` (unchanged oracle pairs only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `Dockerfile*`, `docker-compose*.yml`
  - `.github/workflows/**`, `.githooks/**`, `size-budget.json`, `spec/**`
  - All other slices, registry, bindings, judges and exclusions.
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - Any unlisted path requires an exception.
- **Exception process**:
  - Record BR16b-EXn with reason, impact and rollback before any exception.

## Feedback Loop
- No exceptions. N9 owns the transport handoff and loopback replay.
- Review of PR #278 found differences in encoded data, raw query spaces, literal cookies
  and multipart file metadata. Check the request bytes in native tests before transport.

## Plan / Todo (lot-based)
- [x] Confirm N5 interface and baseline revision.
- [x] Build the request frame and exercise both oracle groups with tiny fuel.
- [x] Run both release library suites, validate hashes and compare paired core sizes.
- [x] Correct all four review findings and repeat the release and size checks.
