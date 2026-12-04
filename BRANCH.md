# Fix: coproc optional-name lookahead misses `select` and other compound keywords

## Objective
Close the LA1 follow-up from the PR #40 arbiter: the coproc optional-name lookahead in
`kernel/src/fiber/syntax/parser.rs` does not recognise every compound keyword that may follow a
coprocess name, so `coproc JOB select x in "$(pwd)"; do pwd; done` is refused as `syntax` with no
sites instead of `opaque` with the visible sites, as the unnamed form already is.

## Scope / Guardrails
- Scope limited to the coproc-name lookahead, its analysis witnesses (JS + native Rust) and the lane
  deliverables.
- Make-only workflow; branch work in worktree `tmp/la1-fu`.
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English; no writes under `/tmp`.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/syntax/parser.rs`
  - `kernel/src/fiber/syntax/tests.rs`
  - `test/la1-analysis.test.mjs`
  - `BRANCH.md`
  - `tmp/fu/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `tmp/refs/**`, `tmp/bench-engines/**` (clean-room: never read)
  - `kernel/src/fiber/syntax/lexer.rs` (only if the gap provably requires a lexer change)
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: none yet.
- conductor/owner: lane reports at `tmp/conductor/lanes/la1-fu-report.md`.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/la1-fu` on `fix/la1-followups` from main `fb4535f`.
  - [x] `make build` green with `SENTROPIC_TOOLS_DIR` and `npm_config_cache` set.
  - [x] Reproduce: `coproc JOB select ...` -> `reason: "syntax"`, no sites, while `coproc select ...`
        -> `opaque` with the body and operand sites.
  - [x] Audit the other compound keywords (`for`, `while`, `until`, `if`, `case`, `{`, `(`, `[[`,
        `((`, `function`): only `select` is missing from the lookahead.
- [ ] **Lot 1 — Witnesses (RED)**
  - [ ] Add RED-then-GREEN witnesses through the production `Bash.analyze` in
        `test/la1-analysis.test.mjs` covering every named compound keyword plus the fallback case.
  - [ ] Add native Rust parser tests in `kernel/src/fiber/syntax/tests.rs`.
  - [ ] Lot gate: witnesses fail for the right reason before the fix.
- [ ] **Lot 2 — Fix**
  - [ ] Recognise the `select` keyword in the coproc optional-name lookahead.
  - [ ] Lot gate: `make lint` + `make test` + `make check-attribution ATTRIBUTION_RANGE=origin/main..HEAD`.
- [ ] **Lot 3 — Final validation**
  - [ ] `make check` green (a load-only timing failure is rerun alone).
  - [ ] Patch set `tmp/fu/NN.patch`, manifest `tmp/conductor/lanes/la1-fu-commits.json`, report
        `tmp/conductor/lanes/la1-fu-report.md`.
