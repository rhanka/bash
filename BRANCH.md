# Test: L16a-2 slice S3 — recorded `diff` oracle cases 17–23 and 26

## Objective
Land slice S3 of lot L16a-2 (`spec/lots/L16a-2.md` §2, §6, §8): the remaining strict oracle cases
(17 Unicode, 18 CR/NUL, 19 read errors, 20 links and unavailable options) and Group D divergence
cases (21 BOM, 22 invalid UTF-8, 23 sigma boundary, 26 astral option) with canonical snapshots
recorded black-box from `just-bash@3.6.0`. No kernel source changes: S1–S3 are entry evidence only.

## Scope / Guardrails
- Scope limited to the S3 case/snapshot pairs (`17-*`..`23-*`, `26-*`) and this `BRANCH.md`.
- Commits via branch rules (`tmp/lane-clone`); no AI/agent attribution (hook + CI); <= 150 lines/commit.
- Zero Python. All new text in English.
- Clean room: no reference source read, no hand-written snapshot. Every snapshot comes from
  `node tools/parity-record.mjs --adapter <external 3.6.0 adapter>` and passes `--check` unchanged.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `test/cases/l16a2/**` (S3 case/snapshot pairs `17-*`..`23-*`, `26-*`)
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
- No exception is needed or declared: S3 writes only inside its two allowed paths.
- Snapshot rows stay byte-for-byte as recorded (§1.1); Group D rows record reference behaviour
  verbatim and carry their §8 `divergence` key on the case file.

## Case/pin map (spec §6, §8; `test/cases/l16a2`)

| # | Case | Observable pins / Divergence |
|---|---|---|
| 17 | `17-unicode` | `Ä/İ/ΟΣ/K/ẞ` vs `ä/i̇/ος/k/ß`, `AΣ` vs `aσ`, `-iu`/`-ic` context + unterminated tail (strict) |
| 18 | `18-cr-nul` | CRLF vs LF and `a\0b` vs `a\0c` in normal and unified; no binary shortcut (strict) |
| 19 | `19-read-errors` | `missing other`, `a dir`, `"" b`, `a missing extra`; first error only (strict) |
| 20 | `20-links-unavailable` | `ln -s target link && diff -s link target`, dangling link, `-r dir dir`, `-U0 a b` (strict) |
| 21 | `21-bom` | `ef bb bf 61 0a` vs `61 0a` and identical BOM pair (`V-L16a2-1`, Group D) |
| 22 | `22-invalid-utf8` | `ff 0a` vs `fe 0a` and identical `ff 0a` pair (`V-L16a2-1`, Group D) |
| 23 | `23-sigma-boundary` | `-i` on `AΣ\u200bB\n` vs `aσ\u200bb\n` and `ΟΣ\n` vs `ος\n` (`V-L16a2-2`, Group D) |
| 26 | `26-astral-option` | `diff -i😀x a b` and `diff -é a b` (`V-L16a2-3`, Group D) |

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline and constraints**
  - [x] Confirm worktree `tmp/l16a2-s3`, branch `feat/l16a2-s3`, baseline `533,288` B `gzip -9c` / `1,330,629` B raw.
  - [x] Declare S3 scope and allowed/forbidden paths in `BRANCH.md`.
- [x] **Lot 1 — Strict cases 17–20 case/snapshot pairs**
  - [x] Record `17-unicode`, `18-cr-nul`, `19-read-errors`, `20-links-unavailable` via black-box oracle.
- [x] **Lot 2 — Group D cases 21–23 and 26 case/snapshot pairs**
  - [x] Record `21-bom`, `22-invalid-utf8`, `23-sigma-boundary`, `26-astral-option` via oracle.
- [x] **Lot 3 — Final validation**
  - [x] `parity-record --check`: 24 `unchanged`; `loadCases`: 24 valid, 0 invalid.
  - [x] `origin/main` merged (`b2ef553b1e`, already up-to-date via S2); `make size` OK: core 0 B delta (`532,446` B gz via gate / `533,288` B `gzip -9c`, `1,330,629` B raw), R4 `3,511/3,599` (0 delta), R1 `42/49`, R3 `41/61`, R5 `0/6`, R6 `21/21`, R10 `266/266`.
  - [x] `tools/check-attribution.sh`, `check-no-python`, `check-no-deps` clean; bundle `tmp/lane.bundle` and `tmp/REPORT.md` written.

## Divergences
- `V-L16a2-1` (`21-bom`, `22-invalid-utf8`): byte preservation vs BOM strip / U+FFFD replacement.
- `V-L16a2-2` (`23-sigma-boundary`): shared `uniq` Final_Sigma ignorable set excludes U+200B.
- `V-L16a2-3` (`26-astral-option`): full UTF-8 scalar `'😀'` vs UTF-16 high surrogate.
