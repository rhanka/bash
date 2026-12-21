# Feat: Companion zstd PR 10a (entropy, bitstream, raw/RLE framing, CLI)

## Objective
Implement PR 10a of the companion package plan: pure-JS RFC 8878 zstd entropy and bitstream core (reverse bit reader, FSE, Huffman, XXH64), raw and RLE frame decoding with skippable/multi-frame support and bomb caps, and the `zstd` / `unzstd` / `zstdcat` CLI registered as lazy `trusted: false` descriptors. Compressed block sequences remain for PR 10b.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Commits <= 150 changed lines (insertions + deletions), atomic, no AI/agent attribution.
- Zero Python, zero third-party dependencies, zero `node:*` imports in `src/`.
- Core (`kernel/**`, `host/**`, `wit/**`, `size-budget.json`, `.track/**`) stays untouched.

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
  - None.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm scope boundaries (`BRANCH.md`).
- [ ] **Lot 1 — Entropy, bitstream, XXH64 core**
  - [ ] `zstd-xxh64.js`, `zstd-bits.js`, `zstd-huff.js`.
- [ ] **Lot 2 — Raw/RLE framing & CLI**
  - [ ] `zstd-frame.js`, `zstd.js`, registration in `src/utils/index.js`, `README.md`.
- [ ] **Lot 3 — Tests & verification**
  - [ ] `packages/bash-companion/test/utils-zstd.test.mjs`, `test/companion-zstd.test.mjs`, update command lists in `test/companion-pr{1,2,4,5}.test.mjs`.
  - [ ] Verify `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`, core build, and `node --test test/l1b-exec.test.mjs`.
  - [ ] Remove `BRANCH.md` in the last commit before bundle.
