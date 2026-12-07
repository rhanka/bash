# Lot SZ — Size redesign: half of just-bash at full parity

Design spec (rung 2 amendment plus lot plan). Sources of authority: `spec/SPEC_EVOL_BASH_SANDBOX.md` ("EVOL":
D2, D3, D4, D6, D13, D15, D16, D22, D24, Annex H), `rules/MASTER.md`, and the size audit of 07/12
(`tmp/size-audit-report.md`, tools in `tmp/size-audit/tmp/`). Where this document and EVOL differ, this
document lists the amendment it needs in section 11; nothing is amended before the owner decides.

- **Owner request (07/12).** At full just-bash parity, the shipped browser package is at most half the size of
  just-bash 3.6.0. Every action is positioned against just-bash on size and on speed. Speed stays ahead.
- **Branch.** `spec/size-redesign` (this spec). Build branches: one per slice of section 9.
- **Builder / review.** Assigned by the conductor per slice. Review: full PR review on a green `make check`.
- **Outcome.** A package whose browser closure is `<= 176,000 B` gzip-9 with every kernel-tier command, a cold
  path `<= 86,000 B`, CI gates that compare each PR with just-bash on the same runner, and coding rules that
  keep later lots inside their byte budgets.
- **Status of the command lots.** L9a/L9b/L6a stay paused until gate G2 (section 8). Section 10 says how they
  resume.

Every number carries a tag: **(M)** measured, with its source; **(E)** estimated from measured numbers, with
the derivation; **(U)** unverified assumption that a named slice must verify.

## 1. Position against just-bash

### 1.1 Reference numbers (given by the owner; not re-measured here)

| Quantity | just-bash 3.6.0 | Half (our cap) |
|---|---:|---:|
| Browser bundle, all commands, gzip | 353,000 B (1,261 KB raw) | **176,000 B** |
| Eager entry (Node entry; lazy chunks excluded), gzip | 138,000 B (516 KB raw) | 69,000 B (stretch; see OD1) |
| M1 Node cold start | 118.8 ms | — |
| M3a warm `echo hi` | 0.35 ms | — |
| M5 RSS delta after first exec | 35.5 MB | — |

Like-for-like limits: the composition of the reference browser bundle is `unknown` to this lane (clean room);
the eager figure is the reference's Node entry, the only eager number available. Both are used as fixed
constants until the CI bench of slice SZ-0b records them on the runner.

### 1.2 Where we are (M, audit 07/12, `main` with 12 of the kernel-tier commands)

| Quantity | Ours | Ratio to just-bash |
|---|---:|---:|
| Browser closure, gzip-9 (`browser.js` + `shared.js` + `core/ext.js` + wasm) | 438,986 B | 1.24x, with 12 commands |
| Eager part (without `core/ext.js`) | 429,440 B | 3.11x of the eager entry |
| Wasm | 1,010,327 B raw / 407,066 B gz | — |
| Browser JS | 82,151 B raw / 31,920 B gz | — |
| Interpreter core alone (wasm minus the 12 commands) | about 380,000 B gz (E, audit 4c) | 2.16x of the whole cap |
| Projection at full parity, today's monolith | 572,000–760,000 B gz wasm (E, audit 4b) | 1.7x–2.2x |
| M1 / M3a / M5, last measured at Gate L2 (wasm 264 KB) | 22.9 ms / 0.046 ms / 4.4 MB | 0.19x / 0.13x / 0.12x |
| M1 / M3a / M5 at today's 1,010 KB wasm | `unmeasured` | `unknown` until SZ-0b |

### 1.3 Finding that drives the design

1. Tuning does not reach the cap. The cheap levers of section 5.1 and 5.2 remove about 210 KB raw (E) of a
   944 KB core. The parser, the expansion and the VM are 466,129 B of code (M: 98,523 + 115,491 + 252,115),
   51 % of the code section. Their budget in section 2 is 104 KB. The interpreter must be re-architected, not
   trimmed (section 6).
2. Lazy loading does not reduce the total. The cap applies to the sum of every shipped file. A split only
   improves the cold path and makes per-family caps enforceable; it costs about 1 KB raw per module (E).
3. Code density is uneven. Measured bytes of wasm per non-test source line (M: audit code bytes over line
   counts of `kernel/src`): `format` 9.8, `num` 10.1, `syntax` 11.6, `regex` 12.0, `glob` 17.6, `fiber` +
   expansion 25.0, `cmd` 26.1, `mem` 33.6. The dense modules show what the toolchain yields when the patterns
   of section 7 are absent. At 11 B per line the 104 KB interpreter budget is about 9,500 lines against
   23,100 today (M: `fiber/` 12,710 + `fiber.rs` 1,970 + `fiber/syntax/` 8,460 non-test lines).

## 2. Budget tree (gzip-9, per-file sum; hard caps)

`P_total` is the per-file gzip-9 sum of the browser-reachable graph: `browser.js`, `shared.js`, every lazy JS
chunk, the core wasm, every family wasm and the module manifest. `P_cold` is the static import closure of the
browser entry plus the core wasm. Raw-to-gzip ratio used for wasm: 0.41 (M today: 0.403; small files compress
slightly worse, E).

