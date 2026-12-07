# feat: L9a-1 slice S1 (grep core, egrep, fgrep)

## Objective
Implement slice S1 of lot L9a-1 (`spec/lots/L9a-1.md`): rewrite `kernel/src/cmd/grep.rs` for `grep`, `egrep`, and `fgrep` using `kernel/src/cmd/support/mod.rs` helpers and `Fail::CmdLimit` (already on `main`), and add the S1 native unit, parity, coverage, limits, security, and fuzz tests.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/grep.rs`, `kernel/src/cmd/mod.rs`, `test/l9a1-*.test.mjs`, `test/parity/l9a1-s1.test.mjs`, `test/l1b-exec.test.mjs`, `test/l2.test.mjs`, `BRANCH.md`, plus declared scope exceptions `BR75-EX1` to `BR75-EX4`.
- Make-only workflow; branch work in worktree `tmp/l9a1-s1`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python, zero recursion, zero `unsafe` outside `mem`/`bindings`, zero new crates. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/grep.rs`
  - `kernel/src/cmd/mod.rs`
  - `test/l9a1-*.test.mjs`
  - `test/parity/l9a1-s1.test.mjs`
  - `test/l1b-exec.test.mjs`
  - `test/l2.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `docker-compose*.yml`
  - `Dockerfile*`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/glob/**`
  - `test/la1-shell.test.mjs`
  - `test/l1b-kernel.test.mjs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- **BR75-EX1** (`test/la1-shell.test.mjs`):
  - **Rationale:** The registry gains `egrep` and `fgrep` (changing the shared command list and `Shell::create` live heap by +564 B) and `grep` is rewritten under §4.5 rule 5 (no partial stdout before `maxOutputSize` is checked), so `grep -n x` on an oversized line now produces `""` on stdout rather than `"1:"`.
  - **Impact:** 1 line changed in `test/la1-shell.test.mjs:418` (`"1:"` -> `""`); no other LA1 test is altered.
  - **Rollback:** Revert the 1-line edit in `test/la1-shell.test.mjs` if reverting `kernel/src/cmd/grep.rs` to the LA1 pilot.
- **BR75-EX2** (`test/l1b-kernel.test.mjs`):
  - **Rationale:** The registry gains `egrep` and `fgrep`, which changes the shared command list (10 vs 8 commands) and increases `Shell::create` live heap by +564 B (`commands` capacity 8 -> 16 and 4 stubs in `/bin` and `/usr/bin`), shifting the free-space boundary in the cwd fallback test.
  - **Impact:** 1 line changed in `test/l1b-kernel.test.mjs:336` (`ceiling - 445_000n` -> `ceiling - 500_000n`), preserving the exact 100,000 B / 4,096 B boundary assertions.
  - **Rollback:** Revert the 1-line edit in `test/l1b-kernel.test.mjs` if `egrep`/`fgrep` registration is removed.
- **BR75-EX3** (`test/snapshot.test.mjs`, conductor decision 07/12):
  - **Rationale:** The kernel image holds a 1 MiB stack (16 pages) plus static data. Static data has filled the one remaining page: grep's plain help text (1,687 B, required by §4.5) puts it 540 B over, so the build emits `initialPages: 18`. The pinned value 17 was the count observed when the test was written, not a spec budget: L2c only requires the manifest to match the build's exact count. Every command slice adds help text, so this pin moves with explicit, reviewed bumps.
  - **Impact:** 1 line in `test/snapshot.test.mjs` (17 -> 18): +64 KiB of initial linear memory per instance, against a 256 MiB cap. The raw and gzip wasm budgets and the Liftoff cap are unchanged and still gated.
  - **Rollback:** Revert the line once static data drops back under 17 pages.
- **BR75-EX4** (1,200-line PR cap, §2.2, conductor decision 07/12):
  - **Rationale:** `grep`, `egrep` and `fgrep` live in one file by spec (§3, §4.5), and the rewritten `grep.rs` is about 1,190 lines by itself. The S1 tests (parity replay, limits, coverage, fuzz, security) bring the PR to about 1,750 changed lines. Splitting would either land the code without its tests or need an artificial second feature cut. The slice was already reviewed as one unit (two Hydrogen rounds).
  - **Impact:** One PR over the cap; every commit stays at or below 150 changed lines.
  - **Rollback:** None needed: the cap is a review-size rule, not a runtime property.
- subagent/agent: `attention` — Storing `HELP` (1,687 B) as a plain `&'static str` pushes unoptimized `kernel` static data + `.bss` to `1,114,652` B (+540 B over 17 pages = `1,114,112` B), so `make build` emits `initialPages: 18` (`test/snapshot.test.mjs:315` fails `18 !== 17`). `grep.rs` has 0 `panic::Location` entries and 234 B total unique non-`HELP`/non-`SPEC` strings; cutting >=540 B requires static-data cleanup outside this slice.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l9a1-s1` and branch `feat/l9a1-s1` merged with `main`.
  - [x] Declare scope exceptions `BR75-EX1` (`test/la1-shell.test.mjs`) and `BR75-EX2` (`test/l1b-kernel.test.mjs`).
