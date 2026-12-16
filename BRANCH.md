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

## Slice S3a — query grammar and keyless selectors (stacked on S2)

`feat/l15a1-s3a` opens slice S3 at its seam: the query lexer and parser, and the evaluation of the
selectors that carry no key of their own (atom, dot field, iterate, recurse), with test-only linkage
(the shipped core stays byte-identical to `main`).

- **Added paths**: `kernel/src/cmd/jq_core/{query,eval}.rs`, `test/cases/l15a1-s3/**` (cases 06, 07 and
  10 with their snapshots). `cmd/mod.rs` is unchanged: `jq_core` keeps the test-only declaration at the end.
- **Grammar** (§5.3): one byte cursor with UTF-16 positions, `#` comments, adjacency (`.name` is a field,
  `. name` is a call), digits with leading zeroes or a malformed exponent tail, strings with escapes, and the
  diagnostics `Unexpected token KIND at position P`, `Expected '<closer>' at position P, got KIND` and
  `Unexpected character '<unit>' at position P`. One flat arena, one lookahead token, one frame stack.
- **Evaluation** (§5.4): one continuation stack; a selector spawns its base stream and folds it in its own
  frame, so no filter or value depth reaches the Rust stack. Field on numbers and arrays fails as
  `Cannot index …`, `.[]` walks arrays in order and objects by key order, `..` is preorder with index keys
  ascending first. `Meter` gains `tokens`, `iterations` and `parse_depth`.
- **Deferred to S3b**: the key of a bracket (`.["a"]`, `.[0]`, `.[-2:]`) and every expression-valued index,
  field and slice, with the streams and chains they need; cases 08, 09 and the parity surface land there.
- **Proof**: cases 06, 07, 10 replayed natively through the same decoder, parser and evaluator (bytes,
  `jq: parse error: …`, status 5); direct tests for fields, traversal, 20k groups and three query limits.

## Plan / Todo (S3a)

- [x] **Lot 1 — Grammar**: `Tok`/`Token`/`Lexer`, UTF-16 positions, comments, escapes, diagnostics.
- [x] **Lot 2 — Arena and parser**: `Node`/`Program`, frame stack, groups, `.name` and `."name"`, `[]`,
  `maxQueryTokens`/`maxQueryDepth`.
- [x] **Lot 3 — Keyless execution**: atom, field, iterate and recurse, `Cannot index`, `maxJqIterations`.
- [x] Lot gate: `cargo test -p sentropic-bash-kernel --lib` (with and without `test-commands`),
  `node tools/build.mjs`, `node --test test/l1b-exec.test.mjs test/l2.test.mjs test/size-gate.test.mjs`,
  0 B core delta.

## Feedback Loop (S3a)

- No exception raised: the branch touches no conditional path.

Review round r1 (S3a): an escape copies its whole scalar and a sign is a token of its own, joining only the
digits that follow (`-.5`, `.[-.5]`, `(-.5)`, `-.`, `-true`, `--1` all match the reference). Round r2: the
pending sign count is frame-scoped, so a bracket, group or builder opened after a sign never wraps its closer,
colon or comma, and a string operand is refused as `string ("x") cannot be negated` (case 11; brackets in S3b).

## Slice S3b — the bracket key and the dynamic selectors (stacked on S3a)

`feat/l15a1-s3b` closes slice S3: the bracket also takes a key, an index, a field name and the bounds
of a slice may be expressions, and the generator streams they need land with them. Still test-only
linkage; the shipped core is byte-identical to `main`.

- **Added paths**: `test/cases/l15a1-s3/**` (cases 08 and 09 with their snapshots),
  `test/parity/l15a1-s3.test.mjs` (exception `BR15a1-S3b-EX1`). The grammar and the evaluator stay in
  `kernel/src/cmd/jq_core/{query,eval}.rs`, which this branch completes.
- **Grammar** (§5.3): `[key]`, `[]` and `[start:end]`, an omitted bound as a literal (0 for a start, an
  unbounded stop), a bracket that admits a whole expression, and the comma chain of a level folded into
  one arena node (`:[(0,1):(2,3)]`).
- **Evaluation** (§5.4): the key of an index, the start bound and the stop bound are streams of their
  own. A selector spawns them, folds their cross product with the base values in its frame, so no filter
  or value depth reaches the Rust stack. A bound reads as a number (null and false 0, true 1, a numeric
  string its value), a slice floors its start, ceils its stop and counts UTF-16 units on text (WTF-8 on a
  split pair), an index truncates towards zero and reads negatives from the end.
