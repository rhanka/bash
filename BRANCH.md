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
  - `host/core/driver.js`
  - `host/core/fs-batch.js`
  - `kernel/src/fs.rs`
  - `host/core/abi/binding.js`
  - `kernel/src/glue/adapt.rs`
  - `tools/abi-check.mjs`
  - `tools/build.mjs`
  - `kernel/src/mem/map.rs`
  - `kernel/src/regex/engine.rs`
  - `kernel/src/regex/mod.rs`
- **Exception process**:
  - Declare a `BRxx-EXn` in the Feedback Loop with rationale, impact, and rollback.

## Feedback Loop
- **BR34-EX1** (`BR-LA1B-EX1` in the lane)
  - Reason. The mounted filesystem adapter exposes whole-file reads, and the local VFS owns directory enumeration.
  - Impact. `host/core/driver.js` and `host/core/fs-batch.js` bound and release mounted read snapshots and report mounted listing overflow. `kernel/src/fs.rs` lets `ls` stop a local scan before materializing excess entries.
  - Rollback. Revert the review fix and this exception together to restore the preceding read and listing paths.
- **BR34-EX2**
  - Reason. The volume owner's separate kernel must receive the requesting shell's traversal work limit before reading a directory.
  - Impact. `host/core/driver.js`, `host/core/abi/binding.js`, `kernel/src/glue/adapt.rs`, `kernel/src/fs.rs`, and `tools/abi-check.mjs` pass and check a one-call work limit using a private core export. `tools/build.mjs` passes the same limit through the JCO adapter.
  - Rollback. Revert the private export, its driver and binding integration, and the sparse-directory test together.
- **BR34-EX3**
  - Reason. A paused local listing must resume at a saved key even if another operation edits the volume.
  - Impact. `kernel/src/fs.rs` and `kernel/src/mem/map.rs` support an inclusive seek. The command retains owned keys across fuel pauses.
  - Rollback. Revert both local fuel changes before reverting the scan cursor and its test.
- **BR34-EX4**
  - Reason. The mounted volume must apply both directory caps before copying entries and return the visited-key count to the requesting fiber.
  - Impact. The private core exports and both JS bindings exchange the remaining work and the visited count at the existing epoch boundary.
  - Rollback. Revert the entry-cap change before reverting the work accounting change and their tests.
- **BR34-EX5**
  - Reason. A grep match must preserve active regex threads and anchor context between fuel slices.
  - Impact. The regex engine retains its PikeVM state between windows. The existing synchronous entry points still use the same PikeVM.
  - Rollback. Revert the windowed matcher and its spanning-line test together.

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
