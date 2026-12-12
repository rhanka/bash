# Feat: L6b-1 S3 — alias, unalias and exec-time expansion

## Objective
Slice S3 of lot L6b-1 (`spec/lots/L6b-1.md` §3, §4.4, §4.7, §5.4): implement the
`alias`/`unalias` fiber builtins over `BASH_ALIAS_*` env storage, plus exec-time
alias expansion, with just-bash 3.6.0 parity except rows V43-V45 (§9).

## Scope / Guardrails
- Scope limited to the Allowed Paths below; kernel-only, frozen WIT, zero JS bytes.
- Make-only workflow; branch work in worktree `tmp/l6b1-s3-alias`.
- Commits via the lane clone (worktree index is read-only); no AI/agent attribution.
- Zero Python. All new text in English.
- Room 1 prerequisite delegated by the conductor brief: record S3 cases
  (Cases 24-31, 52, 53-alias-half) against just-bash 3.6.0 with the black-box
  oracle adapter, register V43-V45, in their own commits before code.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/alias.rs` (new)
  - `kernel/src/fiber/alias_tests.rs` (new)
  - `kernel/src/fiber/program.rs` (visibility widening for `parse_and_enter` only; the
    §4.4 `ProgKind::Alias` variant was replaced by `Frame::AliasPop` in vm.rs to avoid a
    new `drop_in_place<ProgKind>` instantiation breaching R10 — see REPORT.md)
  - `kernel/src/fiber/xform.rs` (the §4.7 `quote_shell_word` helper only, shared with S6)
  - `kernel/src/fiber/vm.rs` (dispatch arms, `mod` lines, `Vm.alias_active` + `ShellState`
    field per §3.2 rule 4, and the §4.4 expansion hook in simple-command dispatch)
  - `kernel/src/fiber.rs` (one `mod alias;` line next to `mod test_builtin;`)
  - `kernel/src/fiber/builtins.rs` (ids 38-39 `EXT -> POST` flag change, §4.1/§3.2 rule 3)
  - `test/parity/l6b1-s3.test.mjs` (new), `test/l6b1-s3-security.test.mjs` (new)
  - `test/parity/exclusions.json` (V43-V45 divergence kinds; removal of own
    `pending-l6b1-s3` entries only)
  - `DIVERGENCES.md` (rows V43-V45 only, Room 1 prerequisite)
  - `test/cases/l6b1/*.case.json` + `*.snap.json` (S3 cases 24-31, 52, 53-alias-half only)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `size-budget.json`, `tools/**`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `host/**`, `wit/**`, `harness/**`
  - `kernel/src/cmd/**`, `kernel/src/limits.rs`, `kernel/build.rs`, `kernel/src/mem/**`
  - `kernel/src/fiber/syntax/**`, `kernel/src/fs.rs`, `kernel/src/shell.rs`, `kernel/src/glue/**`
  - `test/cases/**` outside the S3 l6b1 cases above; other slices' pending entries
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - none planned; any need stops the slice for a `BR06b1-EXn` exception (§3.1)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Room 1 oracle cases + V43-V45 registration** (own commits)
  - [x] Cases 24-31 + 52 + 53-alias-half; snapshots via oracle adapter only
- [x] **Lot 1 — Measure first** (§3): helper delta +0 raw / +0 gzip (dead-stripped unused)
- [x] **Lot 2 — alias/unalias builtins + expansion** (§5.4, §4.4), 19 unit tests
- [x] **Lot 3 — Parity + security tests**, narrow runs, size gate (caps pass; no-growth delta reported)
- [x] **Lot N — Final validation**: origin/main unchanged (merge no-op), `make size`, `tmp/REPORT.md`

## Size measurement (§3 measure-first, §8)
- Base (main `1b6d32f3a2`): core Wasm raw 987484 B, gzip-9 399401 B.
- §4.7 helper-only delta (unused `quote_shell_word` added, dead-stripped at link):
  raw +0 B, gzip +0 B (987484 / 399401). The helper ships inside the S3 cap
  (+4000 B raw / +1400 B gzip, §3) once expansion calls it.
- Exit measurement (gate judges, node zlib gzip-9): base raw 987484 / gz 399392;
  PR raw 1002829 / gz 405328. Delta raw +15345 B, gz +5936 B (spec §3 S3 budget
  +4000/+1400 exceeded; existing caps pass — see REPORT.md). R10 fixed in code
  (266/266); R4 3495/3599.

## Fix lot (review-131-r1, fix-forward on HEAD)
- B1: keep `Frame::AliasPop` in `keep_undo` / `unwind_scope_exit_to` (and pop it in
  `unwind_scopes`); audit the other frame-pop loops; return/break/continue tests.
- B2: stop truncating argument-expansion coverage hits on alias expansion (single-shape
  suppression of the spliced command's duplicate hits; non-single replay of saved hits).
- B3: emit `cmd:flag:unalias:-a` and restore first-word `-a` commands to Case 26 (see EX2).
- B4/minors: outline pass and shared helpers in `alias.rs`/`xform.rs`; `alias_value`
  budget failures propagate; alias parse errors use the `syntax error` label.
- Allowed for this fix lot, in addition to the paths above: `kernel/build.rs` and
  `kernel/src/cmd/mod.rs` under `BR06b1-EX2` only; new oracle cases under
  `test/cases/l6b1/` and direct tests in `test/parity/l6b1-s3.test.mjs`.
- Done (see `tmp/REPORT-fix.md` in the worktree): B1 `ab7740c1f`, B3 `8367d104b`,
  B2 `6d65486a8` + cases, minors/size `53d3d2ef1`, R10 storage `b4576e13e`.
  Exit measurement (gate judges, base `1b6d32f3a2`): raw 1006382 / gz 406677 vs
  base 987484 / 399392 (delta +17898 / +7285; pre-fix PR was +15345 / +5936).
  All caps and rules r1-r10 pass (R4 3501/3599, R10 266/266); only the no-growth
  rows fail, which need a conductor raise (B4 escalation, unchanged).

## Fix lot r2 (review-131-r2, fix-forward on HEAD)
- B2: preserve argument-expansion coverage hits for assignment-builtin and
  trailing-blank splices (drop only the consumed word's own hits) and record
  spliced-value hits before outer argument hits at `AliasPop` time.
- B3: a malformed alias value terminates like the oracle (fatal at top level,
  contained in subshell/function/compound-body/eval/source contexts); lexer
  failures fall back to executing the unexpanded word.
- B4: enforce `maxSourceDepth` before the classification parse of the value.
- B6: assert `limitName` in the three V45 direct tests.
- Exit measurement (`make size`, base judges at main `1bf5e963db`): PR core
  1121994 raw / 453237 gz (gate judges) vs base CI build 443453 gz (delta
  +9784 gz for the whole S3 slice vs main; the r2 fixes alone were +5857 raw /
  +2224 gz on the pre-merge tree). Every cap and rules r1-r10 pass (R4
  3516/3599, R10 265/266); only the three no-growth base rows fail, covered by
  the owner cap amendment (measured +10%), not edited here. Merge conflicts
  resolved by renumbering the alias rows V31-V33 to V43-V45 (main reused
  V31-V41 for the L6a deferrals) and regenerating `COVERAGE_BY_NAME` at 262.
- B1 (slice cap) is amended by the owner decision of 11/12 (caps = measured
  +10%); B5 scope approval for EX1/EX2 remains the conductor's to record.
- Allowed for this fix lot, in addition to the paths above:
  `kernel/src/fiber.rs` and `kernel/src/fiber/scope.rs` under `BR06b1-EX3`;
  new oracle cases under `test/cases/l6b1/`.

## Fix lot r3 (review-131-r3, fix-forward on HEAD, origin/main merged first)
- B2: multi-statement alias values keep the ordered reference coverage
  sequence: outer argument hits rotate to the last entered statement's
  argument point at `AliasPop` (eval-shaped prefix replay unchanged); new
  coverage-enabled oracle case `alias-expand-coverage-multi`.
- B3: `alias_syntax_abort` selects one containment target (body, program,
  subshell, function) and unwinds to it consistently, restoring crossed
  substitution/subshell shell state inline; new oracle case
  `alias-syntax-error-nested`.
- B3b: malformed-alias coverage is captured by the new coverage-enabled
  oracle case `alias-syntax-error-coverage` (fatal top level, contained
  subshell, nested substitution); the kernel reproduces it with no
  divergence row.
- B7: `consume_coverage` drains through `shift_coverage_indices` (vm.rs),
  which finalizes a completed alias reorder before publication and shifts
  suspended `Simple.cov_mark`/`alias_cov_bounds`; native drain-boundary
  regression test in `alias_tests.rs`.
- B5: no new paths beyond `BR06b1-EX4` below; EX1-EX3 approval remains the
  conductor's to record (pending, see Feedback Loop entries).
- Spec amendments (review note): §3.2 rule 8, §4.4 items 3-4, §5.4.2 and
  §9.1 now record the trailing-blank and first-word `unalias -a` semantics.
- Alias divergence rows renumbered V43-V45 at the origin/main merge (main
  took V42 for the empty-operand rejection).
- Exit measurement (`make size`, base judges at main `6ba5a3ab4f`): PR core
  1287979 raw / 516591 gz (gate) vs base CI build 505989 gz; r3 fixes alone
  +1062 raw / +628 gz (system gzip) over the post-merge tree. Every cap and
  rules r1-r10 pass (R4 3520/3599, R6 21/21 after outlining the replay, R10
  265/266); only the three no-growth base rows fail, covered by the owner
  cap amendment (B1 waived), not edited here.

## Fix lot r4 (review-131-r4, fix-forward on HEAD)
- B2: the alias coverage target is the last statement's final simple (pipeline
  last stage included), whatever precedes it (pipelines, brace groups, calls);
  new coverage-enabled oracle cases `alias-expand-coverage-pipeline`,
  `-pipemid`, `-pipeone`, `-compound`, `-compound-tail`, `-compound-mix`.
- B8: per-expansion `AliasCovRec` records in vm.rs bind suppression and
  dispatch marking to the spliced program and target simple word, so nested
  function, substitution and alias execution cannot consume another
  expansion's state; alias chains propagate the nested dispatch endpoint to
  chained ancestors. New cases `-funcnest`, `-funcmid`, `-nestalias`,
  `-nestsubst`, `-functarget`.
- B7: `coverage_hits` publishes only up to `coverage_barrier` (pending reorder
  segments and suspended alias-candidate simples), and every drain finalizes
  all completed reorders innermost-first before shifting indices; native
  actual-execution drain test across the 4096-hit cap in `alias_tests.rs`.
- No new paths: fiber.rs stays under BR06b1-EX3, vm.rs/scope.rs under EX4.
- Exit measurement recorded in tmp/REPORT-fix-r4.md after the size gate.

## Fix lot r5 (review-131-r5, fix-forward on HEAD)
- B8: chain dispatch propagation in `alias_mark_dispatch` (vm.rs) stops at the
  first non-chained ancestor, so a mixed single/multi-statement chain rotates
  at its final argument-bearing command instead of an intermediate dispatch;
  the multi-statement replay (`alias_multi_cov`, alias.rs) re-emits the outer
  `SimpleCommand` hit only when it actually dropped one (an enclosing
  single-shape expansion may already have suppressed it). New strict oracle
  case `alias-expand-coverage-mixchain`.
- B7: completed coverage rotations finalize on every fatal path, not only at
  drains: `alias_cov_finish` applies a completed rotation on the fatal-unwind
  `AliasPop` arm (scope.rs) as well, and `finish` (fiber.rs, EX3) finalizes all
  completed reorders before an early finish discards the VM. New strict oracle
  case `alias-expand-coverage-fatal` (output limit inside the alias target);
  native drain-schedule tests in `alias_tests.rs` compare undrained, drained
  and `consume_coverage(0)` schedules for identical coverage, exit 126 and
  limit name, and assert drains and drain-finalization actually occur before
  completion.
- B2 (mixed-chain coverage ordering) closes with the mixchain case; B3/B3b
  remain closed with no new divergence row. Compound-tail argument handling
  stays an open note (see tmp/REPORT-fix-r5.md): the oracle runs appended
  words as a following command after a compound last statement, while the
  kernel takes the syntax-containment path; no case is kept for that shape.
- No new paths: fiber.rs stays under BR06b1-EX3; vm.rs/scope.rs/alias.rs as
  before (EX4/allowed).
- Alias divergence rows renumbered V43-V45 to V48-V50 at the origin/main merge
  (main took V43-V47 for history/test); case fields, exclusions and direct
  test titles follow.
- Exit measurement recorded in tmp/REPORT-fix-r5.md after the size gate.

## Feedback Loop entries
- `BR06b1-EX4` (conductor/owner: `acknowledge` requested via REPORT-fix-r3.md; approval
  pending, review-131-r3 B5): the unit `Frame::AliasPop` variant in
  `kernel/src/fiber/vm.rs` (kept in `keep_undo` and both unwind lists) records the
  §3.2 rule 8 deviation now amended in the spec, and `shift_coverage_indices` in
  vm.rs (called from `consume_coverage` in `kernel/src/fiber.rs`, EX3) finalizes
  completed alias reorders and shifts suspended simple coverage indices on drain.
  Reason: the specified `ProgKind::Alias` breached R10 at the first slice, and
  drains during a suspended alias argument otherwise invalidate pending indices.
  Impact: one unit variant, two unwind-list entries, one drain helper. Rollback:
  restore `ProgKind::Alias` handling and remove the variant, lists and helper.
- `BR06b1-EX3` (conductor/owner: `acknowledge` requested via REPORT-fix-r2.md):
  `kernel/src/fiber.rs` gains `Fail::SyntaxFatal` (fatal alias-expansion syntax
  error: exit 2, stdout cleared, `bash: syntax error: Parse error at L:C: msg`)
  plus an index adjustment in `consume_coverage` for the B2 reorder stack;
  `kernel/src/fiber/scope.rs` drops the B2 reorder record on the fatal-unwind
  `AliasPop` arm. Reason: review-131-r2 B2/B3 — no existing `Fail` variant
  renders the oracle diagnostic or propagates through substitutions, and the
  reorder indices must follow coverage drains. Impact: one variant, one
  `end_fail` arm, one `is_limit` arm, index arithmetic in `consume_coverage`.
  Rollback: remove the variant and arms, the drain adjustment, the scope drop,
  and revert B2/B3 code to the recoverable truncation behaviour.
- `BR06b1-EX2` (conductor/owner: `acknowledge` requested via REPORT-fix.md): add the
  single coverage feature `cmd:flag:unalias:-a` in `kernel/build.rs` (`BASE_FEATURES`, one
  entry) and bump the feature-count assert in `kernel/src/cmd/mod.rs` tests (225 to 226).
  Reason: review B3 — the oracle emits `cmd:flag:unalias:-a` for every `unalias` operand
  exactly `-a`; a fiber builtin cannot emit it without a registered feature id, and neither
  file is otherwise touched (no command spec, no dispatch change). Impact: one feature
  string and one hit site in `exec_unalias`. Rollback: remove the feature entry, the assert
  bump and the hit site, and re-cut the `-a` commands from Case 26.
- `BR06b1-EX1` (conductor/owner: `acknowledge` requested via REPORT.md): `fill_array`
  in `kernel/src/fiber/vm.rs` emits `bash:expansion:word_glob` per element only on the
  plain-assignment path (`words.is_some()`), not for declare-family operands. Reason:
  Case 28 array-grouping parity — the reference emits no per-element hit for
  `declare arr=(x y)` (probe7), while plain `arr=(x y)` keeps both hits. Impact: one
  gated hit line in vm.rs; rollback is reverting the gate to unconditional.
