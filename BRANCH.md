# Feat: LA1-A agent slice commands pwd, printf, cat

## Objective
- Deliver the first three LA1 increments through the production shell.

## Scope / Guardrails
- Use the merged LA1 spec and its recorded fixtures.
- Keep each increment within its §6 changed-line budget and use repository-local scratch.
- Prepare atomic commits for the conductor to apply.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/pwd.rs`
  - `kernel/src/cmd/printf.rs`
  - `kernel/src/cmd/cat.rs`
  - `kernel/src/fiber/expand.rs`
  - `kernel/src/fiber/io.rs`
  - `kernel/src/fiber.rs`
  - `test/la1-shell.test.mjs`
  - `test/l1b-exec.test.mjs`
  - `test/l2.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `.track/**`
  - `kernel/src/format/mod.rs`
  - `kernel/src/format/escape.rs`
  - `kernel/src/format/printf.rs`
  - `kernel/src/format/strftime.rs`
  - `kernel/src/num/mod.rs`
- **Exception process**:
  - Declare a `BRxx-EXn` in the Feedback Loop with rationale, impact, and rollback.

## Feedback Loop
- **BR1a-EX1** (lane exception **BR-LA1A-EX1**) covers `kernel/src/format/mod.rs`, `kernel/src/format/escape.rs`, `kernel/src/format/printf.rs`, `kernel/src/format/strftime.rs`, and `kernel/src/num/mod.rs` so format parsing, argument scans, time rendering, and field padding can checkpoint and resume. This is the shared L8b formatter, so the L8b tests must stay green. Roll back by reverting the printf checkpoint commits in reverse order, including the command integration, tests, and this exception.

## Plan / Todo (lot-based)
- [ ] **Lot 1 — Register pwd**
  - [ ] Run the public cwd and command filtering witness in `test/la1-shell.test.mjs`.
  - [ ] Lot gate `make build && node --test test/la1-shell.test.mjs test/l1b-exec.test.mjs test/l2.test.mjs`.
- [ ] **Lot 2 — Register printf**
  - [ ] Run the three quoted oracle steps in `test/la1-shell.test.mjs`.
  - [ ] Lot gate `make build && node --test test/la1-shell.test.mjs test/l1b-exec.test.mjs test/l2.test.mjs`.
- [ ] **Lot 3 — Read local VFS and fd 0 with cat**
  - [ ] Run local file, stdin, pipeline, and low-fuel witnesses in `test/la1-shell.test.mjs`.
  - [ ] Lot gate `make build && node --test test/la1-shell.test.mjs test/l1b-exec.test.mjs test/l2.test.mjs`, then `make check`.
