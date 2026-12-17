# Lot L9c — Leaf commands (od, strings, split, tree, du, file)

Lot spec for Room 2. Authorities are EVOL (spec/SPEC_EVOL_BASH_SANDBOX.md, D1–D7, D9–D13, D19–D23,
Annexes B and D–G), PLAN §§6 and 8, SZ and the pinned just-bash@3.6.0 oracle. Apply L2, L7a/b,
L9b-1 §4, L10a and the common rules and key in [REMAINING-PLAN](REMAINING-PLAN.md).

- **Outcome.** Six standard commands, independent of the archive, search and query work.
- **Branches.** One PR per row on `feat/l9c-s<N>`. The dispatch key L identifies this lot.
- **Evidence.** 30 triplicate-stable pairs under `test/cases/l9c-s<N>/`.

## 1. Lane rules

Room 1 owns the cases and oracle. Builders replay local snapshots only. A ref row binds stdout, stderr,
status, environment and the recorded file diff. Report new ambiguities to the conductor. Sandbox rules
bind even on a reference difference. English commits via `make commit`, at most 150 changed lines each.
Use local tmp/, budgeted no_std Rust, Node built-ins and zero third-party dependencies.

## 2. Scope and slices

Start after the listed merges. A dash means main. The lines column estimates additions plus deletions
outside test/cases, including tests. Split before 950, absolute cap 1,000. Stop at the listed increase
in gzip-9 core bytes. A zero means no shipped growth. Case keys expand in Annex A.

| Slice | After | Builder | Work | Cases | Lines | Stop B |
|---|---|---|---|---|---:|---:|
| S1 (L1) | B1 | DeepSeek | Render addresses, byte formats and continuation rows. | 01, 02, 13, 18, 90-od-flags | 570 | 1800 |
| S2 (L2) | B1 | Ember | Scan runs and print offsets. Preserve the first input error. | 03, 04, 14, 19, 90-strings-flags | 480 | 1550 |
| S3 (L3) | B1 | Sol | Parse sizes, preflight piece counts and drive VFS writes. | 05, 06, 15, 20, 90-split-flags | 760 | 2700 |
| S4 (L4) | B1 | Sol | Walk in display order with an explicit prefix stack and counters. | 07, 08, 21, 90-tree-flags | 770 | 2750 |
| S5 (L5) | B1 | DeepSeek | Fold byte sums in postorder and apply independent display filters. | 09, 10, 16, 22, 90-du-flags | 700 | 2350 |
| S6 (L6) | B1 | DeepSeek | Classify bytes and paths and handle symbolic links and MIME output. | 11, 12, 17, 23, 24, 90-file-flags | 750 | 3100 |

## 3. Allowed paths

Each row owns its files exclusively. C means `kernel/src/cmd`, P means `kernel/src/cmd/parts`.
Also allow exactly `test/l9c-s<N>.test.mjs`, `test/parity/l9c-s<N>.test.mjs`,
`kernel/tests/l9c-s<N>.rs` and `test/registry/l9c-s<N>.json` for that row only.
See the plan for branch-local scope files, test linkage and prohibitions.

- **S1** `C/od.rs`
- **S2** `C/strings.rs`
- **S3** `C/split.rs`
- **S4** `C/tree.rs`
- **S5** `C/du.rs`
- **S6** `C/file.rs`

## 4. Interfaces and shared kernels

Reuse CmdFrame, finish_frame, support::Inputs (Dash::Stdin, set_aggregate(0), set_stop_on_failure),
support::fmt_u64, fs_err, check_out_len and flush_chunks. Enable set_repeat_stdin in S1 and S2. The
other three readers use VfsAccess directly. Use the L9b ls directory frame pattern with read_dir plus
metadata, a budgeted child index, stable folded-name order (z before ZZ), and separate resolved paths
and display labels. Count all examined entries, depth and work even when suppressing output. Use the
existing support::help with the exact recorded text in S2–S6. S1 has no help path.

| Command | Ordered flags for SPEC, confirmed by the 90 cases |
|---|---|
| od | -A -c -N -t |
| strings | -n -t -a -e |
| split | -l -b -a -d -n |
| tree | -a -d -f -L |
| du | -s -a -h -c --max-depth |
| file | -b -i -L |

## 5. Behavioral contract

### 5.1 od (ref 01, 02, 13, 18)

Scan whole words even after operands. -c appends characters. -t consumes the next word and appends
hex for x1, characters for c, octal otherwise. Default one octal row. -An and -A n suppress addresses.
Ignore other option words including -x, -tx1, -N2 and --help. A following separate value for -N, -j
or -A d becomes a filename. A single dash repeats stdin. On first error return 1 and discard all stdout.
Concatenate bytes across files, 16 per block, no repeated-row elision. Print seven-digit octal offset
plus a space, or eight spaces on continuation, then a leading space per byte. Pad octal to three digits,
lowercase hex to two digits (add a leading space when combined with character format). Right-align
characters in three columns. Bytes 0 and 7–13 use backslash escapes 0,a,b,t,n,v,f,r. Print ASCII
32–126 directly, other bytes as three octal digits. Terminate each row with LF and append the total
octal offset alone unless suppressed or empty.

