# Lot L9c-hash — `md5sum`, `sha1sum`, `sha256sum` (3 commands)

The recorded just-bash 3.6.0 snapshots in `test/cases/l9c-hash` take precedence over this spec.

## 1. Registration

`kernel/src/cmd/hashsum.rs` registers three commands over the L8b digests. Each reports
`-b`, `-c` and `-t` for coverage.

| command | digest width | help title |
| --- | --- | --- |
| `md5sum` | 32 hex | `md5sum - compute MD5 message digest` |
| `sha1sum` | 40 hex | `sha1sum - compute SHA1 message digest` |
| `sha256sum` | 64 hex | `sha256sum - compute SHA256 message digest` |

The digest is lowercase hex. A non-text input is hashed as bytes (no decoding, no line splitting).

## 2. Options

Match whole arguments anywhere in argv. Repeated flags have the same effect as one occurrence.

- `-c` and `--check` select check mode (§4).
- `-b`, `--binary`, `-t` and `--text` leave output unchanged.
- `--help` wins even over invalid options and prints §5 to stdout with status 0.
- Reject other options on stderr with status 1. Long options including `--` and `--check=FILE`
  produce `<cmd>: unrecognized option '<word>'`. Short options report the entire word after
  the dash, so `md5sum -tb` produces `md5sum: invalid option -- 'tb'`.

## 3. Output format, operands and standard input

Print `<hex><space><space><name><newline>` per input in operand order. Preserve each name
verbatim, including `./` prefixes and trailing slashes. With no operands or for each `-`
operand, hash all of stdin and print `-` as the name.

Unreadable operands, directories and empty names produce `<cmd>: <operand>: No such file or directory`
on stdout in place of the digest. Continue with later operands. Exit 1 if any read failed, else 0.

## 4. Check mode (`-c`, `--check`)

The operands are read as checksum lists, in order, or standard input when there is no operand. A `-`
operand reads standard input.

### 4.1 Line grammar

Decode file lists as UTF-8 with U+FFFD for malformed sequences before matching and lookup.
Decode stdin as UTF-8 if valid, otherwise map **every** byte to its Latin-1 character.
Ignore one leading U+FEFF per decoded list, including each use of stdin. Split on LF.
These conversions leave the bytes hashed for a checked dash intact.
Each line is matched against `^([0-9a-fA-F]+)\s+\*?(.+)$` — hex run, one **whitespace run**, one
optional `*`, then the name. The separator uses JavaScript whitespace,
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

Stop at the first unreadable list operand, including a directory. Print
`<cmd>: <operand>: No such file or directory` on stderr and exit 1. Suppress all stdout,
including verdicts for earlier lists.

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

The options `-z`, `--zero`, `--tag`, `--status`, `--quiet`, `--warn`, `--strict` and
`--ignore-missing` follow the unknown option rules in §2.
