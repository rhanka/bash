# Feat: L13 slice S1 — `sed` registration, options, parser, addresses and `s`

## Objective
Land slice S1 of lot L13 (`spec/lots/L13.md` §2.2, §6.1): one registered kernel command `sed` with
the option layer, `--help`, script assembly, the parser and compiled program, addresses and ranges,
`s` (all flags but `w`), `p d q Q { } #`, files and stdin, diagnostics, output and the S1 limits,
resumable through `CmdPoll::Host`, with its unit tests and the recorded S1 oracle cases.

## Scope / Guardrails
- Scope limited to the new `sed` command, its core module, the two declared exceptions and the S1 tests.
- Make-only workflow; branch work in worktree `tmp/l13-s1`.
- Commits via the branch rules; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Clean room: no reference source read; the S1 snapshots come from black-box runs of the parity adapter.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/sed.rs` (new: SPEC, options, frame, I/O)
  - `kernel/src/cmd/sed_core/{mod,parse,exec}.rs` (new: program types, parser, executor)
  - `kernel/src/cmd/mod.rs` (`pub(crate) mod sed_core;`, `COVERAGE_FEATURES` +5 for S1)
  - `kernel/src/regex/{mod,engine,tests}.rs` (BR13-EX1 only)
  - `kernel/src/cmd/support/inputs.rs` (BR13-EX2 only)
  - `test/cases/l13/**` (S1 oracle cases and their recorded snapshots)
  - `test/parity/l13-s1.test.mjs`
  - `test/l13-limits.test.mjs`, `test/l13-coverage.test.mjs`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `LICENSE`
  - `.githooks/**`
  - `.github/workflows/**`
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `harness/**`, `host/**`, `kernel/src/fiber/**`
  - `kernel/src/regex/parser.rs`, `kernel/src/regex/compiler.rs`
  - `test/parity/exclusions.json` except the six `l13/s1-d*` rows declared below
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none besides the two exceptions below.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR13-EX1` — `kernel/src/regex/{mod,engine,tests}.rs` (spec L13 §3, effective before S1).
  Reason: a bounded sed replacement entry point on `CompiledRegex` that accepts first, exactly `k`, all
  or from `k` onward, charges the logical result length against the pattern-space cap and treats `\0`
  as the whole match (recorded by `l13/s1-23-s-replacement`), sharing the existing replacement loop.
  Impact: two new public items (`ReplaceMode`, `ReplaceFail`), one new method and one internal refactor
  of `replace_all`, which keeps its signature and behaviour for every existing caller.
  Rollback: revert with the S1 consumer.
- `BR13-EX2` — `kernel/src/cmd/support/inputs.rs` (spec L13 §3, effective before S1).
  Reason: opt-in seeding and reading of the aggregate input byte count, counting drained stdin in that
  mode, so `sed` keeps one command-wide count across `-f` scripts, stdin and operands (§5.7, S-L13-2).
  Impact: one private flag and three methods; the constructor and every existing caller are unchanged.
  Rollback: revert with the S1 consumer.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm worktree `tmp/l13-s1`, branch `feat/l13-s1`, scope boundaries and the two exceptions.
  - [ ] Record the S1 oracle cases with the black-box reference adapter.
- [ ] **Lot 1 — Bounded sed replacement (BR13-EX1) and aggregate inputs (BR13-EX2)**
  - [ ] `replace_sed` on `CompiledRegex` with the four selections, the length bound and `\0`.
  - [ ] `Inputs` aggregate seed/read, counting drained stdin.
- [ ] **Lot 2 — `sed` S1 command**
  - [ ] `sed_core`: program types, parser (addresses, ranges, `s`, `p d q Q { } x`, comments).
  - [ ] `sed_core`: cycle executor over memory.
  - [ ] `sed`: option layer, script assembly, frame I/O, diagnostics, limits, resumption.
  - [ ] Registry and `COVERAGE_FEATURES` (+5 flags).
- [ ] **Lot 3 — Tests**
  - [ ] Strict parity `test/parity/l13-s1.test.mjs` over the recorded S1 cases.
  - [ ] Direct divergence assertions for the six `S1` rows of §8.1.
  - [ ] Coverage and limit tests for the S1 identifiers and the §5.7 rows.
  - [ ] Native unit tests for the parser, ranges and the frame contract.
- [ ] **Lot 4 — Final validation**
  - [ ] Merge `origin/main` and pass `make size` under the existing caps.
  - [ ] `tmp/REPORT.md` with cases passing, size delta and open divergences.