- **Proof**: cases 08 and 09 replayed natively with cases 06, 07, 10 and 11; direct tests for the
  index matrix, the inverted and astral slices; the parity file gates every S3 snapshot.

## Plan / Todo (S3b)

- [x] **Lot 5 — Index, slice and comma**: `Node::{Index,Slice,Comma}`, the key and bound frames,
  `close_index`, omitted bounds, the comma chain.
- [x] **Lot 6 — Dynamic execution**: the key and bound streams, their cross product, `bound`, `span`,
  the text unit slice and `Cannot slice`.
- [x] **Lot 7 — Recorded evidence**: cases 08 and 09 recorded by running the oracle adapter and
  replayed natively; `test/parity/l15a1-s3.test.mjs` gates every S3 snapshot.
- [x] Lot gate: `cargo test -p sentropic-bash-kernel --lib` (with and without `test-commands`),
  `node tools/build.mjs`, `node --test test/l1b-exec.test.mjs test/l2.test.mjs test/size-gate.test.mjs`,
  0 B core delta.

## Feedback Loop (S3b)

- `BR15a1-S3b-EX1` — conditional path `test/parity/l15a1-s3.test.mjs`. Reason: the slice's parity
  surface, named by spec §3 and mandated by the lane brief. Impact: one test file; it reports the S3
  cases as not covered while `jq` is unregistered (S10) and replays them strictly once it is. Rollback:
  delete the file; the native replay in `jq_core::tests` is unaffected.

Review round r1 (S3b): `unit_of` returned the whole scalar for index 0 of an astral pair, so a bound that
cut at the lead half wrote an out-of-range byte; the lead half is now `0xD800 + ((cp - 0x10000) >> 10)` and
`.[0:1]`, `.[:1]`, `.[1:2]`, `.[0:2]` and `.[2:4]` are asserted natively in the §8 V-L15a1-1 spelling — the
reference writes the lone unit out as it stands, so its snapshot cannot be replayed by a renderer that
escapes it, and case 46 owns the surrogate evidence.

Review round r2 (S3b): the sign count a level read waits in the frame that level opens, so `-.[0]`
negates the value the index reaches (-9), `-.a[-1]` the element, `-.a[0].b` the field past the index,
while `-.a[0:1]` and `-.[1:]` negate the slice itself (`null`) and `-.a[0:1][0]` still reads -5; case 08
records the seven; the string refusal and the group case are in S3a (case 11).

## Slice S4 — pipe, comma precedence and the value builders (stacked on S3b)

`feat/l15a1-s4` closes slice S4 at the seam the spec names: the composition operators (pipe, comma,
precedence), the array and object builders and string interpolation, with cases 11–15 recorded from
the oracle. Still test-only linkage; the shipped core stays byte-identical to `main`.

- **Added paths**: `test/cases/l15a1-s4/**` (cases 11–14 and their snapshots),
  `test/parity/l15a1-s4.test.mjs` (exception `BR15a1-S4-EX1`). The grammar and the evaluator stay in
  `kernel/src/cmd/jq_core/{query,eval}.rs`, which this branch completes. `cmd/mod.rs` is unchanged:
  `jq_core` keeps the test-only declaration at the end of the file.
- **Grammar** (§5.3, §5.4): `|` weakest and `,` next, folded per level so `1,2|3,4` is `(1,2)|(3,4)`
  and `a|b|c` associates left; `[FILTER]` collects, `{ENTRY,…}` builds entries from a bare name, a
  quoted key or a `(FILTER)` key with the shorthand field read of §5.4; a string is a run of literal
  chunks and `\(FILTER)` interpolations, and a quoted key or field name keeps `\(…)` literal.
  Diagnostics: `Expected object key at position P`, and `]`/`}` keep the S3 `Unexpected token` forms.
- **Evaluation** (§5.4): a pipe spawns its right side on every left result; the builder frames collect
  one child stream per key and per value and enumerate the left-to-right product with the last entry
  fastest; an interpolation concatenates every result of its filter, raw text or compact JSON, with no
  separator. Nesting never reaches the Rust stack: the product walks an explicit index vector.
