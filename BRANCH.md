# Feature: L6a-2 `unset` and scope-unwind invariants

## Objective
Land slice L6a-2 of `spec/lots/L6a.md` (§2.4, §4.1 item 5, §5.5, §6 Cases `12`-`15`,
`40`, `42`, `47`, `57`): the `unset` builtin (`-v`, `-f`, `-n`, variable-first
rule, same-frame value-unset, cross-frame cell retire with a `fully_unset`
tombstone, prefix temp-env peel, associative and sparse indexed subscripts) on
the existing `no_std` kernel, based on `origin/main`.

## Scope / Guardrails
- Scope limited to `unset` and the scope-unwind state it needs; zero host JavaScript bytes.
- Branch work in worktree `tmp/l6a-2` on `feat/l6a-2`; commits land through a local clone bundle (conductor fetches).
- No AI/agent attribution in commits; English messages; each commit at most 150 changed lines.
- Zero Python. Release builds only, one cargo compilation machine-wide.
- PR budget: at most 1,300 changed lines (target) / 1,500 (hard cap); core cap `<= +4,500 B` raw / `<= +1,800 B` gzip over the stacked base (gzip 446,695 by `gzip -9c`).
- Divergence rows `V48` (`D-L6a-2`), `V49` (`P-L6a-2`), `V50` (`P-L6a-11` + `S-L6a-5`), `V51` (`P-L6a-13`) are registered here (next free numbers on the stacked base).

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `kernel/src/fiber/unset.rs`, `kernel/src/fiber/unset_tests.rs` (new), `kernel/src/fiber/decl_tests.rs` (`check` visibility only)
  - `kernel/src/fiber/scope.rs`, `kernel/src/fiber/vm.rs`, `kernel/src/fiber/array.rs`, `kernel/src/fiber/decl.rs` (`ref_end` visibility), `kernel/src/fiber/xform.rs` (`${r@a}` on a nameref)
  - `kernel/src/fiber.rs` (module declarations only)
  - `test/cases/l6a/**`
  - `test/parity/l6a.test.mjs`, `test/parity/exclusions.json` (rows `V48`-`V51` and any minimal deferral)
  - `test/l6a-security.test.mjs`
  - `DIVERGENCES.md` (rows `V48`-`V51` only)
  - `BRANCH.md`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`, `package.json`, `Cargo.toml`, `Cargo.lock`
  - `.github/workflows/**`, `.githooks/**`, `LICENSE`
  - `host/**`, `wit/**`, `tools/**`, `harness/**`, `size-budget.json`
  - `kernel/src/limits.rs`, `kernel/src/mem/**`, `kernel/src/glob/**`, `kernel/src/regex/**`
  - `kernel/src/shell.rs`, `kernel/src/cmd/**`, `kernel/src/glue/**`
  - `kernel/src/fiber/syntax/**`, `kernel/src/fiber/sites.rs`
  - `test/cases/**` outside `test/cases/l6a/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/src/fiber/builtins.rs`, `kernel/src/fiber/xform.rs`, `kernel/src/fiber/vars.rs`
- **Exception process**:
  - Declare exception ID `BR06a2-EXn` in `## Feedback Loop` before touching any conditional/forbidden path.
  - Include reason, impact, and rollback strategy.

## Feedback Loop
- subagent/agent: `blocked` / `deferred` / `cancelled` / `attention`
- conductor/owner: `clarification` / `acknowledge` / `refuse`
- `BR06a2-EX1` — `kernel/src/util.rs` (conditional, review round 2).
  - Reason: `EnvValue` carries the transient "this binding was read" marker that distinguishes a
    materialised from an unmaterialised prefix temp-env binding (§4.1 `temp_env_revealed`), and
    `OrderedNames` gains the one accessor that reads it.
  - Impact: one `Cell<bool>` per environment value (the struct keeps its 16-byte size), no
    allocation, no new owned type, no serialised field.
  - Rollback: drop the field and the accessor; the reveal then falls back to
    `unset`'s unconditional prefix branch, i.e. the round-1 behaviour of Cases `61`/`62`.
- `BR06a2-EX2` — `kernel/src/fiber/vars.rs` (conditional, review round 2).
  - Reason: the expansion read funnels (`scalar`, `pval`, `unset_empty`, `param_length`) are where
    a temp-env binding is materialised, and they are the only place that can set the marker.
  - Impact: one store on an existing lookup, no extra lookup, no new branch.
  - Rollback: remove the marker stores; `declare_local` then always reads the unset marker and
    the prefixed reveal reverts to the round-1 behaviour.
- `BR06a2-EX3` — `kernel/src/fiber/expand.rs` (conditional, review round 2).
  - Reason: the two expansion funnels that bypass `vars.rs` (`value` for a bare `$name`,
    `is_set_and_nonempty` for `[[ -v name ]]` and the `${x-…}` set test) are the remaining places
    a temp-env binding is materialised, and the marker must be set there too.
  - Impact: one `Cell` store after an existing lookup in each of the two funnels.
  - Rollback: drop the two stores; a read that goes through those funnels then leaves the binding
    unmaterialised and Case `63`'s read-before-`local` contrast flips to `in:[u]`.
- `BR06a2-EX4` — `kernel/src/fiber/decl.rs` (allowed for `ref_end` visibility only, review round 3).
  - Reason: `local x=…` must record on the frame's cell that the declaration gave the local its own
    value, the other half of the reveal rule of §5.5.1 item 3: a valued local that was read or
    written since reveals the pre-call binding, a value-less one does not.
  - Impact: one `Cell` store after the existing scalar store of `apply_operand`, no extra lookup,
    no new branch, no allocation.
  - Rollback: drop the store; `unset` then falls back to the wipe action and Case `64` step 1 flips
    to `in:[u]`.

## Plan / Todo (lot-based)
- [x] **Lot 0 — Baseline & constraints**
  - [x] Merge `origin/main`; baseline release build; core gzip 446,695.
- [x] **Lot 1 — Oracle cases and divergence rows**
  - [x] Cases `12`-`15`, `40`, `42`, `47`, `57` recorded with the black-box adapter; rows `V48`-`V51`.
- [x] **Lot 2 — `unset` implementation**
  - [x] Variable-first, flags, nameref, subscripts, cell retire, temp-env peel.
  - [x] Native tests (`>= 20`), parity file wiring, direct divergence assertions.
- [x] **Lot 3 — Review fix round 1 (`review-143-r1`)**
  - [x] `B1` cyclic nameref unsets the operand; an element target is a no-op.
  - [x] `B2` a same-frame value-unset clears the binding, so the second `unset` removes the function.
  - [x] `B3` a prefixed call reveals the cell's saved temp-env binding (§5.5.1 item 3, Case `61`).
  - [x] `B4` peel rule kept as the oracle requires (`h:F`), Case `62` records it against §5.5.1 prose.
  - [x] `B5` retire+peel and `-n` attribute clearing charge before mutating (§4.2, S3/S4).
- [x] **Lot 4 — Review fix round 2 (`review-143-r2`)**
  - [x] `B3` a same-frame `unset` reveals the temp-env binding only when it was materialised
    before the `local`; an unread prefix reveals nothing (Case `63`, §4.1, §5.5.1 item 3).
  - [x] `B5` note: charge the cross-frame retire+peel pair as one pre-charge and cover it natively
    with a budget sufficient for the retire alone.
  - [x] Comment fix: the temp-env reveal condition references Case `61`, not Case `58`.
- [x] **Lot 5 — Review fix round 3 (`review-143-r3`)**
  - [x] `B6` a valued `local` that was read or written since reveals the pre-call binding once,
    keeping the prefix entry for the return (§5.5.1 item 3, Case `64` steps 1-2, contrasts 4-5).
    The reviewer's expected/actual were swapped: the oracle is `in:[G]`, HEAD gave `in:[u]`.
  - [x] `B7` a retired (tombstone) cell stops the holder search, so a repeated `unset` removes the
    revealed value instead of peeling the prefix again (Case `64` step 3).
  - [x] Budget: the retire+reveal pair is one pre-charge, covered natively by `u64::MAX` (overflow)
    and `0` (Case `64` step 1).
  - [x] `R10`: the kept-entry reveal shares the peel loop, so the drop glue of the saved binding
    stays inlined and `drop_in_place` stays at the ceiling of 266.
- [x] **Lot 6 — Review fix round 4 (`review-143-r4`)**
  - [x] `B8` refuted by the oracle: a value-less `local x` that a plain assignment writes later
    stays value-less, so `unset x` under `x=T f` wipes it (`in:[u]`, `out:G`); the same holds for
    `local -a x=(L)` and `x[0]=L`. Case `65`, native test, and the `local_valued` comment that the
    finding quoted are now explicit about the declaration being the source of the value.
  - [x] `B9` refuted by the oracle for both filed inputs (`I` / `outer:[O]` / `out:G` and
    `outer:[u]`), which HEAD already reproduces; Case `66` also records the one-holder probes
    (cross-frame retire reveals `G`, prefix peel reveals the caller's local, `x=T f` repeat stops
    at the retired cell). The walk-past-tombstone variant the finding prescribes was prototyped and
    rejected: it fixes the mid-call reveal in `probe5`-class scripts but turns oracle-matching
    post-return lines into `V51` divergences and leaves a stale `out:O`; the residual family is
    reported in `tmp/REPORT-fix-r4.md` for a spec decision.
  - [x] `B10` the retire+reveal pre-charge is tested at the 1-unit boundary (`cap - 1` affords the
    retire alone) instead of `u64::MAX`, which also fails a single-charge regression.
- [ ] **Lot N — Final validation**
  - [ ] Merge `origin/main`; size gate as CI does; release build green.
  - [ ] Gzip and R4 delta recorded in `tmp/REPORT.md`; bundle written to `tmp/lane.bundle`.
