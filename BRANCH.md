# SZ-BC2 S6a — Shared FD scheduling, pending-effect yields and unwind lifetimes

## Objective
Finish shared FD scheduling in `--features bc2`: yield and resume cleanly at every pending effect
(host read/write, pipe transfer, substitution capture, redirection open/close), enforce pipeline/substitution FD
lifetimes, and guarantee zero FD leaks on every unwind path.

## Scope / Guardrails
- Branch `feat/szbc2-s6a`, cap <= 900 changed lines, <= 150 lines per commit; default release byte-identical (core gzip delta 0), R4 delta 0.
- Bounded work per poll, no input-controlled recursion, no panic paths, no `core::fmt`, zero third-party dependencies, zero Python.
- Reject unmodelled constructs at compile time only; never return `sh2: unsupported` after side effects.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths**: `BRANCH.md`, `kernel/src/fiber/bc2.rs`, `kernel/src/fiber/bc2/**`, `kernel/src/fiber/vm.rs` (`#[cfg(feature = "bc2")]` only), `test/szbc2-s6a.test.mjs`, `test/szbc2.test.mjs` (drop S2c-1 rows now modelled), `test/cases/szbc2-s6a/**`, `test/parity/szbc2-s6a.test.mjs`.
- **Forbidden Paths**: `Makefile`, `package.json`, `.github/workflows/**`, `.githooks/**`, `LICENSE`, `size-budget.json`, `.track/**`, `bench/**`, `tools/**`.
- **Conditional Paths**: `kernel/**`, `test/**`, `DIVERGENCES.md` (require `BRxx-EXn` in `## Feedback Loop`).

## Feedback Loop
Slice S6a of `spec/lots/SZ-BC2.md` §6.2.

## Plan / Todo (lot-based)
- [x] Shared FD scheduling (`bc2/fdsched.rs`, `bc2.rs`): host-write flush, host open/read, dup/move/close, `StdinMode`, LIFO unwind.
- [x] Dispatch & compiler wiring (`dispatch.rs`, `dispatch/func.rs`, `vm.rs`, `lex.rs`, `code.rs`, `compile.rs`): deferred stdin prep, `Pipe` vs `Pipeline`, `subst_depth`, host & `>&`/`<&` admission.
- [x] Rust unit tests, oracle snapshot + parity test, Node differential + host-delay + fuzz tests.
- [ ] Merge `origin/main`, verify shipped gzip delta 0, R4 delta 0, all suites green.
