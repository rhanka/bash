# Perf: L14a S4 — AWK size-fit round

## Objective
Behaviour-preserving size-fit round on the AWK growth shipped by L14a S4 (`awk` registration + S1–S3 engine, measured `+29,350 B` gzip on the stripped core: `591,717` vs `562,367` on `main`). Produce a reproducible named-symbol attribution of that growth, then apply cuts that keep every oracle snapshot, direct test and exact help byte identical.

## Scope / Guardrails
- Scope limited to the AWK code shipped by S4 and the shared helpers it calls; no behaviour, diagnostic-text or limit-semantics change.
- Every candidate cut is measured on the shipped artefact (`gzip -9c dist/js/kernel/kernel.core.wasm | wc -c`) before it is committed; a cut that does not pay is reverted, not kept.
- Stop rule (from the lane brief): stop when the gain per commit drops under `200 B` gzip or at `600` changed lines.
- Size ceilings: `R4 <= 3599` panic sites, `R6 <= 21`, `R10 <= 266`; `size-budget.json` is read-only.
- Release builds only, one cargo compilation machine-wide, no private Rust target.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/awk.rs`
  - `kernel/src/cmd/awk/**`
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `tools/size-gate.mjs`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
  - `test/cases/**`, `test/parity/**`, `test/l14a*` (oracle and direct tests are frozen: they are the acceptance criterion)
  - `kernel/src/fs.rs`, `kernel/src/fiber.rs`, `kernel/src/mem/**`, `kernel/src/glue/**`
- **Conditional Paths (declared `BR14a-SZ1` exceptions below)**:
  - `kernel/src/cmd/mod.rs`
  - `kernel/src/format/printf.rs`
  - `kernel/src/cmd/support/mod.rs`

## Feedback Loop
- `BR14a-SZ1` (`kernel/src/cmd/mod.rs`, `kernel/src/format/printf.rs`, `kernel/src/cmd/support/mod.rs`): only needed if a cut has to touch the shared registration table, the bash printf engine or the shared limit formatter. Reason: dedupe with existing kernel helpers instead of local copies. Impact: shared callers must stay byte-identical. Rollback: revert the single hunk.
- No exception was exercised in this round: the measured floor left those files untouched.

## Attribution (reproducible: `tmp/attrib.mjs`)
- Base for the delta is `HEAD^2` (`0849e73e`, `main` tip merged), not the stale `origin/main` ref: named core `2,813,228 B` vs `2,729,333 B` (`+83,895 B` raw, `+156` functions, `+33,408 B` gzip on the unstripped core; the stripped core grows `+29,350 B`).
- AWK-owned symbol bodies: `57,692 B` raw over `120` symbols; largest `format_awk_printf` `4,490`, `split_fields` `2,001`, `Parser::parse_expr` `1,984`, `eval_loop` `1,742`, `run_print` `1,567`, `Frame::open_step` `1,472`, `Frame::step` `1,494`, `rewrite_props` `1,430`, `apply_arith` `1,388`, `format_awk_float` `1,328`.
- Data section `+4,888 B` raw (`+2,341 B` gzip): delta-varint Unicode property tables (`regex_tbl.rs`, already entropy-coded) dominate.
- Marginal gzip/raw ratio `~0.36`, so the `200 B` stop line requires removing `~550 B` of raw code per commit.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**: `feat/l14a-s4` at `043e9931`, clean worktree, shared targets, baseline `591,717 B` gzip, `R4 3590 / r1 43 / r3 44 / r5 0 / r6 20 / r10 265`.
- [x] **Lot 1 — Named-symbol attribution**: `tmp/attrib.mjs` (corpus + wasm symbol table + marginal gzip), table above.
- [ ] **Lot 2 — Cuts**: three candidates measured and reverted (VFS metered-read merge `raw -598 / gzip +39`; `KVec::release` sweep `+770 / -53`; `#[inline(never)]` hints `+2`). No candidate reached `200 B` gzip inside `600` lines: the round lands the attribution and the floor evidence, not a regression.
- [ ] **Lot 3 — Final validation**: `node tools/build.mjs`, `cargo test --lib` (with and without `test-commands`), L14a parity suites, `test/size-gate`, `test/l5-security`, `tmp/lane.bundle`, `tmp/REPORT-size-fit.md`.
- [ ] **Open**: the only remaining lever above the stop line is unifying the AWK and bash printf engines (`~5.8 KB` of raw bodies), which is an S6 co-design, not a behaviour-preserving cut.
