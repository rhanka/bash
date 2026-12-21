# Fix: PR #384 round-3 review fixes for companion unzip

## Objective
Fix the two blocking findings (B1, B2) from round-3 review of PR #384 (`feat/companion-unzip`) while keeping the PR within 1,000 changed lines (excluding `BRANCH.md`).

## Scope / Guardrails
- Scope limited to `packages/bash-companion/**` and `test/companion*.test.mjs`.
- Commits inside `tmp/lane-clone`, <= 150 changed lines each, no AI/agent attribution.
- Zero Python. All new text in English.
- Match host Info-ZIP UnZip 6.00 byte-for-byte; keep existing security guarantees intact.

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
  - [ ] Build dist with shared cargo target and reproduce B1 and B2.
- [ ] **Lot 1 — Fix B1 and B2 in `unzip*.js`**
  - [ ] B1: route missing-archive error to stdout in `-t`/`-tq`, suppress output in `-p`/`-pq`, keep stderr elsewhere (exit 9).
  - [ ] B2: parse EOCD archive comment (CRLF-normalized, newline-terminated if non-empty), display after `Archive:  <name>` in non-quiet non-pipe modes, and implement `-z` (display comment only, exit 0).
- [ ] **Lot 2 — Pin B1 and B2 in tests (compact within 1,000-line PR budget)**
  - [ ] One test per finding comparing against host UnZip 6.00.
  - [ ] Run `node --test test/companion*.test.mjs packages/bash-companion/test/*.test.mjs`.
- [ ] **Lot 3 — Final validation**
  - [ ] Check size-gate rule counts and diff stats against `origin/main` (<= 1,000 changed lines excluding `BRANCH.md`).
  - [ ] Remove `BRANCH.md` in the final commit and write bundle + `tmp/REPORT-fix.md`.