- **Deferred to S5**: the fixtures that spell `+` (`(1,2) | (.,.+10)`, `1|2,3|.+10`, `[(1,2)|.+1]`) are
  the operator slice's own cases; S4 records the same streams without them.
- **Proof**: cases 11–15 replayed natively, step by step, through the same lexer, parser and evaluator;
  direct tests for the precedence, the product order, the shorthand, the key diagnostic, a 4-way
  product bound, interpolation of empty/containers and 20k nested groups through a builder.

## Plan / Todo (S4)

- [x] **Lot 8 — Composition**: `Node::Pipe`, the pipe chain per level, the comma precedence.
- [x] **Lot 9 — Builders**: `Node::{Array,Object}`, the entry arena, the key/value product.
- [x] **Lot 10 — Interpolation**: chunked string lexing, `Node::{Join,Cat}`, `\(…)` in value strings.
- [x] **Lot 11 — Recorded evidence**: cases 11–15 recorded by running the oracle adapter and replayed
  natively; `test/parity/l15a1-s4.test.mjs` gates the snapshots.
- [x] Lot gate: `cargo test -p sentropic-bash-kernel --lib` (with and without `test-commands`),
  `node tools/build.mjs`, `node --test test/l1b-exec.test.mjs test/l2.test.mjs
  test/l2-limits.test.mjs test/size-gate.test.mjs test/l5-security.test.mjs`, 0 B core delta.

## Feedback Loop (S4)

- `BR15a1-S4-EX1` — conditional path `test/parity/l15a1-s4.test.mjs`. Reason: the slice's parity
  surface, named by spec §3 and mandated by the lane brief. Impact: one test file; it reports the S4
  cases as not covered while `jq` is unregistered (S10) and replays them strictly once it is. Rollback:
  delete the file; the native replay in `jq_core::tests` is unaffected.

Review round r1 (S4): an object builder validates the keys of the entries it reached before an empty
stream ends the product, so `{(2):empty}` reports `Cannot use number (2) as object key` while
`{a:empty,(2):3}` stays silent; a colon that enters an index frame opens its stop bound whether or not a
start was parsed, so `.[:]`, `.[:2]` and `.[1:]` no longer report an unexpected token; and a
concatenand that starts with the trail half of a pair joins the lead half the buffer already ends with, so
`"\(.[0])\(.[1])"` and `"\(.[])"` over `["\ud83d","\ude00"]` give the one scalar the reference
keeps, under `Join` as well as `Cat`; a separator keeps the halves apart, spelled as the §8 V-L15a1-1
escapes, and that step is asserted natively because the reference writes the lone units out as they stand.

Review round r2 (S4): the validation of the entries a product reached walks every key result of an
entry, not only its first, so `{("a",2):empty}`, `{("a",2):3,("b"):empty}` and
`{("a",2,"c"):3,(empty):4}` all report `Cannot use number (2) as object key` while
`{("a","b"):empty}` and `{a:empty,(2):3}` stay silent (case 13).

## Slice S5a — the arithmetic operators (stacked on S4)

`feat/l15a1-s5` opens slice S5 at its seam: the value operators `+ - * / %` and the precedence machinery
they need, with the structural equality the array subtraction requires. S5 as a whole also carries the
comparisons, the boolean policy, the conditionals, the error forms and the optional evaluation; that
remainder is S5b (below). Still test-only linkage; the shipped core stays byte-identical to `main`.

- **Added paths**: `test/cases/l15a1-s5/**` (cases 15a, 15b and 15c with their snapshots, plus cases
  16–18 recorded in advance for S5b), `test/parity/l15a1-s5.test.mjs` (exception `BR15a1-S5a-EX1`). The
  grammar and the evaluator stay in `kernel/src/cmd/jq_core/{query,eval}.rs`, which this branch
  completes. `cmd/mod.rs` is unchanged: `jq_core` keeps the test-only declaration at the end.
- **Grammar** (§5.3): the precedence ladder is pipe, comma, update, `//`, `or`, `and`, **one**
  comparison, `+ -`, `* / %`; this slice adds the last two rungs. `+ * / %` join the lexer; `-` is at
  once the sign of a term and the subtraction, so a term slot keeps the sign and a value slot takes the
  operator. One pending-operator arena per parse, with a floor saved and restored by every frame, so a
  group, bracket or builder reduces only what it opened. `= < > ! &` stay outside the grammar.