- [x] **Lot 1 — grep/egrep/fgrep core**
  - [x] Confirm `Fail::CmdLimit` and `kernel/src/cmd/support/mod.rs` are on `main`.
  - [x] Rewrite `kernel/src/cmd/grep.rs` for `grep`, `egrep`, `fgrep`, 21-flag table, option scan, pattern list, modes, outputs, limits, prefilter, resumable `VfsAccess`, plain `&'static str` `HELP`, and `support::{help, limit, unknown_option, invalid_bundle_opt, usage_error}`.
  - [x] Update `COVERAGE_FEATURES.len()` assertion in `kernel/src/cmd/mod.rs` (`189` -> `209`, +20).
- [x] **Lot 2 — Native and JS verification**
  - [x] Add native unit and resumption tests in `kernel/src/cmd/grep.rs` (`cargo test --lib cmd`: 34/34 pass).
  - [x] Update registry and coverage assertions in `test/l2.test.mjs`, `test/l1b-exec.test.mjs`, `test/la1-shell.test.mjs`, `test/l1b-kernel.test.mjs`.
  - [x] Add `test/parity/l9a1-s1.test.mjs`, `test/l9a1-coverage.test.mjs`, `test/l9a1-limits.test.mjs`, `test/l9a1-security.test.mjs`, `test/l9a1-fuzz.test.mjs`.
  - [ ] Verify targeted `node --test` suites and 17-page snapshot (177/178 pass; `test/snapshot.test.mjs:315` blocked on `initialPages: 18` vs `17`).

## Spec §9 Confirmation Report
1. **WASM size (`dist/js/kernel/kernel.core.wasm`):** 957,630 B raw, 385,243 B gzip (level 9).
2. **Registry and coverage:** `COVERAGE_FEATURES.len()` `189` -> `209` (+20 `cmd:flag:grep:*` entries); `getCommandNames()` -> `["basename", "cat", "echo", "egrep", "env", "fgrep", "grep", "ls", "printf", "pwd"]`.
3. **Case coverage:** S1 option, diagnostic, and limit rows map to `test/cases/l9a1/s1-01`..`s1-54` (54 cases; 0 snapshot contradictions; M4 `bench/` gate `not covered` while `bench/` is absent).
4. **Main helpers and engine rules:** `Fail::CmdLimit` and `kernel/src/cmd/support/mod.rs` were already on `main`; `grep.rs` uses `support::{help, limit, unknown_option, invalid_bundle_opt, usage_error}` with plain `&'static str` `HELP`. `RegexFlags::whole_word` satisfies `P-L9a1-10`, non-UTF-8 bytes pass through unchanged (`P-L9a1-2`), and empty `-o` matches are omitted (`P-L9a1-1`).
5. **Changed lines:** `git diff --stat origin/main` reports 1,645 changed lines on tracked paths (1,765 total once `test/parity/l9a1-s1.test.mjs` +120 replaces emptied `test/parity/l9a1.test.mjs`).
