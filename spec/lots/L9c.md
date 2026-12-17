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

## 3. Allowed paths

Global for every slice (plus its own row below). A path not listed is read-only.

```
kernel/src/cmd/mod.rs            (only section 2.3 item 1: the COVERAGE_FEATURES.len() literal)
test/l1b-exec.test.mjs, test/l2.test.mjs
                                 (only section 2.3 item 2)
spec/lots/L9c.md                 (only a narrow unverified amendment, below)
BRANCH.md
```

A **narrow unverified amendment** to `spec/lots/L9c.md` touches only: the `unverified` sentence(s) the
owning section names — by name: the `split` write-failure text of section 5.3, the generic-RIFF MIME of
section 5.6, the MP3 second-byte boundary of section 5.6, the exotic-script name order of section 5.4,
the `du` units above `M` of section 5.5, and the `file` read bound of section 5.6 — the section 5 row and
section 6 case line they belong to, that section 9.3 list entry, and one line in section 9 recording the
pin. It replaces the `unverified` text and tag with the recorded text and cites the case id (or the
direct test) in the report (section 8, item 4). It may never change a `ref` row, another slice's
sections, sections 2-4 interfaces (this authorization included), section 5.7 limits, section 5.8 flag
tables or section 9.1 rows; a recording that contradicts a `ref` row stops the lane as a spec issue
(section 1, rule 1) and is not amended around.

| Slice | Allowed paths (in addition to the global list) |
|---|---|
| S1 | `kernel/src/cmd/od.rs`, `test/parity/l9c-s1.test.mjs`, `test/l9c-s1-*.test.mjs` |
| S2 | `kernel/src/cmd/strings.rs`, `test/parity/l9c-s2.test.mjs`, `test/l9c-s2-*.test.mjs` |
| S3 | `kernel/src/cmd/split.rs`, `test/parity/l9c-s3.test.mjs`, `test/l9c-s3-*.test.mjs` |
| S4 | `kernel/src/cmd/tree.rs`, `test/parity/l9c-s4.test.mjs`, `test/l9c-s4-*.test.mjs` |
| S5 | `kernel/src/cmd/du.rs`, `test/parity/l9c-s5.test.mjs`, `test/l9c-s5-*.test.mjs` |
| S6 | `kernel/src/cmd/file.rs`, `test/parity/l9c-s6.test.mjs`, `test/l9c-s6-*.test.mjs` |

Native unit tests of a command live in its own file under `#[cfg(test)]` (the pattern of
`kernel/src/cmd/support/tests_*.rs`). Read-only for this lot: `kernel/build.rs`, `kernel/src/mem/**`,
`kernel/src/fs.rs`, `kernel/src/limits.rs`, `kernel/src/num/**`, `kernel/src/format/**`,
`kernel/src/base64.rs`, `kernel/src/regex/**`, `kernel/src/glob/**`, `kernel/src/fiber/**`,
`kernel/src/fiber.rs`, every other file of `kernel/src/cmd/` (in particular every `support/` file and the
command files of other slices), `host/**`, `types/**`, `wit/**`, `tools/**`, `harness/**`,
`test/cases/**` (evidence, section 1 rule 1), `DIVERGENCES.md` and `test/parity/exclusions.json` (both
conductor-owned). No `BR<n>-EX<k>` scope exception is expected in this lot; in particular no slice adds a
support module, a `CmdCtx` accessor or a registry entry by hand.

## 4. Interfaces

### 4.1 Command contract and existing helpers (on `main`, unchanged)

The contract is L9b-1 section 4.1 (`CommandSpec`, `CmdFrame`, `CmdCtx`, `VfsAccess`) with the L9b section
4.1 clarifications: rule 5 (no partial output) binds `od`, `strings`, `tree`, `du` and the stdout shape of
`file` — the command knows the full length of its stdout before the first `stdout` call — and does not
bind the VFS effects of `split`, which are visible piece by piece (L9b section 4.3 rule 2). Exit-status
aggregation (L9b section 4.1): a *usage error* (option scan, missing operand, a value that fails its
grammar) ends the command before any operand is touched; an *operand failure* is diagnosed, the other
operands are still processed where the command's section says so, and the final status is 1 when at least
one operand failed. Two commands state their own output order because the reference does: `strings` prints
the operands before its first failure (section 5.2), and `file` writes `cannot open` lines to stdout in
operand order (section 5.6). Otherwise diagnostics print after the whole stdout, in operand order.

**Help (the pattern on `main`, binding for every command of this lot).** `CommandSpec` has exactly the
fields `name, kind, flags, start` (`kernel/src/cmd/mod.rs`); there is no `help` field and none is added. A
command that answers `--help` defines one file-private constant `const HELP: &str = "<text of section
5.9>";` and its `start` begins with `if support::wants_help(&args) { return support::help(ctx, HELP); }`,
where its scan table allows the word anywhere (`tree`, `du`, `file`, `strings`, `split`, all `ref`). `od`
defines no `HELP` and never calls `support::help` (section 5.1). No command embeds a second usage string
except `file`'s no-operand line, which is a diagnostic, not a help text (section 5.6).

Existing shared code the slices consume unchanged (read-only): `support::{Inputs, Dash, wants_help, help,
unknown_option, invalid_bundle_opt, usage_error, limit, parse_js_int, fmt_u64, flush_chunks,
check_out_cap, check_out_len, write_failures}` through `Inputs` (L9b-1 section 4.2; `parse_js_int` is the
JS `parseInt(s, 10)` over bytes), `support::fs_err::{diag, diag_to, reason, fail_of}` (L9b section 4.2;
the `Code` reason table is unchanged), `VfsAccess::{stat, exists, read_link, real_path, read_dir, walk,
read_all, write_all}` with `poll`/`VfsReply` (L9b-1 section 4.1, L7a), `crate::fs::{Code, Stat, Kind}` and
the VFS path resolver `ctx.vfs().resolve(cwd, operand)`. Limit indices come from
`crate::limits::{I_INPUT_BYTES, I_TRAVERSAL_ENTRIES, I_TRAVERSAL_DEPTH, index_of}`; no limit value is
written as a literal in a command file. `Stat` has exactly the fields `kind, size, mode, mtime_ms, dev,
ino` (`kernel/src/fs.rs`). Every `VfsAccess` constructor takes `ctx` as its first argument and is driven
with `poll` until `VfsPoll::Ready`; the calls in section 5 omit `ctx` and that loop, and name the
remaining arguments in order.

### 4.2 Reused helpers per slice (the whole allowed surface; no new module)

| Slice | Helpers it consumes | Frame shape it adds |
|---|---|---|
| S1 `od` | `Inputs` with `set_repeat_stdin()` and `set_stop_on_failure()`, `write_failures`, `fmt_u64`, `check_out_len` | Own frame: parsed formats and address flag, the acquired inputs held by `Inputs`, a render cursor |
| S2 `strings` | `Inputs` with both opt-ins, `write_failures`, `fmt_u64`, `check_out_len`, `parse_js_int` | Own frame: minimum (saturating `u64`, section 5.2.1), radix, render cursor |
| S3 `split` | `Inputs` (single input; stdin once or by `-`), `write_failures`, `fs_err::fail_of`, `VfsAccess::write_all(auto_parents = true)` | Own frame: mode, size/chunks/lines, suffix state, piece cursor |
| S4 `tree` | `VfsAccess::{stat, read_dir}`, `ctx.vfs().resolve`, `fmt_u64` | Own walk frame on the `ls` pattern: operand cursor, directory stack, entry cursor, counters |
| S5 `du` | `VfsAccess::{stat, read_dir}`, `fs_err::{diag_to, fail_of}`, `fmt_u64` | Own walk frame: operand cursor, directory stack, byte sums, label builder |
| S6 `file` | `VfsAccess::{stat, read_link, read_all}`, `fmt_u64` (none needed), `support::limit` for the read bound | Own frame: operand cursor, one in-flight access at a time, classification tables as `static` data in the file |

`Inputs` failure words are already the reference shape for S1 and S2 (`<cmd>: <operand-as-typed>: No such
file or directory`, `inputs.rs` `write_failures`): a directory operand and an operand below a file fail
acquisition with the same line in the reference (Annex A), so neither slice rewords a diagnostic. S3 reads
its single input through `Inputs` too and reports its failure with the same `write_failures` line
(`split: <operand>: No such file or directory`, `ref`). The aggregate-input opt-in of `Inputs`
(`set_aggregate`) is used by S1, S2 and S3 exactly as L9b S3 used it (section 5.7 row 1).

### 4.3 Traversal bounds (S4 `tree`, S5 `du`)

Neither walk uses kernel `walk` alone, following L9b section 5.32 row 12's procedure in the form its
commands can carry: the frame counts every entry it examines (for `tree`, hidden-filtered entries and
`.`/`..` pseudo-entries are not examined and never counted; for `du`, every directory entry read) against
`maxTraversalEntries`, and every recursion level below an operand (operand = level 0) against
`maxTraversalDepth`, charging one work unit per entry in addition to the reads' own work (section 5.7
rows 2-3). A bound failure is `Fail::Mem(MemError::Limit(limits::id_of_index(index)))` with the exceeded
name's index, ends the exec at 126, and writes no stdout of the command (for `tree`, not even the summary;
for `du`, no line of the current operand — lines of earlier operands are already written, as in `ls`).
Entries are judged before depth at each step, as in L9b row 12. `split` has no traversal; its bound is the
input aggregate of section 5.7 row 1.

Work charging follows L9b-1 section 4.1 rule 4 (one unit per 256 bytes acquired, scanned or written,
rounded up, at least one per operand and per output line) and L9b section 5.32 row 3 for the scan work of
S1, S2 and S6 (one unit per `BYTE_CHUNK` piece scanned). `Fail::Work` propagates unchanged.

