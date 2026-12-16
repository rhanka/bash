# Feat: L6b-1 slice S5 — `compgen`

## Objective
Implement `compgen` in the `no_std` Rust/Wasm kernel with `just-bash@3.6.0` parity per
`spec/lots/L6b-1.md` sections 5.6, 6.5 (Cases 36-43), 7 and 9 (row `S-L6b1-2`), including the
shared `completion.rs` tables, the `Frame::CompgenCollect` continuation, and the size gate.

## Scope / Guardrails
- Scope limited to slice S5 of lot L6b-1 (spec section 3.1).
- Make-only workflow; branch work in worktree `tmp/l6b1-s5-compgen`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Measure-first (spec section 3): record the base core gzip size and the section 4.5
  table-byte delta in this file before writing generators.

Base measurement (commit b284057f, `gzip -9c kernel.core.wasm`):
raw 987484 B, gzip 399401 B.
Table measurement (spec 4.5 tables + `KW_TOKS` hoist only, unreferenced):
raw 987484 B, gzip 399400 B (delta ~0; tables are dead-stripped until referenced).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/compgen.rs`, `kernel/src/fiber/compgen_tests.rs` (new)
  - `kernel/src/fiber/completion.rs` (new, shared S5/S6 tables of spec 4.5)
  - `kernel/src/fiber/vm.rs` (dispatch arm, `mod` line, `Frame::CompgenCollect` variant and its
    three delegated arms only, spec 3.2 rule 8)
  - `kernel/src/fiber.rs` (`mod` lines only, next to `mod test_builtin;`)
  - `kernel/src/fiber/shopt.rs` (visibility of `SHOPT_EFF`, `SHOPT_STUBS` only)
  - `kernel/src/fiber/syntax/lexer.rs`, `kernel/src/fiber/syntax.rs` (byte-identical `KW_TOKS`
    hoist and re-export only)
  - `test/cases/l6b1/compgen-*.case.json` and recorded `.snap.json` (Room 1, delegated)
  - `test/cases/l6b1-r1*/**` (round-one cases and recorded snapshots)
  - `test/parity/l6b1-s5.test.mjs`, `test/parity/l6b1-r1.test.mjs`, `test/l6b1-s5-caps.test.mjs`
  - `test/parity/exclusions.json` (own `pending-l6b1-s5` entries; registration, then removal)
  - `DIVERGENCES.md` (Room 1 row for `S-L6b1-2` only, see exception below)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `kernel/src/cmd/**`, `kernel/src/mem/**`, `kernel/src/fs.rs`, `kernel/src/shell.rs`,
    `kernel/src/glue/**`, `host/**`, `wit/**`, `tools/**`, `harness/**`, `size-budget.json`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md` — covered by `BR06b1-EX1` below (Room 1 registration delegated by the lane brief).
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR06b1-EX1`: the lane brief delegates the Room 1 prerequisite (spec section 1) to this lane:
  record Cases 36-43 against `just-bash@3.6.0`, register the `S-L6b1-2` row in `DIVERGENCES.md`
  with the next free `V` number, and add-then-remove `pending-l6b1-s5` entries in
  `test/parity/exclusions.json`. Reason: no Room 1 lane exists for this dispatch. Impact: one
  divergence row and one transient exclusions entry. Rollback: revert the registration commits;
  the strict cases then replay without the row.
- `BR06b1-EX2` (round two, conductor acceptance requested): shared-path changes beyond
  section 3.1 that the completion exit and wordlist paths forced. (a) `kernel/src/fiber.rs`
  spawn/finish result-env handling and the two `Vm` flags in `kernel/src/fiber/vm.rs`, with the
  flag set in `unwind_scope_exit_to`: an explicit `exit` crossing a `compgen -C` continuation
  must report the starting environment; the flags default false and are set only on that
  crossing (no subshell/stage/substitution boundary between), so ordinary executions keep the
  previous env reporting. (b) `kernel/src/fiber/syntax.rs` + `syntax/parser.rs` standalone
  `parse_word` entry and `syntax/word.rs` unterminated-quote EOF errors: `-W` pieces are parsed
  as single words through the existing parser; a piece with an unterminated quote now takes the
  literal fallback instead of being silently accepted to end of input, with the same
  matching-quote diagnostic shape the lexer uses for scripts. Impact: no behaviour change for
  executions that never enter `compgen` (env path) or never feed an unterminated quote to the
  word builder (quote path); rollback is reverting the exit-env commits and the `word.rs`
  hunks, which reopens the `exit-state` case and the unterminated-quote `-W` pieces. The S6
  dependency note of the round-two review stands unchanged.
- `BR06b1-EX3` (round three, revised round four, provenance revised rounds five and six):
  the kernel carries a generated lone UTF-16 surrogate half with the sentinel
  lead byte `0xF5` (never a valid UTF-8 lead), distinct from raw `ED B8 81`-style
  bytes. `host/core/bytes.js` keeps generic `decodeUtf8` on the Annex D.2 contract
  (one character per byte for invalid sequences, `countBytes` counting 6 for
  `ED B8 81`) and adds `decodeKernelText` for kernel-emitted text only (exec
  stdout/stderr/env in `driver.js`, custom-command env/cwd/args in
  `serve-custom.js`), which also decodes the sentinel form to that code unit
  (`countBytes` counts 3). Provenance (round five, review 138 B1): the sentinel
  form is born only in the compgen wordlist tokeniser (`push_lone_surrogate`);
  every escape-decoding creation point bears decoded bytes as Latin-1 scalars
  instead of raw bytes (ANSI-C `flush_byte_run`, printf format and `%b`, awk
  escapes), and custom-command byte output is recovered the same way in a chunk
  holding the sentinel pattern at every in-kernel byte store, not only at a pipe
  destination (round six, `write_fd_slow`; the CI fix below narrows both this and
  the round-five `echo -e` bearing to sentinel-pattern chunks and triples only,
  with every ordinary byte passing unchanged), so a raw `F5 80`–`F5 9F` pattern
  made from escape text, variables, env, args or captured custom output decodes
  per byte (`F5 98 81` counts 6), never as a surrogate. Round six also gives a
  generated half the byte form a reference encoder substitutes for an unpaired
  one (UTF-8 `U+FFFD`, `EF BF BD`) at every byte sink: file writes
  (`FdEntry::Output`/`ReadWrite`), here-doc and here-string bodies
  (`install_input`) and the pipeline handoff before the next stage reads it
  (`vm.rs`), each guarded by the chunk shape — a chunk whose sentinel-free runs
  are valid UTF-8 is text and converts, any other non-UTF-8 byte makes it a byte
  stream that passes verbatim, so a binary copy (`gzip < f > f.gz`) keeps its
  bytes. No file, here-doc body or command pipe can then hold the sentinel
  pattern, and the round-six reviewer round-trip (`rawb > f; v=$(cat f)`) renders
  `õ\u0098\u0081`. Residual surface: content bytes already inside a byte stream
  (a binary file read by a byte-oriented command, binary stdin, a filesystem
  path) can still produce the pattern and are decoded as a per-byte text half;
  text-transform commands (`printf %s`, `tr`, `awk`, `sed`, `rev`) share the
  Annex D.2 recovery, so a generated piece printed through them renders
  `õ\u0098\u0081` where the reference substitutes `U+FFFD`; and kernel `${#v}`
  counts the three sentinel bytes as three units where the reference counts one,
  because length and offset arithmetic stays byte-based. Owner decision 16/12
  ("accept the gaps") accepts these four residual differences for v1 and
  `DIVERGENCES.md` row V104 records them. Reason: the kernel
  carries astral-IFS pieces as bytes and the byte interface is the only
  production path, so production parity for `l6b1-r2/unicode-ifs-*` is impossible
  inside the kernel alone; closing the residual needs ABI provenance, and this
  closes V44 instead of asking for its acceptance. Rollback: revert the sentinel
  encoder, the sink encoders and the `decodeKernelText` wiring, restore the V44
  row and exclusions.
- Round-three narrowing of `BR06b1-EX2`: the `word.rs` unterminated-quote errors now
  fire only under `parse_word` (`word_eof_strict` on the standalone-word parser), so
  ordinary word building keeps its previous acceptance; the spawn-time result-env
  merge reports failure through the existing `failed` path instead of failing
  `spawn` itself.
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm worktree `tmp/l6b1-s5-compgen` and scope boundaries.
  - [ ] Base size measured above; table-byte delta recorded before generators.
- [ ] **Lot 1 — Room 1 oracle cases (Cases 36-43)**
  - [ ] Case files, recorded snapshots, divergence row, pending entries (own commits).
- [ ] **Lot 2 — `compgen` implementation**
  - [ ] `completion.rs` tables, `compgen.rs` generators, `CompgenCollect` frame.
  - [ ] Native unit tests (>= 18), parity test, caps test.
- [ ] **Lot 3 — Final validation**
  - [ ] Merge `origin/main`, `make size` gate green except no-growth-over-base (reported).
  - [ ] Bundle for the conductor; report in `tmp/REPORT.md`.

## PR #138 round-one follow-up

- Replay the completion review cases, then fix word parsing, IFS delimiters, brace
  expansion, work accounting, completion reply collection and the mount grant probe.
- Allow `kernel/src/fiber/syntax/{parser,word}.rs` and `kernel/src/fiber/syntax.rs` for the
  existing standalone word parser entry point. Allow `kernel/src/fiber.rs` and
  `kernel/src/fiber/vm.rs` for the completion exit path.
- Preserve main's divergence IDs. Reserve V43 (renumbered at the merge with current main, where V42 is taken) for the S-L6b1-2 candidate cap
  authorized in BR06b1-EX1 and remove the unauthorized completion exit exclusion.
- Validate the touched Rust and Node suites and the base-judged size gate.

## PR #138 round-two follow-up

- Address the four blocking findings of the round-two review (see `tmp/REPORT-fix-r2.md`):
  astral-plane IFS code-unit splitting with recorded oracles (V44 for the host text boundary),
  prospective work charges for the PATH split and the table generators, scalar `COMPREPLY`
  status asserted immediately plus production-WASM replay cases, and the `BR06b1-EX2` scope
  declaration above with non-regression runs over the shared execution and parsing paths.
- Allow `test/cases/l6b1-r2/**`, `test/parity/l6b1-r2.test.mjs` and the V44 row/exclusions.
- Slice size caps follow the owner decision of 11/12 (spec amendment on `main`); no feature is
  removed for size.

## PR #138 round-three follow-up

- Close finding 3 (prospective work accounting) in the alias, variable, listing and
  PATH-name generators, with discriminating budget tests.
- Close finding 1 by restoring production parity for the astral IFS cases under
  `BR06b1-EX3` (host WTF-8 decoding); V44 is removed once the strict replay passes.
- Narrow `BR06b1-EX2` as declared above; acceptance of the remaining shared-path
  changes is still requested from the conductor.
- Record the exact scalar-after-`unset` oracle under `test/cases/l6b1-r3/**` as a
  deferred L6a-2 replay (the kernel scalar path stays pinned by the native test);
  acceptance of that deferment is requested from the conductor.

## PR #138 round-four follow-up

- Close the prospective work accounting remainder: byte-proportional charges
  before the prefix compare in the listing set (rejected entries included),
  before copying a wordlist piece in `compgen_advance`, before copying `IFS`
  in `compgen_wordlist_pieces`, and before the single operand scan in `step`.
- Close the global byte-decoding regression under the revised `BR06b1-EX3`
  above: generic `decodeUtf8` returns to Annex D.2, generated lone surrogates
  travel with the `0xF5` sentinel lead, and only kernel-emitted text decodes
  that sentinel. Recorded oracles under `test/cases/l6b1-r4/**` pin raw
  `ED B8 81` bytes (echo, variable, wordlist) against a captured astral piece.
- Allow `test/cases/l6b1-r4/**`, `test/parity/l6b1-r4.test.mjs`,
  `host/core/driver.js` and `host/core/serve-custom.js` (kernel-text wiring
  only, under the revised `BR06b1-EX3`).

## PR #138 round-five follow-up

- Merge `origin/main` (divergence renumber: the S-L6b1-2 candidate-cap row
  moves from V43 to V103, V43 being the L6b-1 S4 history row on main) and
  close review B1 under the round-five `BR06b1-EX3` provenance revision above:
  `echo -e` escape bytes and custom-command byte output on pipe destinations
  are borne as Latin-1 scalars, so raw `F5 98 81` input decodes per byte
  (6 accounted bytes) while generated astral pieces keep their lone surrogate.
- Recorded oracles under `test/cases/l6b1-r5/**` pin the reviewer failing input
  (echo, variable, wordlist, `echo -e`, printf, valid-pair escapes) against a
  captured generated astral piece; `test/l6b1-r5-host.test.mjs` pins the
  custom byte-output pipe and byte-kind exec routes in production.
- Allow `test/cases/l6b1-r5/**`, `test/parity/l6b1-r5.test.mjs`,
  `test/l6b1-r5-host.test.mjs`, `kernel/src/cmd/echo.rs`,
  `kernel/src/fiber/fdio.rs` and the `recover_latin1` helper in
  `kernel/src/fiber.rs` (creation-point recovery only, under `BR06b1-EX3`).

## PR #138 round-six follow-up

- Close review B1 under the round-six `BR06b1-EX3` revision above: custom byte
  output is borne as Latin-1 text at every kernel byte store (not only at pipe
  destinations), so `rawb > f` can no longer be confused with a generated half,
  and a generated half takes the `U+FFFD` byte form at file writes, here-doc and
  here-string bodies and the pipeline handoff, guarded by the chunk shape so a
  binary copy keeps its bytes. `test/l6b1-r6-host.test.mjs` pins the reviewer
  file round-trip and the generated-piece sinks in production;
  `test/cases/l6b1-r6/**` and `test/parity/l6b1-r6.test.mjs` pin both against
  just-bash 3.6.0, and two native tests pin the sentinel on the exec text stdout
  against the replacement form in the byte sinks.
- Allow `kernel/src/fiber/redir_ops.rs`, `kernel/src/fiber/vm.rs`,
  `kernel/src/fiber/compgen_tests.rs`, `test/cases/l6b1-r6/**`,
  `test/parity/l6b1-r6.test.mjs` and `test/l6b1-r6-host.test.mjs` (sink encoders
  plus their tests, under `BR06b1-EX3`); `kernel/src/fiber.rs` and
  `kernel/src/fiber/fdio.rs` are already allowed by round five.
- Open, not closed here: a text-transform command (`printf %s`, `tr`, `awk`,
  `sed`, `rev`) still decodes a generated half per byte as Latin-1 scalars, and
  kernel `${#v}` counts its three sentinel bytes as three units; both need the
  ABI provenance signal the residual above names, so round six leaves them
  documented rather than silently divergent.

## PR #138 round-seven follow-up

- Merge `origin/main` (the `ls` S7 slice since the round-five merge); no file
  conflicted, `BRANCH.md` stays, and the coverage registry counts and the l2
  coverage tail follow the merged generated registry.
- Record the four residual lone-surrogate differences as `DIVERGENCES.md` V104
  under the owner decision of 16/12 ("accept the gaps"); the `BR06b1-EX3`
  residual paragraph above points at that row.
- Bring the two named core rules back to their S1 ceilings with
  behaviour-neutral rewrites of the compgen code only: the action set is sorted
  through the shared `Fiber::sort_kbytes` (`rules.r1` 51 -> 44) and two
  allocation-failure paths no longer need their own drop glue (`rules.r10`
  268 -> 266). No ceiling was raised and `size-budget.json` is untouched.

## PR #138 CI-fix follow-up (round-six raw-byte regression)

- Close the CI failure on `l2/echo-escapes-bytes` (expected `é|é|A`, actual
  `Ã©|Ã©|A`): the round-five `echo -e` bearing and the round-six unconditional
  `recover_latin1` re-encoded ordinary bytes. Escape-decoded bytes and host byte
  output now reach stdout, files and pipes unchanged, as in main; textualisation
  applies only where the sentinel pattern can appear (an `echo -e` sentinel
  triple, a host chunk holding the pattern in `write_fd_slow`). The round-six
  sink encoders (`encode_surrogates` at file writes, here-doc/here-string bodies
  and the pipeline handoff) are unchanged, so a generated half still takes the
  `U+FFFD` byte form there and the reviewer file round-trip
  (`rawb > f; v=$(cat f); echo "$v"`) keeps its round-six result.
- Record the one remaining snapshot difference as `DIVERGENCES.md` V105 with a
  `test/parity/exclusions.json` case entry: the `l6b1-r5` step-5 script also runs
  `printf` with the identical hex pair and expects that pair borne per byte,
  where the kernel (and the committed `l2` snapshots) render the scalar.
  V104's four residuals are unchanged by this narrowing.
- Allow `kernel/src/cmd/echo.rs`, `kernel/src/fiber.rs`,
  `kernel/src/fiber/fdio.rs` and `kernel/src/fiber/tests.rs` (raw-byte bearing
  plus its native test, under `BR06b1-EX3` as narrowed above),
  `DIVERGENCES.md` (V105 row) and `test/parity/exclusions.json` (V105 entry).
