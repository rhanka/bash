# Fix: PR #383 round-2 review findings in bc2::sites (SZ-BC2 SH8e)

## Objective
Fix all 6 blocking findings (and note 7 if clean) from round-2 review of PR #383 (`review-383-r2.out.md`):
1. Pipeline followed by keyword (`!`, `time`, `}`) mis-parses.
2. Heredoc followed by `[[ ... ]]` loses the `[[` command site and opaque verdict.
3. Array assignment with nested parentheses (`a=((1))`, `a=(((1)))`).
4. Case patterns with nested parentheses (`case x in ((a))) ;; esac`).
5. Unclosed extglob at word start (`*(`, `*(printf`, `?(}~done]]`, `xin""]]?(`).
6. Parameter-expansion nesting beyond `ANALYSIS_DEPTH=64` not enforced in `bc2::sites`.

## Scope / Guardrails
- Scope limited to `kernel/src/fiber/bc2/sites.rs` and its tests (`test/szbc2-sh8e.test.mjs`).
- Work in `tmp/lane-clone`; deliver bundle `tmp/lane.bundle` for `refs/heads/feat/szbc2-sh8e`.
- Atomic commits <= 150 changed lines; no AI attribution.
- Zero Python. All new text in English.
- Default core (`bc2` off) stays byte-identical.
- No edits to `size-budget.json` or `.track/**`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/bc2/sites.rs`
  - `test/szbc2-sh8e.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - None
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.

## Feedback Loop
- None yet.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & reproduction**
  - [x] Merge `origin/main` into `feat/szbc2-sh8e`.
  - [ ] Reproduce findings 1–6 (and note 7) comparing shipped default core vs `bc2::sites`.
- [ ] **Lot 1 — Fix blocking findings 1–6 (and note 7 if clean)**
  - [ ] Fix each finding minimally in `kernel/src/fiber/bc2/sites.rs` matching shipped parser/walker byte-for-byte.
  - [ ] One test per finding in Rust unit tests and `test/szbc2-sh8e.test.mjs`.
- [ ] **Lot 2 — Verify & finalize**
  - [ ] Run `cargo test -p sentropic-bash-kernel --features bc2` and default, `node tools/build.mjs`, size/R4 checks, and `szbc2` node suites.
  - [ ] Remove `BRANCH.md` in last commit, create/verify `tmp/lane.bundle`, write `tmp/REPORT-fix.md`, remove `tmp/lane-clone`.