## 5. Behavioural specification

### 5.0 Conventions

L9b-1 section 5.0 and L9b section 5.0 apply (word, diagnostic, `--help`, unknown option, statuses), with
these additions:

- **Statuses.** 0 success; 1 usage error or at least one failed operand; 126 with the exec ended for a
  limit (section 5.7). No command of this lot has a status 2. `tree` reports a failed operand with 1
  (not `ls`'s 2), and its summary still prints (section 5.4).
- **`--help` is a per-command row.** `od` has none: the word is a dropped dash word (section 5.1). The
  other five answer it wherever the word stands, before any scanning (`ref`, cases `l9c-s2/01`,
  `l9c-s3/01`, `l9c-s4/01`, `l9c-s5/01`, `l9c-s6/01`). Help texts are section 5.9's.
- **Quoting.** Operands inside diagnostics are quoted with ASCII single quotes exactly as the command's
  table shows, operand bytes raw (never a resolved path, except where a section constructs one: `tree
  -f` labels, section 5.4, and every `du` label, section 5.5). The `Inputs` diagnostics of S1 and S2 quote
  the operand as typed because `write_failures` does (section 4.2).
- **Empty operand.** Each command's section states its `''` row from observation; there is no shared rule
  (`od ''` and `strings ''` fail as unreadable, `tree ''` lists the cwd, `du ''` totals the cwd, `file
  ''` names the cwd directory).

### 5.1 `od` (S1)

Usage: `od [OPTION]... [FILE]...`. Dumps the concatenated input as sixteen-byte blocks. There is no
`--help`: `od --help` on empty stdin prints nothing and exits 0, and `od a.txt --help` dumps `a.txt`
(`ref`, case `l9c-s1/01`). The reference parser is a word scan with a dropped-dash defect, specified here
in full because every row of it is observable:

#### 5.1.1 Word scan (`ref`, case `l9c-s1/11`)

The scan walks every word left to right, before and after operands alike; recognised words act wherever
they stand (so `od a.txt -c` dumps characters, case `l9c-s1/09`). A word is classified exactly once:

| Word | Effect |
|---|---|
| `-c` | Appends the character format (section 5.1.2) to the format list, once per occurrence (`-c -c` prints the block twice) |
| `-t` | Consumes the next word as its value, whatever it is (even `-c`, `--` or a file name); with no next word it appends nothing and is otherwise ignored. The value appends a format by section 5.1.2's mapping |
| `-An` | Suppresses the address column and the final line (section 5.1.2) |
| `-A` followed by the word `n` | Consumes both words and suppresses the address as `-An` |
| `-a`, `-b`, `-d`, `-o`, `-s`, `-v`, `-j`, `-N`, `-w`, `-A` (not covered above) | Recognised no-op words: dropped, consuming nothing. A following value word is therefore an operand (`od -j 4 a.txt` fails on operand `4`, case `l9c-s1/11`) |
| Any other word starting with `-` and longer than `-` (`-x`, `--bogus`, `-tx1`, `-Antx1`, `-j4`, `--width=4`) | Silently dropped. Bundles are never scanned letter by letter |
| `-` | The stdin operand (section 5.1.3) |
| Anything else, including `--` handled as a dropped dash word above | A file operand. Note `--` itself starts with `-` and is dropped, never an option terminator: `od -- -c a.txt` still applies `-c` |

No usage error exists in this scan: every failure below is an operand failure.

#### 5.1.2 Formats and rendering (`ref`, cases `l9c-s1/03` to `l9c-s1/08`)

- **Format list.** Each `-c` appends the *character* format. Each `-t` value appends a format by this
  mapping: exactly `x1` → *hex*; exactly `c` → *character*; anything else (`o1`, `d4`, `x2`, `z9`, `-c`
  consumed as a value) → *octal*. The shorthand words `-a -b -d -o -s` append nothing (their historical
  types are not reproduced). If the list is then empty, it behaves as one *octal* format.
- **Blocks.** The input bytes (section 5.1.3) are cut into blocks of 16 bytes. For each block, one line is
  printed per format, in list order, then `\n`. A partial final block prints only its bytes. Repeated
  blocks are never suppressed (`-v` changes nothing, case `l9c-s1/07`).
- **Fields.** One field per byte. The token of a byte is: octal — the byte in octal, no padding inside the
  token (`0` to `377`); hex — the byte in lower-case hex, no padding (`0` to `ff`); character — `\0` for
  0, `\a` `\b` `\t` `\n` `\v` `\f` `\r` for 7, 8, 9, 10, 11, 12, 13, the byte itself for 32 to 126, and
  the three-digit octal otherwise (case `l9c-s1/04` pins all 256 bytes). Each field slot is a space
  followed by the token right-aligned in a field width `W`: `W` is 3 for octal and character, and for hex
  `W` is 2, except 3 when the format list contains a character format anywhere (case `l9c-s1/06` pins the
  widened stride against the single-format stride of case `l9c-s1/05`).
- **Address column.** Unless suppressed, the first format line of a block is prefixed with the block
  offset in octal, zero-padded to 7 digits when it fits (`0000000`) and unpadded beyond, then one space,
  then the field slots (each slot already begins with its own space). Continuation lines take the same
  prefix width in spaces (7 when the offset fits in 7 digits, else as many as the offset has octal
  digits) plus that one space. With the address suppressed there is no prefix at all: lines begin with
  the first slot's space. After the last block, if the input was non-empty and the address is not suppressed, one
  final line prints the total length in octal zero-padded to 7 digits, alone. An empty input prints
  nothing at all, with or without suppression (case `l9c-s1/03`).
- Offsets count from 0 over the whole concatenated stream, not per operand (case `l9c-s1/09`).

#### 5.1.3 Inputs and failures (`ref`, cases `l9c-s1/09`, `l9c-s1/10`)

Inputs are acquired whole through `Inputs` with `Dash::Stdin`, `set_repeat_stdin()` and
`set_stop_on_failure()`, and the aggregate opt-in of section 5.7 row 1: every `-` operand receives the
full stdin again (`od - -` on `AB` dumps `ABAB`), and acquisition stops at the first unreadable operand.
If any operand failed, the command writes that one failure with `write_failures`, writes no stdout at
all — even for operands read successfully before it — and exits 1. A directory operand and an operand
below a file fail with the same `No such file or directory` line (Annex A). With no operand, stdin is the
single input. Output is then rendered whole under rule 5 with the exec output check (`check_out_len` on
the computed length) before the first write.

### 5.2 `strings` (S2)

Usage: `strings [OPTION]... [FILE]...`. Prints each maximal run of printable bytes whose length is at
least the minimum (default 4), one run per line. A byte is printable exactly when it is 9 (tab) or in
32..126 (space to `~`); every other byte, including 11, 12, 13 and 127, ends a run (`ref`, case
`l9c-s2/09`). The scan is a prefix parser, not a bundle scan; its fall-through rows are part of the
behaviour:

#### 5.2.1 Word scan (`ref`, cases `l9c-s2/04`, `l9c-s2/07`, `l9c-s2/08`)

Words are scanned left to right; options and operands may be mixed, and the first `--` ends the scan
(every later word is an operand, case `l9c-s2/06`). Each word starting with `-` (and not `-` alone,
which is the stdin operand) is classified by the first matching row; a usage error writes only to stderr,
touches nothing, and exits 1:

| Word | Effect |
|---|---|
| `--all` (exact) | No-op (the `-a` row below) |
| Any other word starting with `--` | `strings: unrecognized option '<word>'`, 1 — the whole word, `=value` included |
| `-a` (exact) | No-op: the whole input is scanned either way |
| `-n` + attached rest matching `^[0-9]+$` | Minimum from the rest (decimal `u64`, saturating): 0 gives `strings: invalid minimum string length: '<rest>'`, 1 |
| `-n` (exact) | Consumes the next word as the minimum value, read with JS `parseInt(word, 10)` over bytes (skip ASCII whitespace, optional sign, then the maximal digit prefix; `support::parse_js_int`, saturating at `i64::MAX`): no digit after the sign, or a result ≤ 0, gives `strings: invalid minimum string length: '<word>'`, 1. With no next word: `strings: invalid option -- 'n'`, 1 |
| `-t` + one attached character | Radix from that character: `o`, `d`, `x` accepted; anything else `strings: invalid radix: '<rest>'`, 1 |
| `-t` (exact) | Consumes the next word as the radix, accepted only when the whole word is `o`, `d` or `x`, else `strings: invalid radix: '<word>'`, 1. With no next word: `strings: invalid option -- 't'`, 1 |
| `-e` + one attached character | Encoding from that character: `s` and `S` accepted (both a no-op row below); anything else `strings: invalid encoding: '<rest>'`, 1 |
| `-e` (exact) | Consumes the next word, accepted only when it is exactly `s` or `S`, else `strings: invalid encoding: '<word>'`, 1. With no next word: `strings: invalid option -- 'e'`, 1 |
| Any other word starting with `-` | `strings: invalid option -- '<word without its first byte>'`, 1 — the whole remainder is quoted (`-an` reports `'an'`, `-n5x` reports `'n5x'`, `-tzz` reports `'tzz'`) |

A run qualifies when its byte length is at least the minimum integer (`-n 2.5` reads 2 and admits the
2-byte run, case `l9c-s2/04` step 5; `-n 1e1` reads 1). The last `-n`, `-t` and `-e` wins. The encodings
change nothing (single-byte scan in both cases) and `-a`/`--all` change nothing: there is exactly one
scan mode.

#### 5.2.2 Rendering and operands (`ref`, cases `l9c-s2/03`, `l9c-s2/05`, `l9c-s2/06`)

Each qualifying run prints as its raw bytes followed by `\n`. With a radix, each line is prefixed with
the run's starting offset within its own input (offsets restart per operand), in octal, decimal or hex
(lower-case, no leading zeros), right-aligned in width 7 (space-padded on the left, wider when the
offset needs more), then one space. Inputs are acquired through `Inputs` with `Dash::Stdin` (a `-`
operand reads stdin), `set_repeat_stdin()` (every `-` gets the full stdin again, case `l9c-s2/03`
step 5) and `set_stop_on_failure()`, plus the aggregate opt-in of section 5.7 row 1.
Operands are then processed in order: the runs of each acquired input print in order, and at the first
unreadable operand the scan stops (later operands print nothing), the single failure is written with
`write_failures`, and the exit is 1 (`strings a.txt missing bin.dat` prints `a.txt`'s runs only). With no
operand, stdin is the single input. Output length is checked whole before the first write
(`check_out_len`); the diagnostic still prints after the printed runs, because acquisition has already
settled every operand — `write_failures` after the rendered stdout, per L9b-1 rule 6 as narrowed by
section 4.1 for this command.

### 5.3 `split` (S3)

Usage: `split [OPTION]... [FILE [PREFIX]]`. Splits one input into pieces named `PREFIX` + suffix +
additional suffix. Defaults: line mode, 1000 lines per piece, prefix `x`, alphabetic suffix of length 2.

#### 5.3.1 Word scan (`ref`, cases `l9c-s3/07` to `l9c-s3/10`)

Options and operands may be mixed; the first `--` ends the scan. The short-option parser is
prefix-based, never bundle-scanning (`split -dl2` reports `invalid option -- 'dl2'`, Annex A). A word
starting with `-` (not `-` alone) is classified by the first matching row; a usage error writes only to
stderr, creates nothing, and exits 1:

| Word | Effect |
|---|---|
| `-d` (exact) | Numeric suffixes (section 5.3.2) |
| `-l`, `-n` or `-a` + attached rest matching `^[0-9]+$` | Value from the rest (saturating decimal `u64`): 0 gives that option's failure text below quoting the rest, 1 |
| `-l`, `-n` or `-a` (exact) | Consumes the next word as the value (even `-1`-shaped, Annex A) and reads it as a JS `Number` that must be an integer ≥ 1 (saturating): NaN, a fraction or a value ≤ 0 gives that option's failure text quoting the word, 1. With no next word: `split: invalid option -- '<letter>'`, 1 |
| `-b` + attached rest, or `-b` (exact) with the next word | Value read by the `-b` grammar of the table below; `-b` exact with no next word: `split: invalid option -- 'b'`, 1 (Annex A) |
| `--numeric-suffixes` (exact) | As `-d` |
| `--additional-suffix=WORD`, or `--additional-suffix` with a next word | Additional suffix (section 5.3.2); with neither: `split: unrecognized option '--additional-suffix'`, 1 |
| Any other word starting with `--` | `split: unrecognized option '<word>'`, 1, `=value` included (`--lines=2`, `--bytes=4`, `--verbose` all fail this way) |
| Any other word starting with `-` | `split: invalid option -- '<word without its first byte>'`, 1, the whole remainder quoted (`-x`, `-e`, `-dl2`, `-n2x`, `-ld`) |

| Option | Failure text |
|---|---|
| `-l` | `split: invalid number of lines: '<word>'` |
| `-b` | `split: invalid number of bytes: '<word>'` — grammar `^[0-9]+[kKmMgGtT]?[bB]?$`, numeric part ≥ 1, multipliers 1024^1..4 for `K M G T` (either case; a trailing `b`/`B` alone multiplies by 1), saturating (case `l9c-s3/05`) |
| `-n` | `split: invalid number of chunks: '<word>'` (no `l/` or `r/` forms) |
| `-a` | `split: invalid suffix length: '<word>'` (no upper bound probed; 999 works, case `l9c-s3/07`) |

The fractional-spelling rows of the strict-integer reading (`-l 2.5` failing) and the attached-zero rows
are `unverified` (section 9.3): every recorded row above (`abc`, `0`, `-1`, `2x` separate; digit and
fall-through attached; missing-value letters) is `ref`, and the builder pins the unverified rows by
direct test under the amendment route of section 3. Modes `-l`, `-b`, `-n` share one mode variable:
the last of the three on the command line wins outright (case `l9c-s3/10`); the other two keep no effect.

#### 5.3.2 Operands, pieces and writes (`ref`, cases `l9c-s3/03` to `l9c-s3/08`)

At most two operands: the input `FILE` and the prefix `PREFIX`. A third word is
`split: extra operand '<word>'`, 1, before anything is read or written. With no `FILE`, stdin is the
input; `-` as `FILE` also reads stdin (once). With no `PREFIX`, it is `x`. The single input is acquired
whole through `Inputs` (aggregate opt-in, section 5.7 row 1); an unreadable input is the `write_failures`
line `split: <operand>: No such file or directory`, 1, and no piece is created — a directory operand
included. Pieces are cut from the whole content by mode:

- **Lines** (`-l N`): groups of `N` newline-terminated lines; a final unterminated line belongs to the
  last piece byte for byte; pieces keep their `\n`s. Empty input makes no piece.
- **Bytes** (`-b S`): consecutive runs of `S` bytes; the last piece holds the remainder. Empty input
  makes no piece.
- **Chunks** (`-n N`): byte partition — piece size `ceil(len / N)`, pieces of that size in order (the
  last may be short); when `N` exceeds the length, the size is 1 and there are `len` pieces (case
  `l9c-s3/06`). Empty input makes no piece.

Piece names are `PREFIX` + suffix + additional suffix, where the suffix counts pieces from 0: alphabetic
by default (base 26, `a` = 0, most significant digit first, zero-padded a's to the `-a` length; length
26^a capacity), numeric with `-d` or `--numeric-suffixes` (decimal from 0, zero-padded to the `-a`
length; capacity 10^a). The piece count is computed before the first write: when it exceeds the capacity,
the command writes `split: output file suffixes exhausted at <capacity> files` to stderr, creates
nothing, and exits 1 (case `l9c-s3/07`; the capacity is computed with saturation, so `-a 999` never
exhausts). Otherwise pieces are written in order with `write_all(path, bytes, append = false,
auto_parents = true, mode = None)`: missing parent directories of a slashed prefix are created (case
`l9c-s3/08`), and a prefix naming an existing file's subtree succeeds through the VFS literal-key map
exactly as `cp` writes do (Annex A) — no write diagnostic is reachable that way. A volume-full failure
mid-split is `fs_err::fail_of` (`Code::NoSpace` → `Fail::Mem`, exec ends; pieces already written stay);
any other write failure text is `unverified` (section 9.3) because no probe in this lot reached one
through the only writer available. Created pieces carry mode `0o644` (the VFS write default, snapshots
pin 420). Nothing is written to stdout by a successful `split`. Exit 0 on success.

### 5.4 `tree` (S4)

Usage: `tree [OPTION]... [DIRECTORY]...`. Prints each operand as a root line, its entries in a
`|-- `/`` `-- `` outline, and one summary line at the end. With no operand the root is `.`.

#### 5.4.1 Word scan (`ref`, cases `l9c-s4/05`, `l9c-s4/09`)

The scan permutes: it walks every word, options act wherever they stand (`tree d -a` lists hidden
entries), and the first `--` ends it (later words are operands). Short words are bundles scanned letter
by letter (`-adf` works); a letter that takes a value takes the rest of its word (`-L2`, `-L=2` reads
`=2`) or the next word. A usage error writes only to stderr and exits 1, before any output:

| Word | Effect |
|---|---|
| `-a` | Include hidden entries (names starting with `.`); without it they are neither printed nor counted, and their subtrees are not entered. An explicitly named hidden operand still lists (`tree d/.hd` without `-a`) |
| `-d` | Directories only: file entries are neither printed nor counted, and the summary drops its file clause |
| `-f` | Full-path entry labels (section 5.4.3) |
| `-L LEVEL` | Depth limit by section 5.4.2's reading; missing value: `tree: option requires an argument -- 'L'`, 1 |
| Any other short letter `X` | `tree: invalid option -- 'X'`, 1, with `X` one UTF-8 scalar (L9b-1 section 4.1 rule 7) |
| Any other word starting with `--` | `tree: unrecognized option '<word>'`, 1 |

`-L` values are read with JS `parseInt(word, 10)` (`support::parse_js_int`, saturated): decimal digits
after optional leading whitespace and sign (`2x` → 2, `1.5` → 1, `0x2` → 0, `+2` → 2). When the parse
finds no digit the limit is 1; when it finds a number the limit is that number (0 and negative limits
print the root alone). The last `-L` wins.

#### 5.4.2 Walk, order and counts (`ref`, cases `l9c-s4/03` to `l9c-s4/08`, `l9c-s4/10`)

Operands are processed in word order; a missing operand defaults to `.` only when there are no operands
at all. For each operand, `stat(operand, follow = true)` decides the root kind: a failure (missing,
dangling link, an operand below a file) records the diagnostic `tree: <operand>: No such file or
directory` whatever the `Code`, counts nothing, and the walk continues with the next operand. A file
root (including a symlink to a file) prints the operand as its root line and counts 1 file. A directory
root (a symlink to a directory is followed and descended, its root line staying the operand as typed)
prints the operand verbatim as the root line — `d/`, `d/sub/..`, `` (empty operand: the cwd, root line
empty) — then its entries recursively:

- Entries of a directory come from `read_dir(path, plus = false)` on the followed path, filtered by the
  hidden rule, then sorted by the name order below. Directory entries are descended (subject to `-L` and
  `-d`'s file filter); every other entry kind — regular file, symlink to a file or directory, dangling
  link — is a leaf counted as a file and never descended. The walk never follows a link below a root, so
  link loops cannot occur.
- Depth: the root is level 0; its entries are level 1. An entry at a level above the `-L` limit is
  neither printed nor counted, and a directory at the limit is not descended. With no `-L`, no limit.
- **Name order.** Entries sort by this comparator on their raw name bytes, decoded as UTF-8 scalars (an
  invalid byte is a punctuation-class scalar of its byte value, `unverified`): primary key per scalar is
  (rank, folded value) — rank 0 for a scalar that is not a letter or ASCII digit, rank 1 for an ASCII
  digit (value the digit), rank 2 for a letter (value: ASCII letters lower-cased; Latin-1 supplement
  letters folded to their base letter — `À-Å`→`a`, `È-Ë`→`e`, `Ì-Ï`→`i`, `Ò-Ö`→`o`, `Ù-Ü`→`u`,
  `Ý`/`ÿ`→`y`, `Ñ`→`n`, `Ç`→`c`, and their lower-case forms likewise; any other scalar lower-cased by
  `char::to_lowercase`, first scalar of the mapping). Scalars compare rank first, then value; a strict
  prefix sorts first. On a primary tie, compare per-scalar ranks: ASCII lower-case, digit or
  punctuation 0; ASCII upper-case 1; non-ASCII 2; then the raw name bytes. Case `l9c-s4/07` pins `_u`
  before `10`, `Ä.txt` before `a2.txt`, the `ab/aB/Ab/AB` order and `z.txt` before `Z.txt`. Scripts
  beyond Latin-1 (their foldings, ligatures such as `ﬀ`) are `unverified` (section 9.3).
- **Counts.** One directory count and one file count accumulate over the whole invocation (all operands,
  after the `-L`/`-d`/hidden filters; roots that are directories do not themselves count, file roots
  count 1 file). The summary is `\n<count>` + ` directory`/` directories` + (`, <count> file`/
  ` files` unless `-d`) + `\n`, always printed once at the end — even when every operand failed (then it
  is `\n0 directories, 0 files\n`) — with singular exactly for 1. Diagnostics go to stderr after the
  stdout, in operand order. Exit is 1 when any operand failed, else 0. Traversal bounds and work follow
  section 4.3, judged with the whole output withheld: the frame renders the whole stdout (roots, outlines,
  summary) before its first write, so a bound failure writes nothing.
- Glyphs: a non-last entry is `|-- <label>`, the last is `` `-- <label> ``; the child prefix is `|   `
  under a non-last entry and four spaces under a last one. Root lines carry no glyph.

#### 5.4.3 Full paths (`-f`, `ref`, case `l9c-s4/06`)

With `-f`, an entry label is the resolved operand path joined with the entry's path below the root:
the base is `ctx.vfs().resolve(cwd, operand)` (lexical absolutisation, the final component's link not
followed — a symlink root's children read `/home/user/dirlink/a.txt`, case `l9c-s4/08`), then `/` plus
the slash-joined entry names from the root down. The root line itself stays the operand as typed, and a
file root prints the operand as typed (never the resolved path). Without `-f`, labels are entry names
only.

### 5.5 `du` (S5)

Usage: `du [OPTION]... [FILE]...`. Prints one `<count>\t<label>\n` line per directory (post-order:
children before their parent), plus file lines under `-a`, plus a `total` line under `-c`. With no
operand the root is `.`.

#### 5.5.1 Word scan (`ref`, cases `l9c-s5/01`, `l9c-s5/06`, `l9c-s5/10`)

The scan permutes like `tree`'s (options after operands act; first `--` ends it) and short words are
bundles scanned letter by letter. A usage error writes only to stderr, exits 1, and prints nothing:

| Word | Effect |
|---|---|
| `-a` | Also print file lines (section 5.5.2) |
| `-h` | Human-readable counts (section 5.5.3) |
| `-s` | Summarize: one line per directory operand (section 5.5.2) |
| `-c` | Grand total line after all operands (section 5.5.2) |
| `--max-depth=N` or `--max-depth N` | Depth filter (section 5.5.2), value read with JS `parseInt(word, 10)` (`support::parse_js_int`): no digit → prints nothing at all for directory lines (exit stays 0); a number `N` filters as below. Attached rest (after `=`) or the next word is the value; with neither: `du: option '--max-depth' requires an argument`, 1 |
| Any other short letter `X` | `du: invalid option -- 'X'`, 1, one UTF-8 scalar (L9b-1 rule 7) |
| Any other word starting with `--` | `du: unrecognized option '<word>'`, 1 |

#### 5.5.2 Counting, labels and lines (`ref`, cases `l9c-s5/03` to `l9c-s5/06`, `l9c-s5/08`, `l9c-s5/09`)

- **Bytes.** Each visited node contributes a byte size: a regular file its `Stat.size`; a symlink its
  own stored target length (the `Stat.size` of its `lstat` — never its target's size, and a symlink is
  never descended, operand or entry); a directory 0 of its own. Hard links contribute per path (no
  inode de-duplication). A node's *total* is the sum over its subtree. Every printed count derives from
  a total `B` bytes: without `-h`, `max(1, ceil(B / 1024))`; with `-h`, section 5.5.3 applied to `B`
  itself (an empty file reads `1` plain and `0` human, Annex A). The walk reads each directory once with
  `read_dir(path, plus = true)` (`EntriesPlus`: name and `Stat` per entry) and processes entries in the
  returned order, which is byte-lexicographic by name within a directory (the VFS key order; case
  `l9c-s5/09` pins the order). Hidden entries are ordinary entries for `du` (no filter exists).
- **Labels.** A directory line's label is built by string joins from the operand as typed: the root
  label is the operand itself; a child's label is `parent + "/" + name`, except under the root `.`
  (operand exactly `.`, or the implicit default), whose children are labelled by their bare name (`du
  .` prints `d/sub`, never `./d/sub`). Nothing is normalised: `du d/` prints `d//sub`, `du
  d/sub/..` prints `d/sub/../sub`, `du ''` (the cwd) prints `/d/sub` and an empty root label, `du
  /home/user/d` prints absolute labels (case `l9c-s5/08`). File lines under `-a` use the same join.
- **Lines.** Without `-s`: for each operand, its directory subtree prints post-order (a directory's line
  after all its descendants'); under `-a`, file lines (and symlink lines) print for every non-directory
  entry, in the same traversal (a file line appears at its entry position, before its parent directory's
  line). A file operand prints its own line (with or without `-a`). `--max-depth=N` (numeric `N`)
  suppresses *directory* lines deeper than `N` below their operand (operand = depth 0) but never
  suppresses file lines under `-a`, whose ancestor directory lines may therefore be missing while the
  files still print (case `l9c-s5/06` steps 7-8); with a non-numeric value every directory line is
  suppressed and file lines under `-a` still print. The traversal itself always descends fully.
- **`-s`.** Only the total line of each *directory* operand prints. A file operand prints nothing under
  `-s` (with or without `-a`) but its bytes still add to a `-c` total. `--max-depth` does not suppress
  the `-s` line of its operand at depth 0 (a negative or non-numeric depth does: `unverified`, section
  9.3).
- **`-c`.** After all operands, one line `<count>\ttotal` prints, its byte total being the sum of the
  operand totals that were read successfully (each operand once, whatever `-s`/`-a` printed), formatted
  like any count — so `-c` over only a missing operand prints `1\ttotal` (the `max(1, …)` floor over a
  zero sum). The label is the word `total` in all modes.
- **Failures.** Each operand is first `stat(operand, follow = true)`: when that fails (missing, a
  dangling symlink, an operand below a file) the operand is diagnosed `du: cannot access '<operand>':
  <reason>` through `fs_err::diag` (verb `access`) with the failure's `Code`, contributes nothing, and
  the remaining operands still run. When it succeeds, the operand walks as a directory only when its
  unfollowed kind is also a directory; a symlink operand (to a file or a directory) is a leaf counted at
  its `lstat` size. Exit 1 if any operand failed. A directory that cannot be read mid-walk is diagnosed the same way with its label and treated
  as a leaf of its own size. Diagnostics print after the stdout, in operand order. Lines of completed
  operands are written as the walk proceeds (the frame is resumable per operand); a traversal-bound
  failure (section 4.3) ends the exec with no line for the operand in progress.
- No operands at all behaves as the single operand `.`. Stdin is never read (`du -` is a file operand
  named `-` and fails as above).

#### 5.5.3 Human format (`ref`, case `l9c-s5/07`)

For a byte total `B`: while `B ≥ 1024` and the unit is below the last of `K M G T P E`, divide by 1024
keeping the integer remainder path exact. Below 1024 the count is `B` in decimal with no unit. At or
above, the count is the value in the chosen unit with exactly one decimal digit, JS `toFixed(1)`
semantics (round half up on the exact rational: tenths = `floor((20·B + unit) / (2·unit))` in integer
arithmetic on the pre-division total, then `<tenths/10>.<tenths%10><unit>`; 1280 → `1.3K`, 2304 →
`2.3K`, 1048575 → `1024.0K` — the unit is chosen by magnitude before rounding, never promoted after).
Units above `M` cannot be fixtured in a case file of sane size; their rows (same algorithm) are
`unverified` (section 9.3).

### 5.6 `file` (S6)

Usage: `file [OPTION]... FILE...`. Prints one classification line per operand. With no operand it
prints `Usage: file [-bLi] FILE...\n` to stderr and exits 1 (the only usage line of this lot; it is not
the help text).

#### 5.6.1 Word scan (`ref`, cases `l9c-s6/01`, `l9c-s6/11`)

The scan permutes and short words are bundles (`file a.txt -b` is brief, Annex A; `-bi` works). A scan
failure exits 1 with no stdout:

| Word | Effect |
|---|---|
| `-b`, `--brief` | Suppress the `<operand>: ` prefix (and, on a failure line, the whole `cannot open (…)` tail: `file -b missing` prints `cannot open`) |
| `-i`, `--mime`, `--mime-type` | Print the MIME string of section 5.6.3 instead of the description |
| `-L`, `--dereference` | Follow a final symlink (section 5.6.2) |
| Any other short letter `X` | `file: invalid option -- 'X'`, 1 |
| Any other word starting with `--` (including `--mime-encoding` and `--mime-type=x`) | `file: unrecognized option '<word>'`, 1 |

The first `--` ends the scan. `-` is an ordinary operand (a file named `-`; stdin is never read).

#### 5.6.2 Per-operand pipeline (`ref`, cases `l9c-s6/09`, `l9c-s6/10`)

Operands are processed in order, one line each on **stdout** (interleaved in operand order; this command
has no stderr diagnostics after the scan). The frame buffers the whole stdout and checks its length
before writing (section 4.1). For each operand:

1. `stat(operand, follow = -L)`. On failure, the line is `<operand>: cannot open (<reason>)` with
   `reason` from `fs_err::reason` of the `Code` (only `No such file or directory` is case-pinned), or
   bare `cannot open` under `-b`; the operand counts as failed.
2. A followed kind of `Symlink` (reachable only without `-L`): `read_link(operand)`; the description is
   `symbolic link to <target bytes as stored>` and the MIME is `inode/symlink`. A dangling link
   classifies the same way; with `-L` it failed step 1.
3. Kind `Dir` (the empty operand resolves to the cwd directory): `directory` / `inode/directory`.
4. Kind `File`: read the whole content with `read_all(operand, max)` where `max` is the section 5.7
   row 4 bound (a `TooLarge` answer maps to the step-1 cannot-open line with reason `File too large` —
   the mechanism is stated there, the text is the `fs_err` reason word). Then classify by content in
   this order: empty (section 5.6.3), the magic table (section 5.6.5, first matching row), the shebang
   rule (section 5.6.4), else text (section 5.6.3).

Exit is 1 when any operand produced a cannot-open line, else 0. The line is `<operand>: <text>\n`, or
`<text>\n` under `-b`; `<operand>` is the word as typed.

#### 5.6.3 Text and empty classification (`ref`, case `l9c-s6/03`)

An empty content is `empty` / `inode/x-empty`. Otherwise, when no magic row and no shebang matches: if
any byte of the whole content is ≥ 128 the base text is `UTF-8 Unicode text` with MIME
`text/plain; charset=utf-8`, else `ASCII text` with MIME `text/plain` (validity of UTF-8 is never
checked — a lone `0xff` byte reads UTF-8, and the 5001st byte decides, case `l9c-s6/03`). The
description gains `, with CRLF line terminators` when the content contains `\r\n`, else `, with CR line
terminators` when it contains `\r`; the MIME never changes. No other suffix exists (no "no line
terminators" form).

#### 5.6.4 Shebang classification (`ref`, case `l9c-s6/07`)

When the content starts with `#!`, the interpreter is read from the first line: skip `#!`, skip leading
spaces and tabs, take the first whitespace-delimited token, and take its last `/`-component as the
interpreter word. When that word is exactly `env`, skip following tokens that start with `-` or contain
`=` and take the next token's last component instead (no such token: the generic row). Matching, in
order: starts with `python` → `Python script` / `text/x-python`; starts with `node` or equals `deno` →
`JavaScript script` / `text/javascript`; starts with `ruby` → `Ruby script` / `text/x-ruby`; starts
with `perl` → `Perl script` / `text/x-perl`; starts with `bash` → `Bourne-Again shell script` /
`text/x-shellscript`; ends with `sh` → `POSIX shell script` / `text/x-shellscript`; otherwise generic.
Every shebang description appends `, ASCII text executable` (the mode of the file is never consulted:
a script-shaped file at mode `0o644` and an executable plain text file both keep their content's
reading). The generic row is `script, ASCII text executable` / `text/plain` (`php` and `awk` land here).


#### 5.6.5 Magic table (`ref`, cases `l9c-s6/04` to `l9c-s6/06`, `l9c-s6/08`)

Rows are checked in this order against the whole content; the first match wins. "Prefix" rows need the
content to be at least as long as the pattern; shorter contents fall through (the minimum-length rows of
cases `l9c-s6/04` pin `elf3`, `gz2`, `jpg2`, `pk2`). Offsets are from byte 0. Anything not listed — TIFF,
JSON, SVG, Mach-O 32-bit magics, `PK\x01\x02` — does not match (section 9.2); its boundary rows are
`unverified` in section 9.3 (bzip2's digit, PE's two-byte minimum, the lower-case doctype prefix, the
HTML/XML leading-whitespace set).

| Match | Description | MIME |
|---|---|---|
| `7f 45 4c 46` at 0 | `ELF executable` | `application/x-elf` |
| `1f 8b 08` at 0 | `gzip compressed data` | `application/gzip` |
| `%PDF-` at 0 | `PDF document` | `application/pdf` |
| `50 4b 03 04` or `50 4b 05 06` at 0 | `Zip archive data` | `application/zip` |
| `ff d8 ff` at 0 | `JPEG image data` | `image/jpeg` |
| `89 50 4e 47 0d 0a 1a 0a` at 0 and `IHDR` at 12 | `PNG image data` | `image/png` |
| `GIF87a` or `GIF89a` at 0 | `GIF image data` | `image/gif` |
| `BM` at 0 | `PC bitmap` | `image/bmp` |
| `ff 0a` at 0 | `JPEG XL image` | `image/jxl` |
| `fe ed fa cf` or `cf fa ed fe` at 0 | `Mach-O binary` | `application/x-mach-binary` |
| `ca fe ba be` at 0 | `Java class file` | `application/java-vm` |
| `ustar` at 257 | `POSIX tar archive` | `application/x-tar` |
| `BZh` at 0 | `bzip2 compressed data` | `application/x-bzip2` |
| `fd 37 7a 58 5a 00` at 0 | `XZ compressed data` | `application/x-xz` |
| `52 61 72 21 1a 07` at 0 | `RAR archive data` | `application/x-rar-compressed` |
| `37 7a bc af 27 1c` at 0 | `7-zip archive data` | `application/x-7z-compressed` |
| `MZ` at 0 | `PE32 executable` | `application/x-msdownload` |
| `00 61 73 6d` at 0 | `WebAssembly (wasm) binary module` | `application/wasm` |
| `ID3` at 0 and length ≥ 10 | `Audio file with ID3` | `audio/mpeg` |
| `ff` at 0, `(b1 & 0xe0) == 0xe0`, layer bits `((b1 >> 1) & 3) == 1`, version bits `((b1 >> 3) & 3) != 0` | `Audio file with ID3` | `audio/mpeg` |
| `ff` at 0 and `(b1 & 0xf6) == 0xf0` | `AAC audio` | `audio/aac` |
| `ff` at 0, `(b1 & 0xe0) == 0xe0`, version bits `!= 0`, not matched above | `MPEG audio` | `audio/mpeg` |
| `ftyp` at 4 | `ISO Media, MPEG-4` | `video/mp4` |
| `MThd` at 0 | `MIDI audio` | `audio/midi` |
| `RIFF` at 0, `WAVE` at 8 | `RIFF (little-endian) data, WAVE audio` | `audio/wav` |
| `RIFF` at 0, `WEBP` at 8 | `WebP image data` | `image/webp` |
| `RIFF` at 0, `AVI ` at 8 | `RIFF (little-endian) data, AVI` | `video/vnd.avi` |
| `RIFF` at 0 (any other form at 8) | `RIFF (little-endian) data, <form bytes 8..12, trailing spaces stripped>` | `application/octet-stream` (`unverified`, section 9.3) |
| `SQLite format 3\0` at 0 | `SQLite 3.x database` | `application/x-sqlite3` |
| `%!PS` at 0 | `PostScript` | `application/postscript` |
| `{\rtf` at 0 | `RTF data` | `application/rtf` |
| After leading ASCII whitespace (space, tab, CR, LF): `<!DOCTYPE html`, `<html` or `<HTML` | `HTML document` | `text/html` |
| After the same skip: `<?xml` | `XML document` | `application/xml` |

The MP3 rows are the observed boundary for the probed second bytes (`f1` AAC, `f2 f3 fa fb` Layer III,
`f5 fe` generic MPEG, `e0` nothing); other second bytes follow the bit rules as written (`unverified`
for unprobed values, section 9.3).

### 5.7 Limits (each: ends the exec, exit code 126, nothing of the command's stdout is written unless the row says so)

| # | Scope | Text and trigger (with `N` the profile value of the limit named) | Mechanism |
|---|---|---|---|
| 1 | Whole input of S1 `od`, S2 `strings`, S3 `split` | `bash: <cmd>: aggregate input size limit exceeded (N bytes)` with N = `maxInputBytes`, hit when the operands read so far plus the next one exceed it (`sandbox` row `S-L9c-1`; the reference trees in cases `l9c-s1/13`, `l9c-s2/11`, `l9c-s3/12` ignore the limit and record the unbounded answers) | `support::Inputs` with `set_aggregate(0)` (L9b-1 section 5.2, L9b section 5.32 row 1) |
| 2 | Traversal of S4 `tree`, S5 `du` | The pilot's traversal failure for the exceeded name (`maxTraversalEntries` or `maxTraversalDepth`); for `tree` no stdout at all, for `du` no line of the operand in progress (earlier operands' lines stand) | Section 4.3 counters; `Fail::Mem(MemError::Limit(...))` (row `S-L9c-2`; cases `l9c-s4/12`, `l9c-s5/12`) |
| 3 | Work units | The existing `Fail::Work` text (L9b-1 section 4.1 rule 4, section 4.3) | `ctx.charge_work` |
| 4 | Per-operand read of S6 `file` | Content longer than `maxInputBytes` reads as the cannot-open line `<operand>: cannot open (File too large)` on stdout, exit 1 for that operand (row `S-L9c-3`); no case fixtures a file this large, pinned by direct test at build | `VfsAccess::read_all(operand, maxInputBytes)`; `Code::TooLarge` → cannot-open line, never `Fail` |
| 5 | Computed output | No command of this lot adds a command output cap. A computed stdout is checked with `ctx.fiber.out_len_ok(total)` before its first write (rule 5) and the channel then bounds it | `Fail::Output` (existing text, L9b section 5.32 row 2) |
| 6 | String length of an evaluated expression | As on `main` | Kernel (`Fail::StringLength`), unchanged |

### 5.8 Coverage

The hit rule is L9b-1 section 5.8 unchanged (the VM dispatch emits `cmd:<name>` and, per executed simple
command, one `cmd:flag:<name>:<flag>` per exact flag word found in its words). Each command table below
is the `SPEC.flags` array, in its stored order (counted in section 2.2). It was fixed behaviourally:
each listed word as an exact word hits in the reference (case `02-coverage` of each slice), and the
words the reference accepts but does not register — `od`'s `-a -b -d -o -s -v -w -j`, `split`'s
`--additional-suffix`, `du`'s `--max-depth` — deliberately have no entry, exactly as `cat`'s `-E`/`-T`
have none in L9b.

- S1: `od &["-c", "-t", "-A", "-N"]`
- S2: `strings &["-a", "-n", "-t", "-e"]`
- S3: `split &["-l", "-b", "-n", "-d", "-a"]`
- S4: `tree &["-a", "-d", "-L", "-f"]`
- S5: `du &["-a", "-h", "-s", "-c"]`
- S6: `file &["-b", "-i", "-L"]`

### 5.9 `--help` texts

The texts below are exact (each recorded byte for byte from the reference, case `01-help` of its
slice). Each is the content of its command file's `const HELP: &str` (section 4.1) — `SPEC` has no
`help` field — printed with status 0 through `support::help` when the `--help` row of its command
applies. `od` defines no `HELP` and never prints one (section 5.1); no other command native to
this lot is without help. Note that the `strings` text documents encodings and a minimum the
scan rows of section 5.2.1 govern, and the `split` text documents `-n` as equal-sized files:
the help is data, the sections above are the behaviour.

`strings`:

```
strings - print the sequences of printable characters in files

Usage: strings [OPTION]... [FILE]...

Description:
  For each FILE, print the printable character sequences that are at least MIN characters long. If no FILE is specified, standard input is read.

Options:
  -n MIN       Print sequences of at least MIN characters (default: 4)
  -t FORMAT    Print offset before each string (o=octal, x=hex, d=decimal)
  -a           Scan the entire file (default behavior)
  -e ENCODING  Select character encoding (s=7-bit, S=8-bit)

Examples:
  strings file.bin          # Extract strings (min 4 chars)
  strings -n 8 file.bin     # Extract strings (min 8 chars)
  strings -t x file.bin     # Show hex offset
  echo 'hello' | strings    # Read from stdin
```

`split`:

```
split - split a file into pieces

Usage: split [OPTION]... [FILE [PREFIX]]

Description:
  Output pieces of FILE to PREFIXaa, PREFIXab, ...; default size is 1000 lines, and default PREFIX is 'x'.

Options:
  -l N         Put N lines per output file
  -b SIZE      Put SIZE bytes per output file (K, M, G suffixes)
  -n CHUNKS    Split into CHUNKS equal-sized files
  -d           Use numeric suffixes (00, 01, ...) instead of alphabetic
  -a LENGTH    Use suffixes of length LENGTH (default: 2)
  --additional-suffix=SUFFIX  Append SUFFIX to file names

Examples:
  split -l 100 file.txt        # Split into 100-line chunks
  split -b 1M file.bin         # Split into 1MB chunks
  split -n 5 file.txt          # Split into 5 equal parts
  split -d file.txt part_      # part_00, part_01, ...
  split -a 3 -d file.txt x     # x000, x001, ...
```

`tree`:

```
tree - list contents of directories in a tree-like format

Usage: tree [OPTION]... [DIRECTORY]...

Options:
  -a          include hidden files
  -d          list directories only
  -L LEVEL    limit depth of directory tree
  -f          print full path prefix for each file
      --help  display this help and exit
```

`du`:

```
du - estimate file space usage

Usage: du [OPTION]... [FILE]...

Options:
  -a          write counts for all files, not just directories
  -h          print sizes in human readable format
  -s          display only a total for each argument
  -c          produce a grand total
  --max-depth=N  print total for directory only if N or fewer levels deep
      --help  display this help and exit
```

`file`:

```
file - determine file type

Usage: file [OPTION]... FILE...

Options:
  -b, --brief          do not prepend filenames to output
  -i, --mime           output MIME type strings
  -L, --dereference    follow symlinks
      --help           display this help and exit
```

## 6. Oracle cases

The cases below are committed with this spec, recorded against `just-bash@3.6.0` by the adapter
command of Annex A (three runs per case, unstable cases rejected by the recorder). Group A is
strict (empty diff, no local key); the limits cases of section 5.7 rows 1-2 record the unbounded
reference answer, are keyed in the slice's local map by `S-L9c-<n>`, and are proved by the
direct `limitName` assertions of section 7 gate 4. Case ids are `l9c-s<n>/NN-<slug>`.

### 6.0 Case-design rules (binding on every list below)

1. A case never compares a reference "now", a minted name, an inode number or a host effect
   against a literal: every byte count in `du` and `tree` cases comes from fixture files, and
   `split` piece lists are read back in-step (`ls`, `cat`, `wc`) and in the final `fs` diff.
2. Scripts use only what is on `main` (`cat head tail wc ls ln mkdir` and the shell builtins)
   plus the slice's own command. No case uses another slice's command, so every slice builds
   and replays from `main` alone (section 2.3 item 3).
3. Binary fixtures are `{"base64": …}` values and text fixtures plain strings (section 6 of
   L10a's case format): non-ASCII text in `file` cases is base64, never a JSON string, so the
   oracle VFS receives the exact bytes the spec rows quantify over.
4. Each slice opens with `01-help` and a `02-coverage` case with `"capture": { "coverage": true }`
   whose steps use each flag of section 5.8 once as that exact word.
5. The limits cases (`l9c-s1/13`, `l9c-s2/11`, `l9c-s3/12` keyed `S-L9c-1`; `l9c-s4/12`,
   `l9c-s5/12` keyed `S-L9c-2`) are the only excluded cases: the local map entry suppresses only
   the strict diff, and gate 4's direct assertions are their whole proof, negative control
   included (strict replay with the key removed fails on those steps only).

### 6.1 Slice S1 `od` (13 cases)

Shared files (a case adds what it names): `a.txt` ("Hello\nWorld\n"), `bin.dat` (bytes 00 01 02 09 0a 0d 20 21 41 5c 7e 7f 80 ff), `all.dat` (bytes 0-255), `rep.dat` (48 times `A`, newline), `e.txt` (empty), `long.txt` (63 characters and newline), `d/k.txt`.

| Id | What (steps in order) |
|---|---|
| 01-help | od has no help text; --help is a dropped word |
| 02-coverage | exact flag words of section 5.33 for S1 |
| 03-od-default | default octal dump, empty input, stdin, 16-byte lines |
| 04-od-char | character formats -c and -t c over text and all byte values |
| 05-od-hex | hex format -t x1 alone and with -An |
| 06-od-formats-multi | several formats print one line each per block, in order |
| 07-od-shorthand-drops | shorthand words -a -b -d -o -s -v add no format; -c dominates shorthand |
| 08-od-address | address column: -An and -A n suppress it and the final line; other -A words dropped |
| 09-od-operands | files concatenate as one stream; dash is stdin in place, repeated dash repeats stdin |
| 10-od-missing | first unreadable operand cancels all output with one diagnostic |
| 11-od-scan-drops | unknown dash words are silently dropped; -t consumes the next word; width and skip words take no value |
| 12-od-pipeline | od as a pipeline stage |
| 13-od-limits | aggregate input limit (sandbox row S-L9c-2) |

### 6.2 Slice S2 `strings` (11 cases)

Shared files: `a.txt` (lines with short and long words), `bin.dat` (runs abc / abcd / hello world / xy / longer-string-here / last-no-nul separated by bytes 0-10), `print.dat` (bytes 0-159 then 09 0b 0c 0d 1f 20 21 7e 7f c8 c9), `e.txt` (empty), `d/k.txt`.

| Id | What (steps in order) |
|---|---|
| 01-help | strings help text and the -h rejection |
| 02-coverage | exact flag words of section 5.33 for S2 |
| 03-strings-basic | runs of at least 4 printable bytes from files and stdin |
| 04-strings-min | minimum length -n in separate, attached and numeric forms |
| 05-strings-radix | offset radices -t o d x, attached and separate; offsets restart per file |
| 06-strings-operands | operands in order; the first unreadable one stops the scan after earlier output |
| 07-strings-scan | option scan errors: invalid option, invalid radix, encoding and minimum forms |
| 08-strings-encoding | encodings s and S and the -a/--all no-op words |
| 09-strings-printable | printable bytes are tab and 0x20-0x7e |
| 10-strings-pipeline | strings as a pipeline stage |
| 11-strings-limits | aggregate input limit (sandbox row S-L9c-2) |

### 6.3 Slice S3 `split` (12 cases)

Shared files: `lines.txt` (l1..l5), `nonl.txt` (l1, l2, l3 unterminated), `small.dat` (6 bytes), `bin.dat` (bytes 0-19), `big.dat` (3000 times `A`), `many.txt` (30 numbered lines), `e.txt` (empty), `d/k.txt`.

| Id | What (steps in order) |
|---|---|
| 01-help | split help text and the -h rejection |
| 02-coverage | exact flag words of section 5.33 for S3 |
| 03-split-default | default 1000 lines with prefix x; unterminated last line; empty input creates nothing |
| 04-split-lines | line mode -l separate and attached |
| 05-split-bytes | byte mode -b with plain and suffixed sizes |
| 06-split-chunks | chunk mode -n partitions the byte count as evenly as ceil allows |
| 07-split-suffixes | alphabetic and numeric suffixes, widths, additional suffix, exhaustion |
| 08-split-operands | stdin by default and by dash, positional prefix, paths in the prefix, operand errors |
| 09-split-scan | option and value errors write nothing |
| 10-split-mode-last | the last of -l -b -n wins |
| 11-split-pipeline | split pieces read back in a pipeline |
| 12-split-limits | aggregate input limit (sandbox row S-L9c-2) |

### 6.4 Slice S4 `tree` (12 cases)

Shared files: `d/a.txt`, `d/sub/b.txt`, `d/sub/deep/c.txt`, `d/.hidden`, `d/.hd/x.txt`, `.dotfile`, and the sort fixtures `Apple.txt banana.txt Cherry.txt B.txt a2.txt C.txt 10.txt 2.txt Z.txt z.txt e.txt` at the cwd.

| Id | What (steps in order) |
|---|---|
| 01-help | tree help text and rejections |
| 02-coverage | exact flag words of section 5.33 for S4 |
| 03-tree-basic | bare, dot, directory and nested operands print roots as typed |
| 04-tree-operands | file operands count as files; failures diagnose and still print the summary |
| 05-tree-depth-hidden | depth limit -L, hidden entries -a, directories only -d |
| 06-tree-fullpath | -f prints resolved absolute entry paths under the typed root |
| 07-tree-sort | entry order is the folded case-insensitive name order |
| 08-tree-links | symlink operands are followed; links inside are counted as files and not descended |
| 09-tree-scan | option scan errors, bundles, options after operands, -- |
| 10-tree-multi | several roots print in order with one combined summary |
| 11-tree-pipeline | tree as a pipeline stage |
| 12-tree-limits | traversal entry limit (sandbox row S-L9c-3) |

### 6.5 Slice S5 `du` (12 cases)

Shared files: `a.txt` (6 bytes), `e.txt` (empty), `d/f.txt` (3), `d/sub/g.txt` (4), `d/sub/deep/h.txt` (5); the human-format case adds `s1023.dat s1024.dat s1025.dat s1280.dat s1536.dat s10484.dat s1048576.dat`.

| Id | What (steps in order) |
|---|---|
| 01-help | du help text and the -k rejection |
| 02-coverage | exact flag words of section 5.33 for S5 |
| 03-du-basic | directory totals post-order, file and empty operands, dot and empty operand |
| 04-du-operands | missing operands diagnose and the rest still run |
| 05-du-summarize-total | -s totals, silent file operands under -s, -c grand total |
| 06-du-all-depth | -a files at every depth; --max-depth filters directory lines only |
| 07-du-human | KiB rounding without -h and human format with -h |
| 08-du-labels | display paths join the operand as typed |
| 09-du-links | symlinks count their own target length and are never descended; hard links count twice |
| 10-du-scan | option scan errors and the --max-depth argument row |
| 11-du-pipeline | du as a pipeline stage |
| 12-du-limits | traversal entry limit (sandbox row S-L9c-3) |

### 6.6 Slice S6 `file` (12 cases)

Shared base: `a.txt` ("hello\nworld\n"); each magic case adds only its signature fixtures (byte arrays in the case files).

| Id | What (steps in order) |
|---|---|
| 01-help | file help text, rejections and the no-operand usage line |
| 02-coverage | exact flag words of section 5.33 for S6 |
| 03-file-text | text classification: ASCII, UTF-8, CR and CRLF terminators, whole content |
| 04-file-magic-a | ELF, gzip, PDF and Zip signatures with their minimum lengths |
| 05-file-magic-b | image and binary signatures: JPEG, PNG, GIF, BMP, wasm, Mach-O, Java, tar, compressors, PE |
| 06-file-magic-c | audio, RIFF, document and database signatures |
| 07-file-scripts | shebang interpreter names |
| 08-file-mime | MIME strings for text, magic, script and special kinds |
| 09-file-operands | operands continue after failures; cannot-open lines are on stdout |
| 10-file-links | symlinks by default, targets with -L |
| 11-file-scan | option scan errors and bundles |
| 12-file-pipeline | file as a pipeline stage |

## 7. Exit gates (per slice; all 8 green before merge)

1. **Repo gate.** `make check` at the slice head, run and pasted in the PR (never a claim of a run not
   made). A failure only on `main` is reproduced on `main` and quoted, but still blocks.
2. **Strict replay.** `node tools/parity-replay.mjs --adapter <the kernel adapter path of the day> --cases
   test/cases/l9c-s<n> --filter ''` — the slice's parity test file is the durable form, and this command
   is run once by hand with the local map **removed**: every case except the slice's one limits case
   (`S-L9c-1` for S1-S3, `S-L9c-2` for S4-S5) diffs empty against its snapshot, and with the key removed
   the limits case is the only diff (the negative control, case `22-limits-input` discipline of L9b).
   S6 has no excluded case. If the replay tool of the day takes other flags, the PR quotes the exact
   command run.
3. **§5 rows covered.** Every `ref` row of the slice's section 5 is exercised by its section 6 cases;
   rows the cases cannot reach are pinned by `test/l9c-s<n>-*.test.mjs` direct tests citing the section
   and row. Exit status 1/126 rows included.
4. **Limit rows.** Direct tests assert for S1-S3 the `S-L9c-1` row (aggregate input over the seam aborts
   at 126 naming `maxInputBytes`, through the real command), for S4-S5 the `S-L9c-2` row (traversal
   entries and depth, `limitName` asserted, through the real command), and for S6 the `S-L9c-3` row
   (a file over `maxInputBytes` reads as its cannot-open line). Work-unit failure is propagated, not
   asserted per command here (L9b-1 section 4.1 rule 4).
5. **Coverage complete.** The `02-coverage` case in strict replay (its coverage capture joining the
   diff) proves the exact flag words of section 5.8; the slice's new `cmd:flag` identifiers appear.
6. **No panic.** `cargo test` green, with the new command's tests inside its own file included (R4 gate;
   EVOL D4: no new panic site is added — a `panic!`/`unwrap`/`expect` introduced by the slice fails the
   gate, and the report of section 8 item 5 names the search run).
7. **Scope.** The diff touches only the slice's section 3 paths; `test/cases/**` shows no change (the
   cases are evidence, section 1 rule 1); `CARGO_NET_OFFLINE=1 cargo build` and `pnpm build` pass.
8. **Size.** `cargo build --release -p kernel` then `gzip -9c dist/js/kernel/kernel.core.wasm | wc -c`
   before adding the slice (on the rebased `main`) and after; the delta is ≤ the gzip cap of section 2.2.
   Exceeding the cap stops the slice (a `convert` reduction is not attempted inside the lot; the
   conductor re-plans, L9b section 2.3 item E5).

## 8. Builder reports

The PR body of each slice carries, in this order (the conductor reads all of it; a missing item is a
request for changes):

1. **Before/after.** `git diff --stat main...HEAD` (or the rebase base of the day) and the gzip delta of
   gate 8 with both weighings quoted.
2. **Gates pasted.** The commands of section 7, each with its real output (gate 1 whole, gate 2 minus the
   excluded case, gate 4 green, gate 8 numbers).
3. **Unverified pins.** Each `unverified` row of the slice's section 5, the direct test that pins it,
   and the narrow amendment of section 3 that records the result — or, if the pin contradicts the stated
   reading, the spec issue raised instead.
4. **Issues opened.** Spec issues filed for rows the evidence contradicted (section 1 rule 1), with ids.
5. **Panic search.** The `panic!`/`unwrap`/`expect` counts in the slice's new file before and after, and
   how each remaining site is reachable (argued unreachable, or the `CommandSpec::start` argument that
   makes it so).
6. **Reuse statement.** For each helper of section 4.2 the slice consumes, one line on how the spec's
   call was honoured unchanged; any local reimplementation is named with its spec row (a silent fork of
   `support` is a review failure).

## 9. Decisions, divergences and open points

### 9.1 Proposed rows (the only divergences of this lot)

There is no `GNU` proposed row (`P-L9c-<n>`) in this lot: every observable divergence from GNU coreutils
inside section 5 is specified at reference parity (section 9.2), under the L9b-1 section 9.1 rule that
features keep parity. The three sandbox rows below are the lot's only divergences from the recorded
evidence, each Group D for the conductor's `DIVERGENCES.md` (the builder keys only the local map,
section 2.3 item 3, and never edits that file):

- `S-L9c-1` (sandbox) Aggregate input bound of S1, S2, S3 (section 5.7 row 1). Cases `l9c-s1/13`,
  `l9c-s2/11`, `l9c-s3/12` record the unbounded reference answers; the kernel stops at the profile's
  `maxInputBytes` (126, the row's text). Direct assertions: section 7 gate 4.
- `S-L9c-2` (sandbox) Traversal bounds of S4, S5 (section 5.7 row 2, section 4.3). Cases `l9c-s4/12`,
  `l9c-s5/12` record the unbounded walks. Direct assertions: section 7 gate 4.
- `S-L9c-3` (sandbox) Per-operand read bound of S6 (section 5.7 row 4). No case fixtures a file over the
  bound; the direct test of gate 4 is its whole proof.

### 9.2 Parity-kept defects and absences (specified in section 5; listed here so no lane "fixes" one)

1. `od`: every unrecognised dash word is silently dropped — `--help`, `-j 4` (the `4` becomes a failing
   operand), `-w 4`, attached `-tx1`/`-Antx1` — and `-t` consumes the next word even when it names a
   file. Only `-t x1` and `-t c` are distinguished from the octal default; `-v` never suppresses a
   repeated block; `-A` radixes other than address suppression do nothing.
2. `strings`: attached values fall through to `invalid option -- '<whole remainder>'` unless they fit
   the exact prefix shapes of section 5.2.1; a missing value is `invalid option`, never
   "requires an argument"; `-e` accepts only `s`/`S` although its help advertises more; `-a` is a no-op.
3. `split`: `-n` is a plain byte partition (`l/` and `r/` forms rejected); `--lines`, `--bytes=`,
   `--verbose`, `-e` and `-C` are rejected although GNU has them; missing values are
   `invalid option -- '<letter>'`.
4. `tree`: only `-a -d -L -f` exist; a non-numeric `-L` silently means depth 1 (GNU errors); a negative
   `-L` prints roots only; there are no pattern, size, permission or charset options.
5. `du`: counts are byte sums rounded up per line (not allocated blocks), floored at 1 in plain mode;
   `-s` is silent on file operands; `--max-depth` filters directory lines only, so `-a` files print at
   every depth under any depth value, numeric or not; `-k -m -B -L --si --apparent-size -d` do not exist.
6. `file`: the magic table is the short list of section 5.6.5 (PNG needs `IHDR` at offset 12, TIFF/JSON/
   SVG are plain text, every ELF class reads "ELF executable"); text classification never validates
   UTF-8 (any byte ≥ 128 reads `UTF-8 Unicode text`); `cannot open` lines go to stdout; a script-shaped
   file at mode `0o644` still reads `…, ASCII text executable`.

### 9.3 Open points (each `unverified` row: builder pins by direct test, then the narrow amendment of section 3)

1. `split`: fractional separate values under the strict-integer reading (`-l 2.5`), attached-zero rows
   for `-l`/`-n`/`-a`, and the write-failure text beyond the `NoSpace` mechanism of section 5.3.2.
2. `tree`: name-order foldings for scripts beyond Latin-1 (ligatures such as `ﬀ`, non-Latin letters),
   invalid-byte name scalars, and secondary-rank orderings where accent and case differ against each
   other at different positions (section 5.4.2).
3. `du`: human units `G T P E` (section 5.5.3 algorithm), and the `-s` line under a negative or
   non-numeric `--max-depth`.
4. `file`: the generic-RIFF MIME (`application/octet-stream` as stated), MP3 rows for unprobed second
   bytes under section 5.6.5's bit rules, bzip2's digit requirement, `MZ` at exactly two bytes, the
   lower-case `<!doctype html` prefix, the HTML/XML leading-whitespace set beyond a single space,
   `#!` with an empty interpreter token, and cannot-open reasons other than `NotFound`.
5. `od`: continuation-line blank widths at offsets needing more than 7 octal digits (the stated rule is
   the offset-proportional one; no case fixtures a 8 MiB input).
6. `strings`: attached `-n` digit strings longer than `i64` saturate (section 5.2.1) — behaviourally
   indistinguishable at exclusion, pinned for the record.

## Annex A. Oracle probe commands

All evidence for this spec was produced by running the oracle adapter and reading its recorded
snapshots; at no point was adapter source read. The adapter binary is the bench-engine path the
conductor names in the lane brief, shown here as `$ADAPTER`. **The recorded final cases** (section 6,
the durable evidence) were produced by exactly:

```
node tools/parity-record.mjs --adapter $ADAPTER --cases test/cases/l9c-s1 --out test/cases/l9c-s1
node tools/parity-record.mjs --adapter $ADAPTER --cases test/cases/l9c-s2 --out test/cases/l9c-s2
node tools/parity-record.mjs --adapter $ADAPTER --cases test/cases/l9c-s3 --out test/cases/l9c-s3
node tools/parity-record.mjs --adapter $ADAPTER --cases test/cases/l9c-s4 --out test/cases/l9c-s4
node tools/parity-record.mjs --adapter $ADAPTER --cases test/cases/l9c-s5 --out test/cases/l9c-s5
node tools/parity-record.mjs --adapter $ADAPTER --cases test/cases/l9c-s6 --out test/cases/l9c-s6
```

**Exploratory probe rounds** (case directories under the spec lane's git-ignored `tmp/`, recorded with
the same command shape, `--cases tmp/probe-<name> --out tmp/probe-<name>-out`): `probe-od{,2,3,4,5}`,
`probe-strings{,2,3,4,5}`, `probe-split{,2,3,4,5}`, `probe-tree{,2,3,4}`, `probe-du{,2,3,4}`,
`probe-file{,2,3,4,5,6}`, plus the closing micro-probes `probe-m1`, `probe-bnd` and `probe-werr`. The
decisive scripts and their observed answers, by command (fixtures as in section 6 unless noted):

- `od`: `od --help` → empty, 0. `od -t x1`, `od -An -t x1`, `od -c`, `od -t c` print 16-byte blocks;
  `od -t x2 -t d4 -t z9` print the octal default; `od -c -c` prints each block twice; `od -a -c`,
  `od -c -a`, `od -o -c`, `od -c -o` print characters once; `od -tx1`, `od -Antx1`, `od -j4`, `od -w4`
  are dropped (default dump); `od -j 4 a.txt` fails `od: 4: No such file or directory`; `od -t a.txt
  -c` prints nothing (stdin consumed as value); `od -c a.txt -t` prints characters (trailing `-t`
  appends nothing); `od missing1 missing2` diagnoses only `missing1`, no stdout; `od - -` on `AB`
  dumps `ABAB`; `od a.txt -c` applies `-c`; `od -- -c a.txt` applies `-c`.
- `strings`: `strings -n 2.5 bin.dat` admits the 2-byte run `xy` (parseInt); `strings -n 1e1` behaves
  as `-n 1`; `strings -n0` → `invalid minimum string length: '0'`; `strings -n-5`, `-n5x` →
  `invalid option -- 'n-5'`/`'n5x'`; `strings -tz` → `invalid radix 'z'`, `-tzz` →
  `invalid option -- 'tzz'`; `strings -e s` and `-e S` accepted, `-eZ` → `invalid encoding 'Z'`,
  `-eSS` → `invalid option -- 'eSS'`; `strings -n` alone → `invalid option -- 'n'`; `strings a.txt
  missing bin.dat` prints `a.txt` only; printables are tab + `0x20-0x7e` (`-n 1` over bytes 0-159
  prints exactly the tab run and the 32-126 run).
- `split`: `split -n 3` on 15 bytes → 5+5+5, `-n 4` → 4+4+4+3, `-n 999` on 6 bytes → six 1-byte
  pieces; `split -n l/2` → `invalid number of chunks 'l/2'`; `-b 1K` = 1024 (not 1000), `-b 1kb`,
  `-b 1T`, `-b 1b` valid, `-b 1.5K`, `-b K`, `-b 0K` → `invalid number of bytes`; `split -l 1 -b 4`
  makes byte pieces, `-b 4 -l 1` makes line pieces; `split -a 1 -l 1` on 30 lines →
  `split: output file suffixes exhausted at 26 files` creating nothing; `split -dl2` →
  `invalid option -- 'dl2'`; `split -l 2x` → `invalid number of lines: '2x'`; `split -b` alone →
  `invalid option -- 'b'`; empty input creates no piece in any mode; `split lines.txt a.txt/p`
  succeeds (literal-key write under a file).
- `tree`: `tree -L abc d` lists depth 1, `-L 2x` depth 2, `-L -1` root only, `-L 0x2` root only;
  `tree -L` → `option requires an argument -- 'L'`; entries sort `_u` < `10` < `2` < `Ä` < `a2` <
  `ab` < `aB` < `Ab` < `AB` < … < `z` < `Z`; `tree -f dirlink` prints `/home/user/dirlink/…`;
  `tree e.txt` counts the file, `tree missing` prints only the summary.
- `du`: `du -h s1280.dat` → `1.3K`; sizes 1023/1024/1025 → plain `1/1/2`, human `1023/1.0K/1.0K`;
  `du --max-depth=abc -a d` prints only the file line; `du -c missing` → `1 total`;
  `du -s a.txt` prints nothing; `du -c -s a.txt` prints only `1 total`; a dangling symlink operand
  fails `cannot access`; `du ''` totals the cwd with `/`-joined labels; hard-linked files count twice
  under `-c`.
- `file`: `file b_ff.dat` (`ff 0a`) → `JPEG XL image`; `[ff f1]` → `AAC audio`, `[ff fb]`/`[ff f3]` →
  `Audio file with ID3`, `[ff fe]`/`[ff f5]` → `MPEG audio`, `[ff e0]` → text; `ID3`+7 bytes matches,
  `ID3`+6 does not; PNG signature without `IHDR` at 12 falls through to text; `BM` alone matches;
  `#!/usr/bin/env -S node`, `#!/usr/bin/env FOO=1 node`, `#!/opt/node/bin/node` → JavaScript;
  `#!/bin/ksh`, `dash`, `fish`, `csh` → POSIX shell script; `#!/usr/bin/python3.11` → Python;
  `#! /bin/sh` (space after `#!`) works; 5000 `a` bytes + `ff` → `UTF-8 Unicode text` (whole content);
  `file a.txt -b` is brief (permutation).
