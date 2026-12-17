# Feature — L16a-1 S3 gzip encoder

## Objective
Assemble budgeted, resumable DEFLATE blocks and gzip members for A5 and A9.
Reproduce cases 13 and 14 and Node gzipSync block boundaries at levels 1–9.

## Scope / Guardrails
- Work on feat/l16a1-s3 in tmp/plan-a3 via the local lane clone and make commit.
- Keep the hook active, use English, and add no attribution or third-party dependencies.
- No Python, Docker, reference sources or registration. Stop at any shipped growth.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/deflate.rs`
  - `kernel/tests/l16a1-s3.rs`
  - `test/cases/l16a1-s3/**` (preserve cases 13 and 14, add zlib fixtures)
  - `test/l16a1-s3.test.mjs`
  - `test/parity/l16a1-s3.test.mjs`
  - `test/registry/l16a1-s3.json`
- **Forbidden Paths (must not change in this branch)**
  - All other paths, including other rows, `spec/**`, `size-budget.json`, `Makefile`,
    `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`,
    `docker-compose*.yml` and `Dockerfile*`.
- **Conditional Paths** — `kernel/src/cmd/parts/lz77.rs` under BR16a-EX1.
- **Exception process** — Record BR16a-EXn with reason, impact and rollback before any exception.

## Feedback Loop
BR16a-EX1 covers the A14 matcher for PR #252 review B1. A 65,535-byte
span cuts matches before the token buffer fills. Allow A3 to request token
boundaries while retaining history, lookahead and the explicit A14 block API.
Roll back the matcher and encoder changes together to restore byte slicing.

## Plan / Todo (lot-based)
- [x] Confirm scope, prerequisites and oracle IDs.
- [x] Integrate matching, tree costing, block emission, CRC and framing.
- [x] Check native parity, caps and resumptions, both library configurations and paired sizes.
- [x] Verify B1 with six gzip fixtures and both library configurations.
- [x] Compare 538 deterministic inputs at levels 1–9 against Node gzipSync.
- [x] Check the six reconstructed ASCII cases against just-bash 3.6.0.
