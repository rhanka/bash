# BC-2a — instrumenter and map reader (report)

Delivered, as §5.2 steps 1 and 2: the instruction scan that fixes the leaders of a body
(`proto/bc/tools/wasm-body.mjs`), the instrumenter with its coverage, counting and both modes
(`instrument.mjs`), and the map reader keyed by function name and leader ordinal, with the union of runs
and `W` (`coverage.mjs`). The tools reuse the read-only section and name parser of the size gate.

**Exit gate (§7.2).** `node --test proto/bc/test/instrument.test.mjs`, six cases on hand-built modules: the
instrumented module validates in the three modes, gives the results of the original on every input, and the
counts are exact against a hand derivation. `sumTo` charges 4, 7, 10, 13 and 16 for n = 0..4 (the block end
is the one leader no path reaches); `fill(255)`, `fill(511)`, `fill(512)` charge 1, 2 and 3; `copy(300)`
charges 3 and `copy(1024)` 9; `pick` charges 5 per arm. The instrumented module imports nothing, moves no
function index, keeps memory 0 byte-identical and appends one export per mode.

**Sizes.** No `kernel/` file changes, so the shipped core is byte-identical by construction and is not
rebuilt: `dist/js/kernel/kernel.core.wasm` keeps the gzip-9 size of the base (BC-0 recorded 533,287 B for
the loader core), and R4 counts 3,511 panic sites on both sides, delta 0. A local pilot on a foreign named
build (2,664,358 B, SHA-256 `82b34f7b…`, tag L) instruments in 0.2 s: 51,299 leaders, still valid, 3,097
functions and 6 imports unchanged, raw +496,842 B and gzip-9 +163,862 B. That cost is diagnostic only.

**Points.** PT1 holds by construction: the module keeps its import section, function indices and export
surface, so it loads through the same path as the original (`hooks.kernel.module`,
`host/core/holder.js:33`); a facade run needs a built core and belongs to BC-2b. PT2 holds: Node 22.22.1
accepts a second memory and the explicit `memidx` store encoding, measured on every fixture. PT5 holds:
no `kernel/` file is touched. PT16 is not used here.

**Deviations.** A leader is the first instruction of the construct's body: after the `block`, `loop` or `if`
blocktype, the first instruction of the `else` arm, and the instruction after every `end` that closes a
construct inside the body. Bulk lengths are operands, so counting mode reads one through a scratch i32
global before the instruction charges `len / 256`. The branch file appends this lot's scope to the
inherited BC-0 record rather than replacing it: a rewrite would have cost 146 changed lines, the append 35.
