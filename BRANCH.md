# feat: Link yq csv/toml/xml/ini codecs into shell dispatch

## Objective
Wire the already-implemented `y_{csv,csv_out,ini,toml,toml_out,toml_value,xml,xml_out}.rs`
codecs into `yq` shell dispatch via the `y_xt` (XML/TOML) and `y_ic` (INI/CSV)
dispatcher modules that `kernel/build.rs` and `kernel/src/cmd/yq.rs` already expect,
so `yq -p/-o csv|toml|xml|ini` no longer returns `unsupported format`.
Unlocks the strict shell replay of `test/cases/l15b*` and `test/cases/fix-297b/adapters`.

## Scope / Guardrails
- Scope limited to the two new dispatcher modules, focused kernel unit tests for
  them, and parity replay activation that follows from their existence.
- Zero Python. All new text in English.
- No AI/agent attribution in commits (hook + `tools/check-attribution.sh`).
- Reuse existing codecs; do not rewrite them. Keep r1/r3/r4/r5/r6/r10 within ceilings.
- `unsupported` may only be returned before any side effect; no mid-execution fallback.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/cmd/parts/y_xt.rs`
  - `kernel/src/cmd/parts/y_ic.rs`
  - `kernel/src/cmd/yq.rs` (only if a minimal dispatch fix is proven necessary)
  - `test/parity/l15b*.test.mjs`, `test/parity/fix-297b.test.mjs` (only to document a proven sandbox difference)
- **Forbidden Paths (must not change in this branch)**:
  - `size-budget.json`
  - `.track/**`
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/build.rs`
  - `kernel/src/cmd/parts/y_{csv,csv_out,ini,toml,toml_out,toml_value,xml,xml_out}.rs`
- **Exception process**:
  - Declare exception ID `BRxx-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- `BR01-EX1` (conditional paths `y_toml.rs`, `y_toml_out.rs`, `y_xml_out.rs`): add
  `#[inline(never)]` attributes only, no logic change. Reason: retaining the codecs
  otherwise inlines their poll bodies into the dispatchers and breaches r6.
  Impact: call overhead only. Rollback: drop the attributes (r6 breaches).
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`

## Plan / Todo (lot-based)
- [ ] **Lot 0 — Baseline & constraints**
  - [ ] Confirm lane clone on `feat/yq-link-formats` from `origin/main` (`841646ddc6b`).
  - [ ] Record baseline core size (raw + gzip-9) and rule counts.
- [ ] **Lot 1 — Dispatcher wiring**
  - [ ] Add `y_xt.rs` (XML/TOML) and `y_ic.rs` (INI/CSV) `read`/`write` dispatchers.
  - [ ] Lot gate: `cargo test --release` (kernel), `node tools/build.mjs`.
- [ ] **Lot 2 — Tests & parity**
  - [ ] Focused kernel unit tests for `yq -p/-o` across csv/toml/xml/ini.
  - [ ] `node --test test/parity/l15b*.test.mjs` plus fix-297b; size gate report.
- [ ] **Lot 3 — Final validation**
  - [ ] `./tools/check-attribution.sh origin/main..HEAD`; author/committer check.
  - [ ] Bundle `tmp/lane.bundle`; remove `BRANCH.md` in the last commit.
