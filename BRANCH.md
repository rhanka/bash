# feat: complete the ls command (L9b slice S7)

## Objective
Complete the LA1 pilot `ls` to full just-bash parity per `spec/lots/L9b.md`
section 5.31 (slice S7): flags `-a -A -d -F -h -l -r -R -S -t -1`, operand
classification, name/size/time ordering, plain and long layouts, recursion,
18 oracle cases in `test/cases/l9b-s7/`, gzip cap 2 800 bytes.

## Scope / Guardrails
- Scope limited to slice S7 of `spec/lots/L9b.md` section 3 (table row S7)
  plus the global list there. No other command, no interpreter/VFS/host change.
- Merge verification runs in the lane's local clone using the shared Cargo targets.
- Commit in the local clone with the repository hook enabled.
- Zero Python. All new text in English.
- Behaviour evidence: the lot spec rows plus black-box oracle recordings
  (`tools/parity-record.mjs` against the just-bash adapter); no reference
  source was read.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/ls.rs`
  - `kernel/src/cmd/support/fs_err.rs`, `kernel/src/cmd/support/mode_fmt.rs`
    (identical-file rule, spec section 2.4 item 3)
  - `kernel/src/cmd/mod.rs` (only the `COVERAGE_FEATURES.len()` literal)
  - `kernel/src/cmd/support/mod.rs` (only the two module declarations)
  - `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (only registry counts/lists)
  - `test/l9b-s1-direct.test.mjs`, `test/l9b-s2-direct.test.mjs` (registry counts only)
  - `test/parity/exclusions.json` (only the slice's own entries; none needed
    on this base, Group D exclusions live in the parity test file)
  - `test/cases/l9b-s7/**`, `test/parity/l9b-s7.test.mjs`,
    `test/l9b-s7-*.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`,
    `LICENSE`, `kernel/build.rs`, `kernel/src/mem/**`, `kernel/src/fs.rs`,
    `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
    `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`,
    `DIVERGENCES.md`, every other file of `kernel/src/cmd/`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception declared.

## Plan / Todo (lot-based)
- [ ] **Review round 3 — Fix hidden-flag precedence, pseudo-entries, operand ordering and `-R` links**
  - [ ] `-a` beats `-A` in any order; `.`/`..` stay ahead of the sort with synthetic metadata.
  - [ ] Explicit symlink operands sort by their own `lstat`; `-R` never follows a directory link.
  - [ ] Case set `test/cases/l9b-s7-fix` with `test/parity/l9b-s7-fix.test.mjs`.
- [ ] **Review round 2 — Fix filesystem polling, operand diagnostics, and traversal**
  - [ ] Restore the merged S6 mode helper byte-for-byte and treat it as read-only.
  - [ ] Run the direct regressions, S7 parity replay and main size gate.
- [ ] **Merge lot — Integrate L9b slices S1–S6 from `origin/main`**
  - [ ] Reconcile `ls` with the shared filesystem helpers and coverage registry.
  - [ ] Replay the L9b suites and check the S7 exclusions against the merged shell.
  - [ ] Run release kernel tests and build. Report gzip, R4 and R6.
  - [ ] Verify the fast-forward bundle and write `tmp/REPORT-merge.md`.
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm worktree `tmp/l9b-s7`, branch `feat/l9b-s7-ls`, scope above.
  - [ ] Baseline gzip size and R4 panic-site count recorded for the report.
- [ ] **Lot 1 — Shared support** (`support/fs_err`, `support/mode_fmt`)
  - [ ] Create both modules per spec section 4.2 and declare them.
- [ ] **Lot 2 — `ls` completion** (spec section 5.31)
  - [ ] Option scan, `--help`, SPEC flags; classification pass and diagnostics.
  - [ ] Ordering (name pilot comparator, `-S`, `-t`, `-r`), plain layout.
  - [ ] Long layout (`total` count, true mode bits, human sizes, recent/old dates).
  - [ ] `-R` recursion with display paths and traversal limits.
  - [ ] Lot gate: `cargo test` for the touched module + `node tools/build.mjs`.
- [ ] **Lot 3 — Oracle cases and registry** (spec sections 6.7, 5.33)
  - [ ] 18 cases in `test/cases/l9b-s7/`, snapshots recorded black-box.
  - [ ] `test/parity/l9b-s7.test.mjs` (Group A replay + Group D direct) and
    `test/l9b-s7-ls.test.mjs` (direct, incl. the recent-window case 13).
  - [ ] `COVERAGE_FEATURES.len()` 225 -> 236; l1b/l2 registry lists updated.
- [ ] **Lot N — Final validation**
  - [ ] `node --test test/parity/l9b-s7.test.mjs test/l9b-s7-ls.test.mjs`
    plus touched registry tests; size delta vs cap; R4 delta.
  - [ ] Bundle the branch for the conductor; write `tmp/REPORT.md`.
  - [ ] Owner sign-off; remove `BRANCH.md` in the last commit before merge.
