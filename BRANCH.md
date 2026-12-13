# Test: L16a-2 slice S2 — recorded `diff` oracle cases 09–16 for operands and format edges

## Objective
Land slice S2 of lot L16a-2 (`spec/lots/L16a-2.md` §2, §6): the eight operand and format-edge oracle
cases of `diff` (09 delimiter, 10 stdin, 11 normal coordinates, 12 alignment, 13 newline markers,
14 context pure edits, 15 context windows, 16 quoting) with canonical snapshots recorded black-box
from `just-bash@3.6.0`. No kernel source changes: S1–S3 are entry evidence only.

## Scope / Guardrails
- Scope limited to the S2 case/snapshot pairs (`09-*` through `16-*`) and this `BRANCH.md`.
- Make-only workflow; branch work in worktree `tmp/l16a2-s2` (committed via `tmp/lane-clone`).
- Commits via branch rules; no AI/agent attribution (hook + CI); <= 150 changed lines per commit.
- Zero Python. All new text in English.
- Clean room: no reference source read, no hand-written snapshot. Every snapshot comes from
  `node tools/parity-record.mjs --adapter <external 3.6.0 adapter>` and passes `--check` unchanged.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `test/cases/l16a2/**` (S2 case/snapshot pairs `09-*`..`16-*`)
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
- No exception is needed or declared: S2 writes only inside its two allowed paths.
- Snapshot rows stay byte-for-byte as recorded (§1.1); a contradictory recording would block the slice
  and be raised as a spec issue instead of edited.

## Case/pin map (spec §6 rows 09–16, §5.1, §5.2; `test/cases/l16a2`)

| # | Case | Observable pins |
|---|---|---|
| 09 | `09-delimiter` | Literal `-u`/`--version`/`--` operands after `--`; `--unified 0 a b` uses `0` as operand |
| 10 | `10-stdin` | `a -`, `-u - a`, `-s -- - -` (shared stdin), `dash/- -` (literal file named `-`) |
| 11 | `11-normal-coordinates` | Zero anchor (`0a1,2`, `1,2d0`), singleton & multi-line ranges, `---` body separator |
| 12 | `12-alignment` | `0,0`->`1,0`, `0,1`->`1,0`, `0`->`1,0,0` tie/repeated-line behaviour, no forced suffix |
| 13 | `13-newline-markers` | `a` vs `a\n` in normal/unified/context, plus `a` vs `b`; `\ No newline at end of file` |
| 14 | `14-context-pure-edits` | Pure insertion/deletion context spans, omitted empty body, `*** 0 ****`/`--- 0 ----`, unified `0,0` |
| 15 | `15-context-windows` | Gap 6 merges (lines 1 & 8), gap 7 splits (lines 1 & 9), boundary clipping in `-u` and `-c` |
| 16 | `16-quoting` | Unified/context quoting (space, quote, tab, LF, Unicode space), bare `\`, unquoted `-q` |

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline and constraints**
  - [x] Confirm worktree `tmp/l16a2-s2`, branch `feat/l16a2-s2`, baseline build `517,039` B gzip / `1,290,318` B raw.
  - [x] Declare S2 scope and allowed/forbidden paths in `BRANCH.md`.
- [x] **Lot 1 — Cases 09–12 case/snapshot pairs**
  - [x] Record `09-delimiter`, `10-stdin`, `11-normal-coordinates`, `12-alignment` via black-box oracle.
- [x] **Lot 2 — Cases 13–16 case/snapshot pairs**
  - [x] Record `13-newline-markers`, `14-context-pure-edits`, `15-context-windows`, `16-quoting` via oracle.
- [x] **Lot 3 — Final validation**
  - [x] `parity-record --check`: 16 `unchanged`; `loadCases`: 16 valid, 0 invalid.
  - [x] `origin/main` merged (`ba45a32949`); `make size` OK: core 0 B delta (`532,446` B gz via gate / `533,288` B `gzip -9c`, `1,330,629` B raw), R4 `3,511/3,599` (0 delta), R6 `21/21`, R10 `266/266`.
  - [x] `tools/check-attribution.sh`, `check-no-python`, `check-no-deps` clean; bundle `tmp/lane.bundle` and `tmp/REPORT.md` written.

## Divergences
None. All eight S2 cases (09–16) are strict: the recorded reference output is the lot contract.
