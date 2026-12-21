# feat: RFC 8878 compressed blocks for companion zstd (PR 10b)

## Objective
Add RFC 8878 compressed-block decoding (literals section with 1/4-stream Huffman and treeless reuse, sequences section with predefined/RLE/FSE/repeat modes, repeat offsets, and window match execution) to `@sentropic/bash-companion` so `zstd -d`, `unzstd`, and `zstdcat` decode frames produced by host `zstd` at levels 1, 3, 9, 19, and `--long`.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Pure ESM JS, zero third-party deps, zero `node:*` imports in `src/`.
- Commits <= 150 changed lines, no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `packages/bash-companion/**`
  - `test/companion*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `kernel/**`
  - `host/**`
  - `wit/**`
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- subagent/agent: none
- conductor/owner: none

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Clone into `tmp/lane-clone`, install `.githooks`, link shared cargo target.
  - [x] Confirm scope boundaries (`packages/bash-companion/**`, `test/companion*.test.mjs`).
- [ ] **Lot 1 — Compressed block decoder (literals + sequences)**
  - [ ] Add `zstd-seq.js` (LL/ML/OF tables, sequence decoding, repeat offsets, match copy).
  - [ ] Add `zstd-block.js` (literals raw/RLE/Huffman/treeless, block execution).
  - [ ] Wire compressed blocks into `zstd-frame.js` with growable window/output buffer.
- [ ] **Lot 2 — Interop & adversarial tests**
  - [ ] Add host `zstd` interop tests (levels 1, 3, 9, 19, `--long`, varied inputs) and corrupt-stream tests.
  - [ ] Update CLI test assertion, README, and version string.
- [ ] **Lot 3 — Final validation & bundle**
  - [ ] Fetch/merge `origin/main` if updated.
  - [ ] Run companion tests, core build, and `test/l1b-exec.test.mjs`.
  - [ ] Remove `BRANCH.md` in the final commit and produce `tmp/lane.bundle`.
