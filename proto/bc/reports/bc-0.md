# BC-0 round 1 size report

Lane measurements on the branch after merging `origin/main` at `d3935fab0`. All builds use
the release profile and pinned Binaryen options. Gzip-9 in the tables uses Node zlib, as in
the size gate.

| Build | Optimized core raw | Optimized core gzip-9 | Delta raw / gzip-9 | Loader core raw | Loader core gzip-9 |
|---|---:|---:|---:|---:|---:|
| Default | 1,336,435 B | 535,459 B | 0 / 0 B | 1,330,629 B | 532,446 B |
| `sh2` | 1,336,435 B | 535,477 B | 0 / +18 B | 1,330,629 B | 532,464 B |
| `sh2-b` | 1,336,435 B | 535,541 B | 0 / +82 B | 1,330,629 B | 532,530 B |

The default loader core matches `origin/main` byte for byte (SHA-256
`bbcdde41ee25fa9bb03cc4d2083ed67dc6054e9aac56fde243776b2cde0aa7cd`). GNU `gzip -9c`
measured 533,287 B for both. `make size` passed against the base judges. R4 measured 3,511
of 3,599 sites on both trees.

| Named build | R1 / 49 | R3 / 61 | R5 / 6 | R6 / 21 | R10 / 266 | Linked `sh2` functions |
|---|---:|---:|---:|---:|---:|---:|
| Default | 42 | 41 | 0 | 21 | 266 | 0 |
| `sh2` | 42 | 41 | 0 | 21 | 266 | 0 |
| `sh2-b` | 42 | 41 | 0 | 21 | 266 | 0 |

The selector and driver land in BC-4a. The §5.8 gate and the whole-file delta with the
interpreter retained are pending that driver. The historical C0 retention build added 19,219
raw bytes and 8,133 gzip-9 bytes on its earlier base.

All four targeted Rust tests passed with each feature. Stage A rejects attached and spaced
redirections and checks literal and expanded leading echo options before the pipeline
runs. Stage B accepts attached output redirections. The pipeline buffering, input redirection
and diagnostic gaps in §4.7 remain scheduled for later lots.

## BC-0 round 2

Stage A checks expanded leading echo options across the compiled unit before execution.
A newline after a pipe continues the pipeline. All nine Stage A module tests and four
Stage B module tests passed. The Stage A tests cover both review scripts, an OR-list,
a newline after `&&`, and an unsupported option after an earlier statement.

The round 2 release builds reproduced the raw and gzip-9 sizes in the table above.
The 54 reported default artefacts have identical hashes before and after the fix.
GNU gzip-9 for the default loader core measured 533,287 B before and after. R4 counted
3,511 sites on each tree. The named builds also reproduced the rule counts above,
with zero linked `sh2` functions.

The four review cases match their just-bash 3.6.0 snapshots in the shipped default
engine. The Stage A module tests expect `E_UNSUPPORTED` with empty stdout and no file
effects, as required for Stage B options in a Stage A build. The retained-feature
measurements and end-to-end Stage A diagnostics remain pending the BC-4a driver.
