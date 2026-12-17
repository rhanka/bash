# Lot L9c-hash — `md5sum`, `sha1sum`, `sha256sum` (3 commands)

Lot spec for the build lane. Every statement below was **recorded by running the black-box oracle
adapter** (`node tools/parity-record.mjs --adapter …/adapter-just-bash.mjs`) on inputs this lane
constructed; no reference source was read. The digests themselves come from the existing
`kernel/src/hash.rs` (lot L8b), which lot L8b verified against the standard test vectors and left
unregistered.

The behaviour authority is just-bash 3.6.0. Where this document and a recorded snapshot differ, stop
and raise a spec issue: the snapshot wins.

## 1. Registration

Three `CommandSpec` entries in one file, `kernel/src/cmd/hashsum.rs`, each with its own `start`
entry point forwarding to a shared `start_alg` (the `grep`/`egrep`/`fgrep` convention). The
generated registry sorts them: `md5sum` between `ls` and `mkdir`, `sha1sum` and `sha256sum` between
`sh` and `sleep`.

Flags of record: `-b`, `-c`, `-t` for each command (nine `cmd:flag:<name>:<flag>` coverage features).

| command | digest width | help title |
| --- | --- | --- |
| `md5sum` | 32 hex | `md5sum - compute MD5 message digest` |
| `sha1sum` | 40 hex | `sha1sum - compute SHA1 message digest` |
| `sha256sum` | 64 hex | `sha256sum - compute SHA256 message digest` |

The digest is lowercase hex. A non-text input is hashed as bytes (no decoding, no line splitting).

## 2. Options

Exactly two letters plus two long words are recognised. Options are matched against the whole
argument, so no bundle is accepted, and they are recognised **anywhere** in the argv.

| argument | effect |
| --- | --- |
| `-b`, `--binary` | accepted, no effect on the output (see §3: no marker is ever printed) |
| `-t`, `--text` | accepted, no effect on the output |
| `-c`, `--check` | check mode (§4) |
| `--help` | the command's help text on **stdout**, status 0 |

- `--help` wins over everything, including an invalid option in the same argv: `md5sum -x --help`
  prints the help and exits 0.
- `--` is **not** an end-of-options marker: `md5sum --` prints `md5sum: unrecognized option '--'` on
  stderr and exits 1.
- An unknown long word: `md5sum: unrecognized option '<word>'` on stderr, status 1 (so
  `--check=FILE` is unrecognized, and `--tag`/`--status` do not exist).
- An unknown short word names the **whole** word after the `-`: `md5sum -tb` →
  `md5sum: invalid option -- 'tb'`, `md5sum -z` → `md5sum: invalid option -- 'z'`, status 1, stderr.
  `-x` next to a valid `-b`/`-t` is still an error.
- No option is repeated-aware and none takes a value.

## 3. Output format, operands and standard input

One line per input, in operand order:

```
<hex><space><space><name><newline>
```

- `<name>` is the operand **verbatim**, never resolved: `md5sum s.txt` prints `s.txt`,
  `md5sum ./s.txt` prints `./s.txt`, and `md5sum /a.txt/` succeeds and prints `/a.txt/`.
- With no operand the command reads standard input and prints `-` as the name.
- A `-` operand also reads standard input. The stream is not consumed: `md5sum - -` prints the same
  digest twice, and `md5sum - /a.txt` prints the stdin digest then the file digest.
- `-b`/`--binary` and `-t`/`--text` change nothing: the two spaces are always printed, never ` *`.
- An operand that cannot be read prints `<cmd>: <operand>: No such file or directory` **on standard
  output**, at its position in the operand order; the other operands still print. A directory
  operand uses the same text (never `Is a directory`). The empty operand uses the same text too.
- Status: 0 when every operand was read, 1 as soon as one was not.

## 4. Check mode (`-c`, `--check`)

The operands are read as checksum lists, in order, or standard input when there is no operand. A `-`
operand reads standard input.

### 4.1 Line grammar

Each line is matched against `^([0-9a-fA-F]+)\s+\*?(.+)$` — hex run, one **whitespace run**, one
optional `*`, then the name. Split lists on LF. The separator uses JavaScript whitespace,
including U+FEFF and excluding U+0085 and U+200B. A CR, U+2028 or U+2029 in the name
invalidates the line, including a trailing CR from CRLF. All three can occur in the separator.

- A line that does not match is **skipped silently** (comment lines, blank lines, prose, a leading
  space, a hex word with no separator after it). No diagnostic, no count, and a check file with no
  valid line exits 0 with no output.
- Upper-case hex is accepted; the comparison is case-insensitive.
- The hex is taken as the whole run, so a short digest (`0bee89b`) parses and simply mismatches.
- The name keeps its trailing bytes: `hex〈sp〉〈sp〉/a.txt〈sp〉〈sp〉` names `/a.txt  ` and, being
  unreadable, reports `FAILED open or read` — only the separator run and one `*` are stripped.
- The name is required to be non-empty; the whitespace run backtracks, so `hex` followed by two or
  more spaces and nothing else names a single space (` : FAILED open or read`), while `hex` followed
  by exactly one space yields no line at all.

### 4.2 Per-line output (stdout)

Each exact `-` name checks all of stdin again, even when stdin supplied the list.
The paths `./-` and `/-` still refer to files.

- `<name>: OK` — the computed digest equals the expected hex.
- `<name>: FAILED` — it does not.
- `<name>: FAILED open or read` — the named file cannot be read (missing, directory, or a name that
  only survives because its trailing spaces are kept).

### 4.3 End of a check run

- If any line failed: `<cmd>: WARNING: <n> computed checksum did NOT match` for `n == 1`, and
  `… <n> computed checksums did NOT match` above it, on **stdout**, status 1. `FAILED open or read`
  counts in `<n>`.
- Otherwise status 0 and no warning.

### 4.4 Unreadable check operand

An operand that cannot be read aborts the whole run: `<cmd>: <operand>: No such file or directory`
on **standard error**, nothing on stdout at all — not even the `OK` lines of an operand that was
already readable — and status 1. Acquisition stops at the first unreadable operand, so
`md5sum -c /m1 /m2` names only `/m1`. A directory used as a check operand takes the same path
(`md5sum -c /d` → `md5sum: /d: No such file or directory`).

Note the asymmetry this lot must reproduce: a diagnostic goes to **stdout** in data mode (§3) and to
**stderr** in check mode (§4.4).

## 5. Help texts

Printed by `--help`, on stdout, status 0, byte for byte (`<cmd>` and the algorithm title from §1):

```
<cmd> - compute <ALG> message digest

Usage: <cmd> [OPTION]... [FILE]...

Options:
  -c, --check    read checksums from FILEs and check them
      --help     display this help and exit
```

## 6. Out of scope

- No streaming-mode option (`-z`/`--zero`, `--tag`, `--status`, `--quiet`, `--warn`, `--strict`,
  `--ignore-missing`): each is `unrecognized option` (§2), not a gap to fill.
- No binary marker: `-b`/`-t` are accepted and ignored (§2, §3).
- No `--` end-of-options (§2).
- `kernel/src/hash.rs` is unchanged: the three digests already exist and are already linked.
