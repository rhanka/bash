# Feat: L4-1 expansion engine foundations, arithmetic, brace and tilde (port onto main a860c08)

## Objective
Port the parked lot L4-1 onto current `main`: option/array state foundations and minimal shell builtins, L3 arithmetic syntax touchpoints, an explicit-stack IEEE-754/`ToInt32` arithmetic evaluator (`$((...))`, `$[...]`, `((...))`, `for ((;;))`, with V13 `/= 0` and `%= 0` error semantics), brace expansion, tilde expansion, and Group A parity replay. The port keeps main's LA1 command-site analysis (fail-closed), main's `printf` and `pwd` commands, and L7a part 1 (the kernel VFS), and adds no L4-1 `printf`/`pwd` shell builtin.

## Scope / Guardrails
- Scope limited to Slice L4-1 (`kernel/src/fiber*`, `test/parity/l4.test.mjs`, `DIVERGENCES.md`, `test/parity/exclusions.json`, and `BRANCH.md`).
- Make-only workflow; branch work in worktree `tmp/l4-1` (`feat/l4-1-v2`).
- Commits via `make commit`; no AI/agent attribution (hook + CI).
- Zero Python, zero third-party dependencies/crates, no writes to `/tmp`, all new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber.rs`
  - `kernel/src/fiber/**`
  - `test/parity/l4.test.mjs`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- **BR04-EX1** (owner-authorized conditional paths `DIVERGENCES.md` and `test/parity/exclusions.json`):
  - **Reason:** Room-1 `oracle-l4` committed the 52 `test/cases/l4/` snapshots without editing `DIVERGENCES.md` or `test/parity/exclusions.json`. The owner decision of 22/11 (Q3 / `V13`) requires recording `V13` in `DIVERGENCES.md`, excluding it as `"upstream-defect"` in `test/parity/exclusions.json`, and declaring the pending L4-2/L4-3 cases in `test/parity/exclusions.json` so `test/parity/l4.test.mjs` replays Group A cleanly without editing any case or snapshot file.
  - **Impact:** Adds the `V13` row to `DIVERGENCES.md`; adds `"V13": "upstream-defect"` and the pending `"l4/..."` entries to `test/parity/exclusions.json`. Existing parity suites (`l10a`, `l1d`, `l2`, `l3`, `l8a`, `l8b`, `la1`) are unaffected because case keys are scoped to `l4/*`.
  - **Rollback:** Revert `DIVERGENCES.md` and `test/parity/exclusions.json` to `main`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & port constraints**
  - [x] Confirm worktree `tmp/l4-1` and branch `feat/l4-1-v2`, from `main` a860c08.
  - [x] Apply the parked diff against 9fa1746 and resolve the conflicts on main a860c08.
  - [x] Declare scope boundaries and `BR04-EX1` in `BRANCH.md`.
- [x] **Lot 1 — State foundations (`array.rs`, `fiber.rs`)** and L3 syntax touchpoints
  - [x] Add `ShellOpts`, `ShoptOpts`, `VarAttrs`, `ShellArray`, `ArrayStore`, `ProcSubstEntry`, and the new `Fail` variants.
  - [x] Apply the §4.1 syntax touchpoints (`WordPart::ArithExpand { expr, raw }`, `MAX_SAFE_INT` clamping, decimal `SingleQuote` + `$'...'`/`$"..."`).
- [x] **Lot 2 — Explicit-stack arithmetic engine (`arith.rs`) and `(( ))` / `for ((;;))`**
  - [x] `f64`/`ToInt32` evaluator, short circuit, inc/dec, V13 `/= 0`/`%= 0`, text `$var` pre-expansion, cycle/depth-capped indirection.
  - [x] `Command::Arithmetic`, `Command::CStyleFor`, `break`/`continue`.
  - [x] Parse `for ((init;;update))`, whose `;;` lexes as one token (`syntax/parser.rs`).
- [x] **Lot 3 — Brace and tilde expansion (`brace.rs`), array/option builtins (`expand.rs`, `vm.rs`)**
  - [x] Explicit-stack comma/range brace expansion, zero padding, `{z..A}` error, caps, tilde and colon-tilde expansion.
  - [x] Wire `set`, `shopt`, `declare`/`typeset`/`export`/`readonly`, `cd`, `exit`, and indexed/assoc array assignment (main keeps `printf` and `pwd`).
  - [x] Subshells save and restore option, array and `BASHPID` state; `break n`/`continue n` unwind loop frames.
  - [x] Merge `main` d897ef0 (Flow::Exit flag, cold-path outlining); `break`/`continue` keep prefix-assignment `Restore` frames.
  - [x] Review fixes: stack-evaluated inc/dec and compound operands, name-resolved assignment slots, loop-less `break`/`continue`, stage-scoped `exit`, colon tilde, integer-attribute errors, overflow-free subscripts, bounded element appends.
- [x] **Lot 4 — Unit tests, `test/parity/l4.test.mjs`, divergences and final validation**
  - [x] Add the native Rust unit tests and `test/parity/l4.test.mjs`.
  - [x] Record `V13` in `DIVERGENCES.md`, configure `test/parity/exclusions.json`, run `make check` until green.
