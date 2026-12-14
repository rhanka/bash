# BC-2b — reducer, areas, retention, closure, stub (report)

Delivered, as §5.2 steps 3 to 7: the areas and the sequence model with the cut of one area at the leaders
that never ran, the retention set `R` as one exported `funcref` table, the closure rule with its committed
pin list, the stub, and the `C[A]` runner of the exit gate (`proto/bc/tools/reduce.mjs`,
`reduce-core.mjs`). The section writer and the LEB encoders are shared with BC-2a (`wasm-write.mjs`), and
`wasm-body.mjs` now returns the structure tokens (`block`, `loop`, `if`, `else`, `end`) the sequences need.

**Exit gate (§7.2).** `node --test proto/bc/test/reduce.test.mjs proto/bc/test/instrument.test.mjs`: 14
cases on hand-built modules, 14 pass — exact cut bytes, kept functions outside the area, pin list, a map
taken from a run, the diagnostic twin, the retention construct byte for byte, the stub, and the bounds of
the closure rule. Then `C[A]` from the named build of stage A `Kn` (2,635,801 B raw, gzip-9 806,765 B,
3,047 functions): 50,383 leaders; corpus A = 56 cases × 4 slicings (fuel 1, 7, 4,096, unbounded) = 224
runs. The twin gives the 56 recorded results under the unbounded slicing. The union map holds 959
functions and 11,184 leaders; `A_old` holds 822 functions and 20,336 leaders, and 2,135 leaders are cut.
`C[A]` validates with the shipped `wasm-opt` arguments and the `wasm-tools` feature list, gives the
results of the twin under all 224 runs and the corpus expectation under the unbounded one: 0 failures.
Closure: 1 repetition, 0 pinned leaders, `valid`. Stub of `A_old`: validates, instantiates against the
imports of a real instance, 822 cuts. Areas of `Kn`: `A_old` 822, `A_cmd` 449, `A_eng` 253, `A_abi` 110,
none 1,413, `A_prog` and `A_new` 0 (no `sh2` yet); `R` = 2,225 functions.

**Sizes.** `C[A]` 958,386 B raw and 389,032 B gzip-9, from 1,114,216 B and 410,769 B before the optimizer:
36.4% raw and 48.2% gzip-9 of `K0`, 73.0% of the shipped loader core (533,287 B gzip-9). The retention
construct costs 4,352 B, 0.165% of `K0`, under the 1% control of §5.3, and depends on `R` alone. No
`kernel/` file changes: the shipped core is byte-identical by construction and R4 keeps 3,511 panic sites,
delta 0. The pinned list (`pins.json`) is empty: no case failed, so no leader was pinned.

**Points.** PT1 holds, measured here on a built core: the instrumented twin loads through the internal
kernel option and runs corpus A (BC-2a deferred this). PT2 holds on the real core, Node 22.22.1 accepting
the second memory and the explicit `memidx` store. PT4 holds for reduced and stubbed modules. PT5 holds:
no `kernel/` file changes. PT16 holds by construction: every function of `R` sits in the element segment of
the exported table `bc_retain`. PT7 is not used by this lot (it needs a twin optimized with names kept,
for a chain comparison).

**Deviations.** (1) `A_x` is not in the `AREA` table: it needs the call graph of a command, and §5.2 gives
it to the chain build (BC-8b). (2) The coverage identifiers are `i32.const` immediates, which are signed:
BC-2a encoded them as ULEB, so every identifier of 64 or more became a negative address and the first real
run trapped in `Budget::root`. `wasm-write.mjs` gained `s()`, both tools use it, and one case of
`instrument.test.mjs` pins it. (3) `relative` returns the empty path for a name outside the crate (521
functions), so a fixed-offset slice cannot match an area by accident. (4) The lot changes 684 lines by
the counting rule of 7.1 (665 added, 19 modified; 738 by `git --numstat`) against a cap of 600: the 84-line
overrun is recorded as an authoring-cost reading, and the lot fits at 547 once the `C[A]` runner
(`reduce-core.mjs`, 137 lines) moves to another lot. (5) The
instrumented twin carries a second memory, which the shipped `--mvp-features` list excludes: it is never
optimized nor measured, and `C[A]` and the stub come from the untouched named core.
