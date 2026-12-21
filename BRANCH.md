# Fix: PR #384 round-2 review fixes for companion unzip

## Objective
Fix the three blocking findings (B1, B2, B3) from round-2 review of PR #384 (`feat/companion-unzip`) and keep the PR within 1,000 changed lines.

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Commits inside `tmp/lane-clone`, <= 150 changed lines each, no AI/agent attribution.
- Zero Python. All new text in English.
- Match host Info-ZIP UnZip 6.00 byte-for-byte where possible; keep existing security guarantees intact.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `packages/bash-companion/**`
  - `test/companion*.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/**`
  - `host/**`
  - `wit/**`
  - `tools/**`
  - `size-budget.json`

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & merge**
  - [x] Merge `origin/main` into `feat/companion-unzip`.
  - [ ] Build dist with shared cargo target and confirm baseline tests.
- [ ] **Lot 1 — Fix B1, B2, B3 in `unzip.js` / `unzip-fs.js`**
  - [ ] B1: empty archive (0 entries) exits 1 with `warning [<name>]:  zipfile is empty`.
  - [ ] B2: `-d` creates only one missing path component; refuses missing parents with host `checkdir:` error and exit 2 while refusing symlink parents/targets.
  - [ ] B3: extracting a file over an existing directory skips silently with exit 0 under `-n`, reports `error:  cannot delete old <path>\n        Is a directory` and exits 50 under `-o` (continuing to other entries), and keeps non-interactive exit 1 hint under default mode.
- [ ] **Lot 2 — Pin B1, B2, B3 in tests (compact within 1,000-line PR budget)**
  - [ ] One test assertion group per finding comparing against host UnZip 6.00.
  - [ ] Run `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`.
- [ ] **Lot 3 — Final validation**
  - [ ] Check diff stats against `origin/main` (<= 1,000 changed lines excluding `BRANCH.md`).
  - [ ] Remove `BRANCH.md` in the final commit and write bundle + report.
