# Lot L9c — Leaf tier-2 commands (`od`, `strings`, `split`, `tree`, `du`, `file`)

Lot spec for the build lanes (Room 2). Sources of authority: `spec/SPEC_EVOL_BASH_SANDBOX.md` ("EVOL":
decisions D1, D2, D4, D6, D7, D9, D13, D19, D20, D23; security invariants S2, S3, S4, S7, S10, S11; Annexes B,
D.7, E, F), `plan/PLAN_BASH_SANDBOX_V1.md` (lot L9b, sections 6 and 8), `spec/lots/L9b-1.md` (sections 4.1,
4.2, 4.3: the command contract, `kernel/src/cmd/support/`, `Fail::CmdLimit`), `spec/lots/L9b.md` (sections
4.1, 4.3, 5.0, 5.32, 5.33 and the errata discipline), `spec/lots/L7a.md` (`VfsAccess`) and `spec/lots/SZ.md`
with `size-budget.json` (size families `fs` and `txb`, section 2.3 of SZ). Where this document and EVOL
differ, stop and raise a spec issue.

- **Lot.** Six commands of the reference's name list that no lot spec covered yet. Each is one slice
  (`S1` `od`, `S2` `strings`, `S3` `split`, `S4` `tree`, `S5` `du`, `S6` `file`), independently buildable
  from `main` in parallel: no slice creates a shared new file, every helper below is already on `main`.
  **Size.** Cheap, six names; the point of the lot is the registered-name count.
- **Builder.** Muse Ember lanes, one lane per slice, in parallel. **Review.** Carbon reviews the first
  two merged slices in full, then one in three, dispatched on a green `make check`.
- **Branches.** `feat/l9c-s<n>-<slug>` per slice (section 2.2), one PR per slice.
- **Outcome.** Six new registered command names (`od`, `strings`, `split`, `tree`, `du`, `file`), 23 new
  `cmd:flag:*` identifiers (382 → 405 on the `main` of this spec), and 72 oracle cases in six directories
  (`test/cases/l9c-s1/` to `test/cases/l9c-s6/`), already recorded against `just-bash@3.6.0` with this spec
  (section 6, Annex A). No new support module: sections 4.2 and 5 keep every new line inside the slice's
  own command file.

Every behaviour below is tagged by its basis: `ref` (observed on `just-bash@3.6.0` with black-box oracle
probes for this spec; the probe scripts are listed in Annex A and the owning section 6 case fixes the row),
`GNU` (a proposed divergence row of section 9.1), `sandbox` (a limit of section 5.7 or row `S-L9c-<n>`), or
`unverified` (no probe decided it; the owning slice pins it in a direct test and amends this spec under
section 3). A behaviour the spec does not state is a spec issue, not a choice of the builder. The reference
implementations of these six commands are minimal in recorded ways — options they ignore, values they
never consume, formats they never print. Those behaviours are specified at parity (section 9.2); this lot
does not implement the GNU surface the reference lacks.

## 1. Lane rules

1. The section 6 cases and their `*.snap.json` snapshots are committed with this spec and are evidence,
   not work items: a builder never edits a case file or a snapshot. Recording again is allowed only to
   diagnose a suspected recorder defect, and a changed snapshot is a spec issue to report, never a fix
   to commit (the L9b-1 section 8 rule). A snapshot that contradicts a `ref` row below is likewise a
   spec issue: stop and report it; do not adapt the row.
2. Kernel: `no_std` on `wasm32-wasip2`, zero external crate, zero host import, every heap allocation
   through `kernel::mem` against the fiber's live budget, no `unsafe` outside `kernel/src/mem/` and
   `kernel/src/bindings/` (EVOL D2, G1, G6).
3. Tests: plain ES modules with JSDoc and Node built-ins only; native tests with `cargo test`. No Python,
   no Docker. Never write to `/tmp`; scratch files go under the git-ignored `tmp/` of the worktree.
4. Commits in English, without attribution trailers (the `commit-msg` hook enforces it), through
   `make commit` where the lane uses it. Identity: Fabien Antoine <fabien.antoine@m4x.org>.
5. Case scripts use only commands already on `main` (`cat head tail wc ls ln mkdir` and the shell
   builtins) plus the slice's own command, so a slice builds and replays before any other slice merges
   (section 6.0 rule 2). No case uses another slice's command.
6. The two sandbox rows (`S-L9c-1`, `S-L9c-2`) and the `file` read bound (`S-L9c-3`) are the only rows
   keyed in a slice's local exclusion map; every other case replays strict. A Group D discipline stricter
   than L9b's is not needed because there is no `GNU` row in this lot (section 9.1): limits cases are
   excluded by their `S-L9c-<n>` key and proved by the direct assertions of section 7 gate 4, with the
   negative control of section 7 gate 2.

## 2. Scope

### 2.1 The six commands and their size families

| Slice | Command | SZ family | Size class | Contract the slice shares |
|---|---|---|---|---|
| S1 | `od` | `txb` | medium | Whole-input byte dump on `support::Inputs` (repeated stdin, stop at first failure) |
| S2 | `strings` | `txb` | medium | Whole-input printable-run scan on the same `Inputs` policy as S1 |
| S3 | `split` | `txb` | medium | The lot's only VFS writer: whole input first, then one `write_all` per piece |
| S4 | `tree` | `fs` | simple | Resumable directory walk (the `ls` frame pattern) with summed counts |
| S5 | `du` | `fs` | medium | Resumable directory walk with byte sums, post-order lines |
| S6 | `file` | `fs` | medium | Per-operand stat plus a bounded whole-content classification |

