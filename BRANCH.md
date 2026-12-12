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
- `BR06b1-EX3` (round three, revised round four): the kernel carries a generated
  lone UTF-16 surrogate half with the sentinel lead byte `0xF5` (never a valid
  UTF-8 lead), distinct from raw `ED B8 81`-style bytes. `host/core/bytes.js`
  keeps generic `decodeUtf8` on the Annex D.2 contract (one character per byte
  for invalid sequences, `countBytes` counting 6 for `ED B8 81`) and adds
  `decodeKernelText` for kernel-emitted text only (exec stdout/stderr/env in
  `driver.js`, custom-command env/cwd/args in `serve-custom.js`), which also
  decodes the sentinel form to that code unit (`countBytes` counts 3).
  Reason: the kernel carries astral-IFS pieces as bytes and the byte interface is
  the only production path, so production parity for `l6b1-r2/unicode-ifs-*` is
  impossible inside the kernel alone; this closes V44 instead of asking for its
  acceptance. Impact: generic decoding is unchanged; the only differently
  decoded inputs are kernel-emitted sentinel sequences, which ordinary invalid
  UTF-8 never produces (a user-supplied `F5 80`–`F5 9F` byte pattern in kernel
  text would decode as a surrogate half instead of per-byte text). Rollback:
  revert the sentinel encoder and the `decodeKernelText` wiring, restore the
  V44 row and exclusions.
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
