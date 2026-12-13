# Test: L16a-2 slice S1 — recorded `diff` oracle cases 01–08 and the case/flag map

## Objective
Land slice S1 of lot L16a-2 (`spec/lots/L16a-2.md` §2, §6): the eight entry oracle cases of `diff`
(01 information, 02 arity, 03 formats, 04 aliases, 05 brief and equal, 06 folding, 07 conflicts,
08 unknown flags) with their canonical snapshots recorded black-box from `just-bash@3.6.0`, plus the
committed case/flag map over the 13 registered spellings of §5.1. No kernel source changes: S1–S3 are
entry evidence, and only S6 registers the command and enables replay.

## Scope / Guardrails
- Scope limited to the S1 case/snapshot pairs and this `BRANCH.md`.
- Make-only workflow; branch work in worktree `tmp/l16a2-s1`.
- Commits via the branch rules; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Clean room: no reference source read, no hand-written snapshot. Every snapshot is the third identical
  canonical run of `node tools/parity-record.mjs --adapter <external 3.6.0 adapter>`; the adapter is run,
  never inspected, and `--check` re-records all eight as `unchanged`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `test/cases/l16a2/**` (S1 case/snapshot pairs only)
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `LICENSE`, `.githooks/**`, `.github/workflows/**`
  - `size-budget.json`, `tools/**` (including `tools/size-gate.mjs`)
  - `kernel/**` (S4–S6 own every production change), `host/**`, `wit/**`, `packages/**`
  - `harness/**`, `test/parity/**` (`l16a2.test.mjs` and its lot-local exclusions are S6)
  - `DIVERGENCES.md`, `test/parity/exclusions.json`
- **Conditional Paths (allowed only with explicit exception)**: none.
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching a conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- No exception is needed or declared: S1 writes only inside its two allowed paths.
- Snapshot rows stay byte-for-byte as recorded (§1.1); a contradictory recording would block the slice
  and be raised as a spec issue instead of edited.

## Case/flag map (spec §5.1, §6; `test/cases/l16a2`)

Thirteen registered spellings, all observable in S1. Each case also carries its spellings as `tags`, so
the parity report's `byTag` buckets resolve the map from the committed tree.

| # | Spelling | Case steps |
|---|---|---|
| 1 | `--normal` | 03/0 |
| 2 | `-u` | 03/1, 03/3 (`diff a -u b`), 07/0 (`-uc`), 07/2 (`-u -u`) |
| 3 | `--unified` | 04/0, 04/2 (`--unified=0`, ignored suffix) |
| 4 | `-c` | 03/2, 07/0 (`-uc`, first of the conflict cluster) |
| 5 | `--context` | 04/1, 04/3 (`--context=0`) |
| 6 | `-q` | 05/0, 06/3 (`-qsi` cluster) |
| 7 | `--brief` | 05/1 |
| 8 | `-s` | 05/2, 06/3 |
| 9 | `--report-identical-files` | 05/3 |
| 10 | `-i` | 06/0, 06/3 |
| 11 | `--ignore-case` | 06/1 (`=x` suffix), 06/2 |
| 12 | `--help` | 01/0, 01/2 (wins after `--` and beside an invalid word) |
| 13 | `--version` | 01/1, 01/3 (`=x` suffix) |

Delimiter and rejections pinned here as evidence, with their owning slice: `--` as an operand → S2
(case 09; 01/2 already pins help precedence across it). Rejected words: `--bad` (02/3), `-x` (08/0),
`--label=L` (08/1), `--not-a-flag` (08/2, ahead of `--version`), `--help=x` (08/3). Two distinct styles
conflict (07/0, 07/1) while `-u -u` is valid (07/2) and `--version` overrides the conflict (07/3).

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline and constraints**
  - [x] Confirm worktree `tmp/l16a2-s1`, branch `feat/l16a2-s1`, cwd `/` fixtures and scope boundaries.
  - [x] Record the eight S1 cases with the external 3.6.0 adapter; every snapshot `recorded` and stable.
- [x] **Lot 1 — Cases 01–08 case/snapshot pairs**
  - [x] 01 information, 02 arity, 03 formats, 04 aliases (four steps each), one pair per file.
  - [x] 05 brief and equal, 06 folding, 07 conflicts, 08 unknown flags.
  - [x] `fs: {}` on every case (no fixture change) and `cwd: "/"` (§6).
- [x] **Lot 2 — Case/flag map**
  - [x] Map all 13 spellings to their steps (table above) and to each case's `tags`.
- [x] **Lot 3 — Final validation**
  - [x] `parity-record --check`: eight `unchanged` (canonical and stable).
  - [x] Every file loads and validates through `loadCases`/`validateCase`: eight valid, zero invalid.
  - [x] `node tools/build.mjs` green here and on the base worktree, with identical artefacts.
  - [x] `make size` (`origin/main` already an ancestor, so no merge commit): gate OK, core gzip delta
    0 B (517,039 B before and after), raw 1,290,318 B both, R4 3,474 → 3,474, R6 21/21, R10 266/266.
  - [x] `tools/check-attribution.sh a013a026aa..HEAD`: 9 commits, no attribution.
  - [x] `tmp/REPORT.md` with the recorded cases, the size delta and the open items.

## Evidence against the spec pins (§6 rows 01–08, §5.1, §5.2)
- 01: help and version bytes equal the §5.1 blocks; 01/2 returns help at status 0 despite `--bad` and a
  preceding `--`; 01/3 accepts the `=x` suffix. All four steps status 0, empty stderr.
- 02: `diff` and `diff a` print `diff: missing operand\n` at status 2; `diff a b extra` compares the
  first two equal files (empty, status 0); `diff a b --bad` still scans options after the operands and
  fails with `diff: unrecognized option '--bad'\n` at status 1.
- 03: normal renders `2c2` then `10c10` with `---` between the body halves; unified gives two hunks
  (`@@ -1,5 +1,5 @@`, `@@ -7,4 +7,4 @@`) so seven equal lines split them; context gives `! ` mixed
  bodies with per-side spans `1,5` and `7,10`; 03/3 (`diff a -u b`) equals 03/1, the mixed scan.
- 04: `--unified`, `--context`, `--unified=0` and `--context=0` reproduce 03/1 and 03/2 exactly, so the
  ignored suffix keeps three lines of context.
- 05: `-q` on differing files prints `Files a and b differ\n` at status 1; `--brief a a` is silent at
  status 0; `-s` and `--report-identical-files` print `Files a and a are identical\n` at status 0.
- 06: the four case-only steps are equal (three silent at status 0, then `Files a and b are identical\n`
  for `-qsi`), so `-i` folds and `-q`+`-s` select the actual outcome.
- 07: both conflict forms return status 2 with the two-line diagnostic before arity; `-u -u` is a valid
  repeated style (unified diff, status 1); `-uc --version` prints the version at status 0.
- 08: `-ix` reports the first unknown letter (`x`); `--label=L` and `--help=x` echo the full word;
  `--not-a-flag --version` reports the unknown word instead of the version. All four status 1.

## Divergences
None. All eight S1 cases are strict: the recorded reference output is the lot contract, so no `Group D`
row, no `test/parity/exclusions.json` entry and no `DIVERGENCES.md` edit is involved.
