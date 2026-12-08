# Fix: SZ-0b bench harden (external review CHANGES-REQUIRED)

## Objective
Address every blocking finding from the second external review for PR #89 on branch fix/sz-0b-harden.

## Threat model (owner decision 07/12 22:55)
ERRORS, not FRAUD. Tampering by PR build hooks (build.rs, Cargo.toml, .cargo, tools/build.mjs writing into tmp/bench-base) is out of scope and is covered by the owner's CODEOWNERS review. No job isolation is attempted.

## Scope / Guardrails
- Scope limited to bench/**, .github/workflows/bench.yml, .github/CODEOWNERS, Makefile bench target, and test/sz-0b-*.test.mjs.
- Make-only workflow; branch work in worktree tmp/sz-0b-h.
- Commits via `make commit`; no AI attribution (hook + CI).
- Zero Python. All new text in English.
- No new dependency. Never write under /tmp. Never read tmp/refs/ or tmp/bench-engines/.
- Diff budget: round diff <= 600 lines; commits <= 150 lines.

## Round 4 (conductor decision)
- The browser probe (bench/browser-metrics.mjs, M1b) is REPORT-ONLY until OD14 freezes M1b: it never fails or passes the job, it reports `measured` / `mismatch` / `follow-up` plus the numbers, labelled "info only, not gating".
- Byte-equality and the asset scanner are removed: only the bytes actually served are reported (minus /__page.html and /favicon.ico). The reference stays metadata-and-file-sizes only (clean room).
- Round diff <= 350 lines (net may be negative); commit <= 140 changed lines.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `bench/**`
  - `.github/CODEOWNERS`
  - `.github/workflows/bench.yml`
  - `Makefile`
  - `test/sz-0b-bench.test.mjs`
  - `test/sz-0b-speed-gate.test.mjs`
  - `BRANCH.md`
  - `tmp/REPORT.md`
  - `tmp/REPORT-fix2.md`
  - `tmp/REPORT-fix4.md`
- **Forbidden Paths (must not change in this branch)**:
  - `package.json`
  - `LICENSE`
  - `.githooks/**`
  - `kernel/**`
  - `host/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `CODEOWNERS` (deletion via move to .github/CODEOWNERS)
- **Exception process**:
  - Declare exception ID `BR80-EX1` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- external review: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- BR80-EX1: Makefile + .github/workflows/bench.yml are forbidden defaults (harness.profile.json) but required by task items 2-3 (base-first build, base judges, paths extension). Impact: bench gate hardening only; no runtime behavior change. Rollback: revert those two files.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree tmp/sz-0b-h and branch fix/sz-0b-harden from main.
  - [x] Confirm scope boundaries and declare BR80-EX1 exception.
- [x] **Lot 1 — Clean room + CODEOWNERS + speed-gate**
  - [x] Items 1, 2, 5, 6, 8, 9 fixes + tests.
  - [x] Lot gate: node --test test/sz-0b-*.test.mjs
- [x] **Lot 2 — Bench workflow + measurement**
  - [x] Items 3, 4, 7 fixes + tests.
  - [x] Lot gate: node --test test/sz-0b-*.test.mjs
- [x] **Lot N — Final validation**
  - [x] node --test test/sz-0b-*.test.mjs
  - [x] tmp/REPORT-fix2.md (<=12 lines, findings, files, tests, commit plan JSON)
  - [ ] Owner sign-off; remove BRANCH.md in the last commit before merge.