| Node | Raw target | Gzip cap | Today (M) |
|---|---:|---:|---:|
| **P_total** | — | **176,000 B** | 438,986 B at 12 commands |
| JS browser closure (eager + `ext.js` + module loader) | 76,000 B | 29,000 B | 31,920 B |
| — of which eager (`browser.js` + `shared.js`) | 52,000 B | 20,000 B | 22,374 B |
| Core wasm (always loaded) | 160,000 B | 65,500 B | about 380,000 B (E) |
| Family modules, 13 files (section 2.2) | 191,000 B | 78,500 B | 12 commands inside the monolith |
| Reserve, released only by the owner | — | 3,000 B | — |
| **P_cold** = eager JS + core wasm | — | **86,000 B** (0.62x of 138,000 B) | 429,440 B |

The tree is an allocation, not a forecast. Its two largest risks are the core at 160 KB raw (5.9x smaller than
today's core, E) and the command total at 191 KB raw for 70 commands not yet written. Section 8 puts a
measured checkpoint before each of them.

### 2.1 Core wasm, 160,000 B raw

| Part | Today, code B (M) | Target raw B | How |
|---|---:|---:|---|
| Lexer, parser, bytecode compiler | 98,523 | 26,000 | section 6 |
| Expansion (parameter, arithmetic, brace, split, glob walk) | 115,491 | 30,000 | section 6 |
| VM, redirections, fd table, shell builtins, `[[ ]]`, `test` | 252,115 | 48,000 | section 6 |
| Glob and pattern matcher | 34,518 | 8,000 | one matcher, no compile stage for plain globs |
| VFS | 34,081 | 13,000 | table-driven `op`, shared path walker |
| `mem` containers and allocator | 87,588 | 8,000 | type erasure (5.2) |
| ABI, glue, module directory and loader hooks | 69,117 | 8,000 | flat ABI (5.4) |
| `num`, `util`, `shell`, `limits`, `core`/`alloc` residue | 69,000 (E) | 8,000 | 5.1, 5.3 |
| Data: strings, tables, snapshot delta | 86,029 | 11,000 | 5.1, 5.3, 5.5 |
| In-core commands: `echo true false pwd test bash sh time timeout alias unalias history help clear` | — | included above | builtins of the VM |

### 2.2 Family modules, 191,000 B raw

| Module | Commands | Raw cap | Gzip cap |
|---|---|---:|---:|
| `fs` | `cat ls mkdir rmdir rm cp mv ln touch chmod stat readlink mktemp tree du file` | 19,000 | 7,800 |
| `txa` | `head tail wc tee cut tr paste rev tac nl uniq sort seq yes` | 16,000 | 6,600 |
| `txb` | `fold expand unexpand column comm join split strings od diff` | 13,000 | 5,300 |
| `re` | regex engine (also serves `[[ =~ ]]`, `sed`, `awk`, `expr`, `find`), `grep egrep fgrep rg` | 25,000 | 10,300 |
| `sed` | `sed` | 10,000 | 4,100 |
| `awk` | `awk` | 23,000 | 9,400 |
| `jq` | `jq` | 22,000 | 9,000 |
| `yq` | `yq`, six formats; reuses the `jq` evaluator through the module directory | 18,000 | 7,400 |
| `find` | `find xargs` | 8,000 | 3,300 |
| `arch` | `gzip gunzip zcat tar` | 12,000 | 4,900 |
| `hash` | `md5sum sha1sum sha256sum base64` | 6,000 | 2,500 |
| `fmt` | `printf date expr basename dirname env printenv which whoami hostname sleep` | 12,000 | 4,900 |
| `dev` | no command: `analyzeSites`, coverage feature tables | 7,000 | 2,900 |
| **Sum** | 83 names with the 14 in-core ones (study 3.1 list; the registry test is the authority) | 191,000 | 78,400 |

Today's equivalents (M): `regex` 37,442 + `grep` 26,754 = 64,196 B for `re`; `format` 27,759 + `printf` 4,810
= 32,569 B for the `printf` part of `fmt`; `__analyze_sites` 13,475 + coverage 9,569 = 23,044 B for `dev`.
Each of the three needs a 2.5x–3.3x reduction; they are measured checkpoints at G2.

## 3. Trajectory

Size columns are gzip-9. Estimates are derived in section 5 and are rounded to 5 KB. The speed cap applies at
every gate, on the CI runner, as a ratio to just-bash measured in the same job (section 8).

| Gate | Content | P_total | vs 353 KB | P_cold | vs 138 KB | Speed position |
|---|---|---:|---:|---:|---:|---|
| G0 | today, 12 commands | 438,986 (M) | 1.24x | 429,440 (M) | 3.11x | L2: 0.19x / 0.13x / 0.12x (M); today `unknown` |
| G1 | SZ-0 gates, SZ-A levers, monolith | 350,000 (E) | 0.99x | 340,000 (E) | 2.46x | caps hold; M1 expected lower (E: fewer bytes to compile) |
| G2 | SZ-B split, 12 commands in families | 350,000 (E) | 0.99x | 280,000 (E) | 2.03x | caps hold; new metric M1c recorded |
| G3 | SZ-C new interpreter, 12 commands | 120,000 (E) | 0.34x | 86,000 (cap) | 0.62x | caps hold; M3a/M3b on the new VM not above G2 by more than the Annex H floor |
| G4 | SZ-D, every kernel-tier command | **<= 176,000** | **<= 0.50x** | <= 86,000 | 0.62x | caps hold; M4 per command at Annex H targets |

Caps in force between gates: the measured value of the last merged slice plus 0.5 % (ratchet, section 8.2).
No gate may be declared passed on an estimate.

## 4. Architecture