`od`, `strings` and `split` sit in SZ family `txb` (gzip cap 4 950, raw 12 000, shared with `fold expand
unexpand column comm join diff`); `tree`, `du` and `file` sit in family `fs` (gzip cap 7 000, raw 17 000,
shared with twelve other names). The classes are the `size-budget.json` projection classes of SZ section
8.2. Family fit is not a slice gate (section 2.2): the conductor checks it when it registers the names,
and a slice inside its stop line here is not thereby inside its future family cap (L9b errata E5).

### 2.2 Slice plan (one PR per slice, each at most 950 hand-written changed lines including tests; recorded `*.snap.json` are generated output and are reviewed as evidence, not counted)

Size deltas are gzip bytes of `dist/js/kernel/kernel.core.wasm` (`gzip -9c … | wc -c` before and after,
section 7 gate 8); the cap is a stop line, not a target (section 8, item 1), and includes the section 5.9
`HELP` literals. Case files are already committed with this spec and count against no slice.

| Slice | Branch slug | Command | New names | Flag ids | Cases | Est. lines | gzip cap |
|---|---|---|---:|---:|---:|---:|---:|
| **S1** | `feat/l9c-s1-od` | `od` | 1 | +4 | 13 | 650 | 1 800 |
| **S2** | `feat/l9c-s2-strings` | `strings` | 1 | +4 | 11 | 550 | 1 400 |
| **S3** | `feat/l9c-s3-split` | `split` | 1 | +5 | 12 | 750 | 2 000 |
| **S4** | `feat/l9c-s4-tree` | `tree` | 1 | +4 | 12 | 800 | 2 200 |
| **S5** | `feat/l9c-s5-du` | `du` | 1 | +4 | 12 | 650 | 1 800 |
| **S6** | `feat/l9c-s6-file` | `file` | 1 | +3 | 12 | 700 | 2 400 |

Lot totals: 72 cases, +23 `cmd:flag:*` identifiers (382 → 405 when every slice is merged), at most 11 600
gzip bytes of core stop lines over the `main` of the day this spec merged. The sum of the stop lines is
deliberately above the two family caps of section 2.1: the caps bound each slice, the family projection
(SZ trigger T2) is computed from the measured bytes each slice reports (section 8, item 1), and the
conductor re-plans with the owner if the projection misses. A slice that would exceed its line cap stops
and reports; it is never merged over the cap (section 7 gate 8).

### 2.3 Parallel build: disjoint files, shared touchpoints, merge order

`kernel/build.rs` registers every file of `kernel/src/cmd/` except `mod.rs` by reading its `SPEC` literal,
so adding a command needs **no registry edit**. No slice creates a shared file: the comparator of `tree`,
the magic table of `file` and the humaniser of `du` are private to their command files (section 4.2).
Exactly three things are shared, each with the rule stated here:

1. **`kernel/src/cmd/mod.rs`, `COVERAGE_FEATURES.len()` literal in its test** (382 on `main` today). Each
   slice sets it to the value the registry it builds computes: `main` at rebase time plus the slice's own
   flag count of the table in section 2.2. On a rebase conflict the number is recomputed, never merged
   by hand.
2. **Registry assertions in JS tests**: `test/l1b-exec.test.mjs`, `test/l2.test.mjs` (the expected lists
   of `getCommandNames()`, the `coverageFeatures()` length and the `names.slice(181)` flag-tail) and any
   other test a `getCommandNames` search finds at rebase time. Each slice inserts only its own name and
   flag identifiers (sorted positions of sections 5.8 and 2.2) and recomputes counts from the built
   registry. `test/la1-*.test.mjs` constructs restricted shells and does not change.
3. **Cases, exclusions and `V` numbers.** Nothing is pre-recorded by a builder and no fixture crosses a
   slice: the section 6 cases use only `main` commands as case-design rule 2 states, so there is no
   pending set and no post-merge replay gate (contrast L9b section 2.4 item 6). The local exclusion map
   inside a slice's own parity test file keys only its limits case (section 1, rule 6);
   `test/parity/exclusions.json` is read-only for lanes. The conductor maps each accepted sandbox row to
   a `V` number of `DIVERGENCES.md` at merge time (section 9.1); no lane edits that file.

**Merge order.** Any order. No slice's code reads another slice's file. The order-visible effects are the
recomputed counts of items 1 and 2.

### 2.4 Out of scope

- GNU options the reference does not have, each specified at parity in section 5: for `od`, the `-j`,
  `-N` and `-w` values, `-A` radixes other than suppressing the address, multi-byte and floating `-t`
  types, `--traditional` and star suppression; for `strings`, `--bytes`, `--print-file-name`,
  `--target` and wide encodings; for `split`, `-e`, `-C`, `--lines`, `--bytes=`, `--verbose` and the
  `l/`/`r/` chunk forms; for `tree`, `-P`, `-I`, `-s`, `-p`, `--charset` and every other flag of the
  GNU program; for `du`, `-k`, `-m`, `-B`, `-L`, `--si`, `--apparent-size` and `-d`; for `file`, `-f`,
  `-k`, `--keep-going`, `--mime-encoding` and every magic signature outside the table of section 5.6.
  They fail or are ignored exactly as section 5 states (features keep parity, L9b-1 section 9.1 rule).
- Locale and timezone databases: no command of this lot reads `LANG` or `LC_*`. The `tree` name order
  of section 5.4 is a fixed folded comparator, not a locale collation.
- Any change to the interpreter, the VM dispatch, the VFS, the host, the WIT or the facade. The coverage
  hit of a command flag is emitted by the existing dispatch (section 5.8); no command of this lot calls
  `hit_coverage`.

