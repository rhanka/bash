# BC-2r — retention control KR, spike CI, eligible A corpus (report)

Delivered on `spike/sz-bc2r` after merging `origin/main` (conflict confined to `BRANCH.md`, kept whole): the paired control `proto/bc/tools/retention-control.mjs`, the spike-only workflow `.github/workflows/sz-bc.yml` under EX2 (spike branches and pull requests into `spike/sz-bc` only, never `main`), the pin `proto/bc/corpus/eligible-a.json`, and `thresholds.json` version 2 (KR and the revision 8 checkpoints; verdict rows unchanged; KD and KP retired).

| File | Raw B | Gzip-9 B | SHA-256 |
|---|---:|---:|---|
| `K0` default | 1,404,978 | 562,367 | `6c3cfcdc0425e9e4202ed0fd3f22e55ba4e5fb03f4814cbf238b29b66d1a3a23` |
| `K0u` uncut, no retention | 1,404,905 | 562,327 | `6adc0d2331072f4b0e9dc09ef39f8df667655689d8d932dc7bf17f0e4299b746` |
| `K0r` uncut, retention | 1,413,225 | 568,708 | `9b6de1c0872fdfaa678385294021961d34a4af53b49e2cceb455fefb5ef62f65` |

**KR reading (local, L).** Both files come from one named input (2,729,277 raw, gzip-9 840,088, `e4891d97…`), stripped and optimized with the pinned Binaryen arguments; `R` holds 2,299 entries. `abs(gzip(K0r) − gzip(K0u))` is **6,381 B** against an allowance of **5,623.67 B** (1 percent of `gzip(K0)`): KR does not hold locally, so both tracks stop here until the control is repaired (§7.3). The CI reading is pending: the lane pushes nothing, and the workflow reads KR on the spike branch once the conductor pushes it.

**Checks.** Retained identities hold on the names-kept twin (PT7, PT16): the element segment of `bc_retain` names exactly `R`, with multiplicities, after optimization. All 40 eligible hand A cases (30 `ok`, 10 `err`; the 16 stage A `unsupported` cases excluded and pinned out) pass on `K0`, `K0u` and `K0r` (120 runs, 0 failures). Default identity holds: the default core hash is `6c3cfcdc…` before and after this lot (GNU gzip-9 563,237 B both times, delta 0), R4 stays 3,590 (delta 0), and no `kernel/` file changes (PT5, PT4 by validation of both files).

**Deviations.** The shared cargo target was read-only in the lane sandbox (EROFS on the build lock), so this lane used a transient target inside the clone, removed with the clone; no other lane target was touched. Authored lines: 289 of the 300 cap by non-merge commits, merge resolution excluded (the kept `BRANCH.md` authors no new line).
