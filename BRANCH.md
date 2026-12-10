# Spike: Interpreter C0 subset and G-C0 measurements (BR78)

## Objective
Build the unmerged spike C0 of spec/lots/SZ.md §6.4: a frozen Stage A/B subset interpreter in `kernel/src/fiber/sh2.rs`, its file-delta projection against 101,000 B, A-to-B backtest, 120-case parity freeze, and CI-only M3a/M3b exits.

## Scope / Guardrails
- Scope limited to spike measurement; spike is NOT merged.
- Make-only workflow; branch work in worktree `tmp/sz-c0` (this worktree).
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python. All new text in English.
- Zero recursion, no unsafe, no new crate, no `core::fmt`, no panicking ops in kernel; limits are results (§6.4, §7 R1-R13).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/sh2.rs`
  - `kernel/src/fiber.rs`
  - `tmp/REPORT.md`
  - `tmp/sh2-surfaces.md`
  - `tmp/sh2-cases.txt`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `tools/**`
  - `host/**`
  - `wit/**`
  - `kernel/Cargo.toml`
  - `kernel/src/fiber/syntax/**`
  - `kernel/src/fiber/vm.rs`
  - `kernel/src/fiber/expand.rs`
  - `kernel/src/cmd/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/lib.rs` (only `mod` line if needed; not planned)
- **Exception process**:
  - Declare exception ID `BR78-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.
- Exceptions: none planned. Touching a forbidden path stops the slice and needs `BR78-EX1` with reason, impact, rollback.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- No exceptions declared as of freeze; any new exception is `BR78-EX1` and must be added here before touching conditional/forbidden paths.
- BR78-EX1 (declared before touch): `kernel/src/fiber/syntax.rs` changes `mod lexer;` to `pub(crate) mod lexer;` so `kernel/src/fiber/sh2.rs` can store tokens in the existing `lexer::Token` vec type, reusing its existing drop instantiation for size-gate r10. Reason: a new sh2 token type adds a new `drop_in_place` function over the ceiling. Impact: crate-private visibility only, no behavior change. Rollback: revert the visibility word and the sh2 token storage.

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & freeze**
  - [x] Confirm worktree `tmp/sz-c0` and branch `spike/sz-c0` from main.
  - [x] Freeze Stage A/B, function lists, 120-case list, command interface, projection formula below.
- [ ] **Lot 1 — sh2 subset**
  - [ ] Add `kernel/src/fiber/sh2.rs` (emitter, arena bytecode, resumable dispatch, depth/work caps) and `mod` line in `kernel/src/fiber.rs`.
  - [ ] Lot gate: `cargo test --manifest-path kernel/Cargo.toml --lib sh2` + `make build` size via `node tmp/wasm-size.mjs dist/js/kernel/kernel.core.wasm` and `gzip -9` via node zlib.
- [ ] **Lot 2 — Parity + projection**
  - [ ] 120 frozen cases green via `cargo test --lib sh2` (replay through sh2 VM).
  - [ ] File-delta `S_A/S_B`, `W_full/W_A/W_B/F`, `projected`, backtest; record in `tmp/REPORT.md`.
- [ ] **Lot N — Final validation**
  - [ ] `cargo clean --manifest-path kernel/Cargo.toml`.
  - [ ] `tmp/REPORT.md` (<=15 lines) + commit plan; PR body = this `BRANCH.md`; CI bench is gate (no local benchmark).

## Frozen spike definition (SZ §6.4, frozen before coding)

### Stage A (A-subset): frozen grammar + semantics
Simple commands (`echo hi`, `pwd`, `true`, `false` via command interface); pipelines `a | b`; lists `a; b`, `a && b`, `a || b` with `!` neg; `if / elif / else / fi`; `while / do / done`; `for NAME in WORDS; do / done`; `NAME=WORD` assignments (scalar only); `$NAME`, `${NAME}`, `$?`, `$#`, `$$`, positional `$0..$9`; single-quote, double-quote, backslash; `$?` exit status. No `$(...)`, no redir, no arithmetic, no `[[ ]]`, no braces, no arrays, no case, no functions, no traps.

### Stage B (B-subset): A + frozen additions
All of A plus: (a) command substitution `$(...)` one level; (b) redirections to VFS files `>`, `>>`, `<` on simple/compound (fd 0/1/2 + numeric); (c) one parameter operator `${NAME:-WORD}` (default when unset-or-null); (d) one arithmetic form `$((A+B))` with `+`/`-` over integers (plus `((...))` statement form reuses it); (e) one `[[ ]]` operator `[[ $A == B ]]` (string equality) as `while`/`if` condition; (f) one builtin with options `echo -n -e -E` (getopt table, R7). Nothing else.

### Current-interpreter function freeze (per stage, by `kernel/src/fiber/...` path::fn)
- Stage A implements via: `syntax::lexer::lex`, `syntax::parser::parse_script`, `syntax::word::parse_word_parts`, `expand::Expander::expand_word/expand_args`, `param::split_sub`, `vm::Vm::advance`, `vm::Vm::step_simple_cmd`, `vm::Vm::step_cold_ctrl`, `vm::Vm::apply_op`, `scope::is_call_var` (assigns only), `builtins::dispatch` (echo/pwd/true/false path only).
- Stage B adds via: `vm::subst::expand_subst` (`$(...)`), `vm::redir::setup` (>,>>,<), `expand::param_op_default` (`:-` arm), `arith::eval_arith_core` (`+`/`-` integer arm), `vm::cond::eval_cond` (`==` arm), `builtins::dispatch` option handling (`echo` flags + single getopt table).
- Spike file lists in `tmp/sh2-surfaces.md`: function-by-function source list and spike `sh2.rs::emit_A/B` + `dispatch` mapping (kept in branch file per §6.4; summarized in BRANCH to stay within scope).

### Committed parity case freeze (120, at Stage B, all green in CI)
Frozen list in `tmp/sh2-cases.txt` (120 ids, §6.4 requires >=120 at B). Selection: all Stage-A/B-representative committed cases from `test/cases/l2`, `l3`, `l4`, `l5` replayed through the sh2 VM in this spike's `cargo test --lib sh2` harness and, in CI, through the base-commit `bench.yml` judges. Case freeze is exact: CI fails the spike if any listed case regresses. Note: L5 alone has 88 cases at this base; reaching 120 needs L2/L3/L4 coverage — recorded as spec gap in `tmp/REPORT.md`. Full id list is in `tmp/sh2-cases.txt` (120 lines, one id per line); this file is the freeze.

### Command-call interface (frozen; no interpreter type; subset of §4.2 `k.*`)
Spike calls `echo`, `cat`, `grep` unmodified ONLY through:
`argv: &[KBytes]`, `fds: {0,1,2} + numeric`, `env: &Env`, `cwd: &[u8]`, `budget: &Budget`, `stdin: &mut KChunks`, `stdout: fn(&mut CmdSvc, &[u8]) -> Result<(), ShErr>`, `stderr: fn(&mut CmdSvc, &[u8]) -> Result<(), ShErr>`, `charge_work: fn(&mut CmdSvc, u64) -> Result<(), ShErr>`, `should_yield: fn(&CmdSvc) -> bool`.
Review: no name above is an interpreter type (`Vm`, `Ast`, `Frame`, `Syntax`); each is a §4.2 `k.*` service (argv/fds/env/cwd/budget/input/output/work/yield). Spike trait `CmdSvc` is defined in `sh2.rs` and names no `fiber::` type.

### Byte basis, projection, validity (frozen formulas, one file-delta code+data basis)
- `D(x)` = `file_bytes(build with x) - file_bytes(same build with stub)` (raw bytes of `dist/js/kernel/kernel.core.wasm`; gzip-9 reported alongside via node zlib; projection uses raw, gated only in CI per §8).
- `S_A,S_B` = `D(spike at A)`, `D(spike at B)`; `W_full` = `D(current interpreter)` (M at spike time; code 466,129 B per SZ §1.3 + attributed data); `W_A,W_B` = list code bytes x `W_full`/466,129; `F` = spike-front-end list code bytes x `S_B`/spike code bytes (dispatch loop, frames, arena, emitter). Uniform data share across lists is (E) assumption, reported in `tmp/REPORT.md`.
- `projected = F + (S_B - F) x W_full / W_B` vs 101,000 B. Validity: `W_A >= 0.15 x W_full`, `W_B >= 0.30 x W_full`; A-formula predicts measured `S_B` within ±15% (backtest) or projection is void.
- Exits: `projected <= 101,000 B`; speed from CI bench with base judges (M1,M2,M3a,M3b,M5 each §8.3 three-part; M3a,M3b <=1.00x of current VM on same commit); live heap after compile <=1.00x. Commands: interface above.

### Coding rules R1-R13 (gates on named build; spike compliance)
R1 erased shims (<=4 instances/64 B); R2 u16 error (`size_of<Result<(),ShErr>> <=4` asserted in `sh2` test); R3 no `write!/format_args!/{:?}/Debug` outside tests; R4 no `unwrap/expect/assert/panic` in `sh2.rs` non-test code (limits as `Result`); R5 no `dec2flt`; R6 no fn >6,000 B; R7 single getopt table for `echo` options; R8 >16 B by ref/arena idx; R9 sorted-table + integer opcode dispatch; R10 arena bulk release; R11 packed blobs (no `&'static str` tables in hot path); R12 plain loops; R13 short names inside package. CI reports bytes/area, top-15 fns, B/line (>14 needs note).

## Re-plan triggers
- `projected > 101,000 B`: OD5 options (rewrite vs relax); do not proceed to SZ-C.
- Backtest outside ±15%: projection void, extend spike before G-C0.
- Any G-C0 speed miss in CI: no merge; owner decides per OD5.