- **Evaluation** (§5.4): a binary node spawns its left and right filters and enumerates the pairs
  left-major (`(1,2) + (10,20)` is 11, 21, 12, 22). `+` is the identity of null, adds numbers,
  concatenates text and arrays, and shallow-merges objects with the right entry replacing in place; `-`
  subtracts numbers, removes every item of an array equal to the right side, refuses two texts as
  `string ("a") and string ("b") cannot be subtracted` and is null otherwise; `*` multiplies, repeats
  text by `trunc(n)` (negative null), and merges objects recursively where both entries are objects;
  `/` divides or splits text, counting UTF-16 units on an empty separator, so a pair cut in half stays
  two halves (§8 V-L15a1-1); `%` keeps the sign of the dividend and is 0 for a nonfinite dividend. A
  zero divisor is `number (a) and number (0) cannot be divided [ (remainder)] because the divisor is
  zero`, status 5. Equality is the compact JSON spelling, object keys in rendering order.
- **Deferred to S5b**: `== != < <= > >=`; `and`, `or`, `//` and `not`; `if/then/elif/else/end`;
  `error(…)` and the unknown call; `try/catch` and the postfix `?`. Their cases 16–18 are recorded here
  by the oracle and their native replay opens S5b.
- **Proof**: cases 15a, 15b and 15c replayed natively, step by step, through the same lexer, parser and
  evaluator; direct tests for the precedence ladder, the `+` and `-` matrices, the shallow and the deep
  merge, the repetition bounds, the split over a surrogate pair, the zero divisor, the infinite
  remainder, the left-major pair order and its iteration bound.

## Plan / Todo (S5a)

- [x] **Lot 12 — Operator grammar**: `Tok::{Plus,Star,Slash,Percent}`, `Op`/`Pending`, the per-frame
  floor, the sign that becomes a subtraction.
- [x] **Lot 13 — Arithmetic execution**: `Node::Binary`, the pair product, `add/sub/mul/div/rem`,
  the two merges, the repetition and the text split, the structural equality.
- [x] **Lot 14 — Recorded evidence**: cases 15a–15c recorded by running the oracle adapter and replayed
  natively; cases 16–18 recorded for S5b; `test/parity/l15a1-s5.test.mjs` gates every S5 snapshot.
- [x] Lot gate: `cargo test -p sentropic-bash-kernel --lib` (with and without `test-commands`),
  `node tools/build.mjs`, `node --test test/l1b-exec.test.mjs test/l2.test.mjs
  test/l2-limits.test.mjs test/size-gate.test.mjs test/l5-security.test.mjs`, 0 B core delta.
- [x] **Lot 15 — Review**: two independent legs (semantics, kernel hygiene) over the slice diff;
  every blocking finding fixed and probed against the oracle, the rest logged below in the loop.

## Feedback Loop (S5a)

- `BR15a1-S5a-EX1` — conditional path `test/parity/l15a1-s5.test.mjs`. Reason: the slice's parity
  surface, named by spec §3 and mandated by the lane brief. Impact: one test file; it reports the S5
  cases as not covered while `jq` is unregistered (S10) and replays them strictly once it is. Rollback:
  delete the file; the native replay in `jq_core::tests` is unaffected.

Review round r1 (S5a), two blind legs — semantics and kernel hygiene — over the slice diff.

Fixed, each pinned by a probe of the oracle and by a direct test:

- A key is a bare name or one group, so nothing may extend it. `{a+}` used to close `{}` with status 0
  (the brace arm ignored the pending operator); an operator, a pipe or a comparison token in key state
  now reports the diagnostic the reference reports: `Expected '}' at position 2, got PLUS` after a bare
  name (`{a-1}`, `{a:1,b+}`, `{a*1}`) and `Expected ':' at position 4, got PLUS` after a group
  (`{(1)+1:3}`). `{a:1+}` stays `Unexpected token RBRACE at position 5`, as recorded.
- The minus token is named `MINUS`: `{a-1}` answered `got NEG` where the reference says `got MINUS`
  (cases 06 and 11 only ever pinned the brace and the bracket, so no snapshot moved).
- A concatenation joins a lead surrogate to a trail surrogate: `["\ud83d","\ude00"] | .[0] + .[1]` is
  `"😀"`, one pair and two units (§8 V-L15a1-1 output spelling), where the byte copy kept two
  halves; a half alone stays escaped, and a repetition joins its seam the same way.