### 5.2 strings (ref 03, 04, 14, 19)

A run contains TAB or bytes 32–126, even with -e S. Flush through EOF. -a and --all scan the same bytes.
Minimum four, -N as decimal shorthand, -nN or -n followed by a positive decimal prefix (1e1 gives 1).
Accept attached or separate -t o/d/x and -e s/S. Offsets start at zero per input, right aligned width
seven followed by a space and run plus LF. Reject malformed bundles as a whole. Invalid minimum, radix
and encoding include a colon before the quoted value. Preserve earlier runs on missing operand, stop at
that failure and return 1.

### 5.3 split (ref 05, 06, 15, 20)

One input, default stdin or dash, optional prefix x. Last size option wins. Default -l 1000 keeps LF
and any unterminated suffix. -b cuts bytes, binary unit multipliers through T. -n N uses fixed byte
width ceil(length/N). Positive integral counts only. Reject fractional values, extra operands and
--bytes= with the exact usage errors. Empty input produces nothing. -a controls suffix width (two by
default). Count from aa in base 26 or 00 with -d or --numeric-suffixes. Append --additional-suffix= text.
Before writing, saturate capacity arithmetic, check width against string and memory caps and reject
exhaustion at the capacity with zero writes. Use write_all with parent creation, truncate, mode 0644.
No stdout. On a write failure keep completed pieces, report the failing path and stop.

### 5.4 tree (ref 07, 08, 21)

Default root dot. Print roots as typed, prefix children with pipe or backtick followed by two dashes
and a space. Continue ancestor pipes in four-column cells. Skip hidden unless -a. -d removes files and
the file count. -f resolves child paths absolutely. -L1 and -L 1 list immediate children, nonpositive
lists none and bad text in 07 still shows one level. Filter before selecting the final connector.
Count a file operand as one file, directory roots as zero. Count inner links as files. A link operand
lists immediate children as in 08. One blank line then summed counts with singular only for one.
Missing roots diagnose on stderr, still print the summary and return 1.

### 5.5 du (ref 09, 10, 16, 22)

Walk dot by default. Sum unrounded byte sizes, including hidden entries and link target text once per
path. Directory own size zero. Emit postorder, value TAB label LF. Keep trailing operand slashes, omit
the implicit dot prefix. Default max(1,ceil(bytes/1024)), -h shows zero and sub-K bytes directly,
then one decimal in base 1024. -a includes files. --max-depth[=]N limits directory display alone,
invalid depth suppresses directory lines. -s hides descendants and standalone file lines. -c sums
successful arguments even with repeats, prints total last. Diagnose missing paths and continue, exit 1.

### 5.6 file (ref 11, 12, 17, 23)

Parse bundles -biL and long brief, mime, mime-type and dereference. Without operands emit usage on stderr,
exit 1. Dash is a path. Use lstat unless following, display stored link target or inode/symlink, classify
directories directly. Missing operands print cannot open on stdout with reason unless brief, then continue
and return 1. Emit label and colon-space unless brief. For files test empty first, magic, shebang, markup,
known text suffix, then text. Use paired descriptions and MIME strings from 11/12/17/23/24 as one table.
Require three bytes for gzip. Distinguish the short PNG prefix in 12 from the longer fixture in 23.
Check IHDR at offset 12. Case 24 adds ustar, audio, container and short-signature probes. Include BMP, JPEG, GIF, PDF, ELF, PE, Wasm, ZIP and bzip2. Resolve env shebang interpreter and shell names.
Recognize JS, TS, Rust, CSS, JSON, HTML, XML, YAML, CSV, Markdown and shell suffixes even on plain text.
Archive suffix alone is insufficient. High bytes select Unicode, ASCII controls including NUL still give
ASCII. CRLF modifies the description. Test large-file read caps, dangling links, short signatures and a
lazy read suspended at each VFS call.

## 6. Numbered oracle cases — Annex A

Each prefix and basename below form one case ID. The corresponding .case.json lists the exact ordered
probes and inputs, and .snap.json fixes their answers. A coverage pipeline also observes the final head.

- `l9c-s1/` `01-dump`, `02-types`, `13-width`, `18-dash`, `90-od-flags`
- `l9c-s2/` `03-strings`, `04-strings-args`, `14-enc`, `19-prefix`, `90-strings-flags`
- `l9c-s3/` `05-split`, `06-pieces`, `15-suffix`, `20-limits`, `90-split-flags`
- `l9c-s4/` `07-tree`, `08-tree-link`, `21-order`, `90-tree-flags`
- `l9c-s5/` `09-du`, `10-du-link`, `16-depth`, `22-aggregate`, `90-du-flags`
- `l9c-s6/` `11-file`, `12-magic`, `17-names`, `23-signature`, `24-binary`, `90-file-flags`

## 7. Exit gates and size

Apply the plan’s native, parity, limit and paired size gates to every row. Sum of stop lines for this
lot is **14250 B gzip core**. Attribute first linkage to the actual consuming PR. Report raw, gzip,
help bytes and every rule delta separately. Only the owner can release additional budget.
