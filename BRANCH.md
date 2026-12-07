# feat: L9b-1 slice S3 (wc and cut)

## Objective
Implement L9b-1 slice S3 (`wc`, `cut`, shared support helpers, native/JS tests) per `spec/lots/L9b-1.md`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths**: `kernel/src/cmd/wc.rs`, `kernel/src/cmd/cut.rs`, `kernel/src/cmd/support/**`, `kernel/src/cmd/mod.rs`, `test/**`, `BRANCH.md`.
- **Forbidden Paths**: `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`, `docker-compose*.yml`, `Dockerfile*`.
- **Conditional Paths**: `kernel/src/fiber.rs`, `kernel/build.rs`, `host/**`.

## Feedback Loop
- L9b-1 S2 (`head`, `tail`, `support::Count`) is not yet on `main`; S3 does not duplicate `support::Count`.

## Plan / Todo
- [x] **Lot 0 — Baseline & constraints**: confirm worktree `tmp/l9b1-s3` and scope boundaries.
- [x] **Lot 1 — Support helpers, `wc`, and `cut`**: `support/` helpers, `wc.rs`, `cut.rs`, `cmd/mod.rs`.
- [x] **Lot 2 — Tests & verification**: native unit/resumption tests, parity replay, S3 JS tests, build/Liftoff/snapshot gates.
