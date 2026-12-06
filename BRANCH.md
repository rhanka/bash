# Feat: L5-5 zero-recursion explicit-stack parser conversion and M1 outlining

## Objective
Convert every recursive production in `kernel/src/fiber/syntax/{lexer,parser,word,cond,arith}.rs` to explicit heap-allocated frame stacks (`KVec` in `budget`) with zero Rust call-stack recursion, while applying cold-path `#[inline(never)]` outlining and a flat plain-command fast path for `M1` recovery.

## Scope / Guardrails
- Scope limited to `kernel/src/fiber/syntax/**`, `test/**`, `BRANCH.md`, and `.track/**`.
- Make-only workflow; branch work in worktree `tmp/l5-5`.
- Zero recursion, zero `unsafe`, zero new crates; limits return errors and never panic.
- Zero Python. All new text in English. No AI/agent attribution.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/syntax/**`
  - `test/**`
  - `BRANCH.md`
  - `.track/**`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/syntax.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Confirm worktree `tmp/l5-5` and scope boundaries (no exceptions needed; `harness` binary unavailable in PATH, verified against Allowed Paths).
- [x] **Lot 1 — Explicit-stack lexer (`syntax/lexer.rs`)**
  - [x] Replace `scan_nested` and recursive scanner helpers with explicit `KVec<ScanFrame>` loop in `scan_word_complex`.
  - [x] Apply cold-path `#[inline(never)]` error outlining.
- [x] **Lot 2 — Explicit-stack parser trampoline (`syntax/{parser,word,cond,arith}.rs`)**
  - [x] Unify recursive productions across `parser.rs`, `word.rs`, `cond.rs`, and `arith.rs` onto an explicit heap stack (`KVec<ParseFrame>`) with zero Rust recursion.
  - [x] Preserve flat fast path for plain simple commands and outline cold error paths (`#[inline(never)]`).
- [x] **Lot 3 — 64 KiB-stack 10 000-deep native tests & parity verification**
  - [x] Add 23 native unit tests including 10 000-deep nesting on a 64 KiB stack for every formerly recursive production.
  - [x] Run targeted `cargo test`, `make build`, `test/parity/l3.test.mjs`, and syntax JS tests.
