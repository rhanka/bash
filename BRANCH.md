# Feature: jq core — L15a-1 slice S1a (value model and scalar JSON decoding)

## Objective
Publish the first half of lot L15a-1 slice S1 (§4.1, §5.2) as `kernel/src/cmd/jq_core/`: the shared
value model, the decoder's reader/mode/caps and the scalar decoding (strings, numbers, literals,
escapes, surrogates), exercised by native tests only. Slice S1b stacks container decoding on top of
this branch; S1–S9 have test-only linkage and the shipped core must not grow.

## Scope / Guardrails
- Scope limited to `kernel/src/cmd/jq_core/**` plus its module declaration in `cmd/mod.rs`.
- Make-only workflow; branch work in worktree `tmp/l15a1-s1`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Release builds only, `nice -n 19`, `CARGO_BUILD_JOBS=4`; iterative decoding and drop, typed
  query limits, no `core::fmt`, no third-party decoder, no host JS.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/jq_core/**`
  - `kernel/src/cmd/mod.rs` (the `jq_core` module declaration only)
  - `test/cases/l15a1-s1/**` (Room 1 evidence)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/limits.rs`, `kernel/src/cmd/support/inputs.rs`, `kernel/src/fs.rs`
  - `kernel/src/cmd/jq.rs`, `test/l15a1*.test.mjs`, `test/parity/l15a1*.test.mjs` (S10)
- **Exception process**:
  - Declare exception ID `BR15a1-S1a-EXn` in `## Feedback Loop` before touching any
    conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exception raised: no conditional path was needed (limit indices stay local to `jq_core`).

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l15a1-s1`, branch `feat/l15a1-s1a` from `origin/main`, shared cargo target.
  - [x] Baseline `dist/js/kernel/kernel.core.wasm` raw and gzip-9 measured on `origin/main`, R4 3,593.
- [x] **Lot 1 — Value model, reader and caps**
  - [x] `jq_core::value`: budgeted text pool with interning (`TextId`, `Value`, `Values`).
  - [x] `jq_core::{Next, QueryFail, Caps, Meter}` bound to the `limits.rs` rows.
- [x] **Lot 2 — Scalar decoding**
  - [x] `jq_core::json`: diagnostics and UTF-16 position maps, parser cursor, escapes and isolated
    surrogates, string and number scalars, literals, single-root and stream modes, source transcoding.
- [x] **Lot 3 — Native proof**
  - [x] Direct tests: value model, text payloads, the seven scalar stream diagnostics recorded from
    the oracle in case `02-stream-errors`, typed limits and modes.
  - [x] Lot gate: `cargo test -p sentropic-bash-kernel --lib` (with and without `test-commands`),
    `node --test test/l1b-exec.test.mjs test/l2.test.mjs test/size-gate.test.mjs`; size delta 0 B raw
    and gzip-9.
- [x] **Lot N — Final validation**
  - [x] `node tools/build.mjs` from the final tree; bundle delivered to the conductor.
  - Slice S1b (`feat/l15a1-s1b`) adds container decoding and the recorded case replay.

Recorded-case replay is not on this branch: the three `.case.json`/`.snap.json` documents are JSON
objects holding arrays, so replaying them needs the container decoder of S1b. The scalar stream
diagnostics they pin are asserted byte for byte in `jq_core::tests::stream_diagnostics` instead.

## Slice S1b — container decoding (stacked on S1a)

`feat/l15a1-s1b` closes slice S1 at the seam the spec names: everything below is stacked on S1a and
adds the container half.

- **Added paths**: `test/cases/l15a1-s1/**` (cases 01–03 and their snapshots). The forbidden and
  conditional paths of S1a are unchanged; no exception was raised.
- **Value model**: `Value::Array`/`Value::Object`, the budgeted array and object pools, canonical
  index keys and the observation order of object keys (§4.1).
- **Meter**: one charge per decoded member (`maxQueryElements`, `maxArrayElements`) and one per open
  container (`maxQueryDepth`), reserved before the growth they cover.
- **Parser**: `Frame` stack, property names, array and object continuations; nesting never reaches
  the Rust stack.
- **Reader**: container roots through their balanced closer, with the mismatched-delimiter and
  unclosed-root diagnostics.
- **Proof**: the three recorded cases replayed step by step. The S1a note that they need containers
  no longer applies: the case and snapshot documents are decoded by this branch's own decoder.

## Plan / Todo (S1b)

- [x] **Lot 4 — Containers**: pools, meter charges, explicit stack, balanced roots.
- [x] **Lot 5 — Recorded evidence**: cases 01–03 replayed natively; value order and iterative nesting
  pinned directly.
- [x] Lot gate: `cargo test -p sentropic-bash-kernel --lib` (with and without `test-commands`),
  `node --test test/l1b-exec.test.mjs test/l2.test.mjs test/size-gate.test.mjs`, 0 B core delta.

## Slice S2 — JSON renderer, raw renderer and ordered key views (stacked on S1b)

`feat/l15a1-s2` closes slice S2 at the seam the spec names: the renderer, the raw renderer and the
ordered key views, still with test-only linkage (the core stays byte-identical to `main`).

- **Added paths**: `kernel/src/cmd/jq_core/{render,walk,emit,text}.rs` (the writer, the container walk,
  the byte primitives, one text payload), `test/cases/l15a1-s2/**` (cases 04–05b and their snapshots),
  `test/parity/l15a1-s2.test.mjs` (exception `BR15a1-S2-EX1`). `cmd/mod.rs` is unchanged: `jq_core` keeps
  the test-only declaration at the end of the file.
- **Writer** (§5.2): `Style` (`-c`, `--tab`, `-S`, `-r`, `-j`) and `Writer::poll` staging into `KChunks`,
  yielding `Next::Item` every `STAGE` bytes and resuming the same result; containers come from `walk` and
  the spelling from `emit` (`put`, `number`, `Indent`) and `text::Text`. Two-space or tab indent,
  multiline nonempty containers, inline `[]`/`{}`, shortest round-tripping numbers from `fmt_f64_js`
  with nonfinite as `null`, one result LF unless `-j`.
- **Escapes** (§5.2, §8 V-L15a1-1): quote, backslash, `\b\f\n\r\t` short forms, `\u00XX` for the other
  controls, DEL and valid Unicode literal, isolated surrogates as lowercase `\uXXXX` in JSON and as
  U+FFFD in raw output.
- **Ordered views** (§4.1): `Values::keys_view` keeps the observation order, `keys_sorted` gives the
  `-S` view by UTF-16 code units (`text_cmp`, binary insertion, no allocation).
- **Meter** (§7): `Meter::output` refuses staged output above the smaller of `maxOutputSize` and
  `maxStringLength`; work is charged per staged byte.
- **Proof**: cases 04–05b replayed natively, step by step, through the same decoder and writer; direct
  tests for the style matrix, the escape table, UTF-16 order, raw framing, 40 kB payload staging and
  the two typed output limits.

## Plan / Todo (S2)

- [x] **Lot 6 — Renderer**: `Style`, iterative `Writer`, escapes, raw output, result framing.
- [x] **Lot 7 — Ordered views**: `keys_sorted`/`keys_view`, `text_cmp` over WTF-8.
- [x] **Lot 8 — Recorded evidence**: cases 04, 05 and 05b recorded by running the oracle adapter and
  replayed natively.
- [x] Lot gate: `cargo test -p sentropic-bash-kernel --lib` (with and without `test-commands`),
  `node tools/build.mjs`, `node --test test/l1b-exec.test.mjs test/l2.test.mjs test/l2-limits.test.mjs
  test/size-gate.test.mjs test/l5-security.test.mjs`, 0 B core delta.

**Divergence note (V-L15a1-1).** The reference emits a lone surrogate literally inside quoted JSON and in
raw output. Recorded during case 05's first pass; the step is not kept in S2 evidence because case 46
owns it. The decided behavior (ASCII `\ud800` in JSON, U+FFFD in raw) is asserted directly in
`jq_core::tests::escapes_and_order`.

## Feedback Loop (S2)

- `BR15a1-S2-EX1` — conditional path `test/parity/l15a1-s2.test.mjs`. Reason: the slice's parity surface,
  named by spec §3 and mandated by the lane brief. Impact: one test file; it reports the S2 cases as not
  covered while `jq` is unregistered (S10) and replays them strictly once it is. Rollback: delete the
  file; the native replay in `jq_core::tests` is unaffected.

Review round r1 (carried from S1a and S1b): the excerpt cuts at ten UTF-16 units, `keys_in_order` ranks
each key once and sorts those ranks under the work meter, and the balanced scan charges depth.

Review round r1 (S2): `keys_sorted` collects the keys once and sorts them in place after `Meter::sort`
reserves `n log n`, so the `-S` view is metered instead of an unmetered binary insertion; the writer
charges `maxQueryDepth` before it opens an array or an object frame; a member key now drains one bounded
piece per poll through its own separator state, and `emit::put` checks the output cap on the length the
append would reach, so a refused append stages nothing.