- The split search charged no work for the bytes it compared, so a long text against a long separator
  bought quadratic work under one metered member; `find` now charges every candidate comparison (§7),
  and the concatenation and the repetition charge the bytes they copy.
- An array subtraction charges each item it keeps, like the concatenation builder next to it.
- The pair product's own iteration charge was not isolated by the first test (a cap of 4 trips on node
  entries): ten by three pairs now fit the cap while ten by ten cannot, measured at cap 150.
- The frame dropped the operator count it duplicated (`floor` already bounds the level) and the
  unreachable loop that restored it.

Rejected, with the evidence:

- `1e400 % 0` and `"ab" * 1e400` do not spell the implementation's own wording: both were recorded from
  the oracle before the test was written (`pr5-arith` step 8, `pr7-direct2` step 3), and the infinite
  dividend rule was probed past the single recorded datum (`-1e400 % 2`, `1e400 % 1e400`, `1e400 % -1`
  all answer `0`).
- `Op` keeps its `PartialEq`: S5b compares operators on the same ladder.

Review round r2 (S5a, fix lane): the three blocking findings of r1, each probed against the oracle.

- Interpolation diagnostics. A position inside `\(...)` was a whole-filter offset and the `)` that ends
  an interpolation was a `RPAREN` token, so `"\(1+)"` answered `Unexpected token RPAREN at position 5`.
  An interpolation now records where its content starts, so positions inside it are content-relative,
  and the `)` that closes one reads as the EOF of that content: `"\(1+)"` and `"\(1,)"` are
  `Unexpected token EOF at position 2`, `"abc\(1+)"` 2, `"\(1+ )"` 3, `"\(1|)"` 2, `{a:"\(1+)"}` 2,
  `"\()"` 0. A group inside keeps its own closer (`"\((1+))"` is `RPAREN` at 3, `"\([1)"` is
  `Expected ']' at position 2, got EOF`, `"\({a)"` is `Expected '}' at position 2, got EOF`), and an
  `Interp` frame reports the plain unexpected form. A real EOF inside an interpolation recovers the
  level instead of failing: `"\(1+"` is `"null"`, `"\(1,"` `"1"`, `"\(1|"` `""`, `"\(1|2,"` `"2"`,
  `"\(1,2+"` `"1null"`, `"\("` `""`, `"a\("` `"a"`. Case 19a holds all 21 steps. Residuals, logged and
  not pinned: `"\(1+2*"`, `"\(.a+"`, `"\(1+2,3+"`, `"\("a" 1)"`, `"\((1+"` (the reference says
  `Expected ')' at position 4, got EOF`) and `"\(@)"` (it reads `@` as a call) keep their current
  answers.
- The text split compares UTF-16 units rather than bytes, so a lone-surrogate separator cuts the pair
  it belongs to: `["😀","\ud83d"] | .[0] / .[1]` is `["","\ude00"]` and
  `["\ud83d\ude00\ud83d\ude00","\ud83d"]` is `["","\ude00","\ude00"]`, where the byte search found no
  separator at all. A piece that keeps both halves keeps its bytes; a half a cut leaves alone is
  written as WTF-8 and spelled by the renderer. Asserted natively in `query_division_and_remainder`.
  No recorded case holds it: the reference spells the halves it cuts as U+FFFD (its `stdout` carries
  `ef bf bd`), where this slice keeps them per §8 V-L15a1-1 (ASCII escapes in JSON, U+FFFD only under
  `-r`) — the same intended divergence, met through the split this time.
- The structural equality is a metered worklist of pairs instead of two `compact` renderings: a
  nonfinite number reads as null, a number compares by value (`-0` is `0`, `1` is `1.0`), an object
  compares in iteration order (`{"1":1,"2":2}` equals `{"2":2,"1":1}` because index keys compare
  ascending, `{"a":1,"b":2}` does not equal `{"b":2,"a":1}`), and the pair is charged as work instead
  of staged output, so `["aaaaaaaaaaaa"] - ["aaaaaaaaaaaa"]` answers `[]` under `maxOutputSize=4`
  (case 19c) and a hundred thousand units are refused by `maxWorkUnits` rather than rendered (direct
  test). Case 19d holds the ten semantic steps.
