# Feat: LA1-B agent slice mounted reads, ls, grep -n

## Objective
- Deliver LA1 increments 4–6 through the production shell.

## Scope / Guardrails
- Use the LA1 spec and the recorded Room 1 fixtures.
- Keep each increment within its §6 changed-line budget and use repository-local scratch.
- Prepare atomic commits for the conductor to apply.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/cmd/cat.rs`
  - `kernel/src/cmd/ls.rs`
  - `kernel/src/cmd/grep.rs`
  - `kernel/src/cmd/mod.rs`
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
- **Exception process**:
  - Declare a `BRxx-EXn` in the Feedback Loop with rationale, impact, and rollback.

## Feedback Loop
- **BR1a-EX1** (lane exception **BR-LA1A-EX1**) covers `kernel/src/format/mod.rs`, `kernel/src/format/escape.rs`, and `kernel/src/format/printf.rs` so format escape decoding, `%s` argument scans, and `%s` padding can checkpoint and resume in place. This is the shared L8b formatter, so the L8b tests must stay green. Roll back by reverting the printf checkpoint commits in reverse order, including the command integration, tests, and this exception.

## Plan / Todo (lot-based)
- [ ] **Lot 4 — Read from a mounted RAM root**
  - [ ] Cover delayed, empty, short and chunk-crossing reads and reuse of the mounted shell.
  - [ ] Lot gate `make build && node --test test/la1-shell.test.mjs`.
- [ ] **Lot 5 — Register ls**
  - [ ] Check the recorded directory, file and missing-path results on local and mounted roots.
  - [ ] Lot gate `make build && node --test test/la1-shell.test.mjs test/l1b-exec.test.mjs test/l2.test.mjs`.
- [ ] **Lot 6 — Register grep -n**
  - [ ] Check the numbered fixture match, direct file reads, no match and empty lines on stdin.
  - [ ] Lot gate `make build && node --test test/la1-shell.test.mjs test/l1b-exec.test.mjs test/l2.test.mjs`, then `make check`.
