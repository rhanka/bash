# Gate L2

**Superseded (L2b baseline and L2c No-go, kept for history).** Earlier shipping builds exceeded kernel or JS budgets. L2b owns the first-party glue. The build-lot pause under PLAN section 5 remains in effect until the current verdict allows W4.

The current verdict is the L7a part 2 rerun at the end of this report. Exactly one verdict is current.

## Revision and protocol

| Field | Measured value |
|---|---|
| OS kernel | Linux 7.0.0-43-generic |
| CPU | AMD RYZEN AI MAX+ 395 w/ Radeon 8060S |
| Node | v22.22.1 |
| Rust | rustc 1.96.0 (ac68faa20 2026-05-25) |
| wasm-tools | wasm-tools 1.263.0 (7a2fa422c 2026-10-30) |
| Binaryen | 132.0.0 in the transpiler tool tree, unpinned for core optimization |
| Git | `ec1f82a0e00d13cfbb821bbe6455542e23f7b827` plus the PR #11 remediation changes, `dirty = true` |
| Loader Wasm SHA-256 | `d8a597b704fab7fdf9f86ba31006f9b4c59fb1ad95a285fcc30b2922736c601e` |
| Child environment | `LC_ALL=C`, `TZ=UTC`, worktree-local `TMPDIR` and npm cache, offline npm |

Each candidate passes `echo hi` and custom `noop` smoke checks in a separate process before sampling. Each of three repetitions uses 30 seeded rounds. Each round shuffles fresh baseline, import-only, and import-plus-construction-plus-first-exec processes. The seeds are `0x6c320001`, `0x6c320002`, and `0x6c320003`. Cold timings exclude Node process startup. M5 subtracts the median baseline RSS from the median first-exec RSS in each repetition.

M2, M3a, M3aSync, and M_host each use their own process per repetition. Each process runs 20 warmup iterations in a separate function, collects garbage once, and yields to the event loop for queued finalizers before starting the sample clock. It measures at least 1,000 iterations over at least 2,000 ms with normal garbage collection. Async echo, sync echo, and the custom call each reuse one shell within their own process. Timings use `performance.now()`, an interpolated median, and nearest-rank p95. Each reported statistic is the median of the three repetition values.

Measurements use the worktree changes on top of the listed revision because this lane has read-only Git metadata.

## Timing and memory

Timing cells show median / p95 / minimum in milliseconds. The reference values come from the L2 specification.

| Metric | just-bash 3.6.0 | Target | Unminified | Shipping minified | Shipping result |
|---|---:|---:|---:|---:|---|
| M1 cold total | 118.8 | 25.0 (stretch 15.0) | 57.322936 / 64.731737 / 51.026860 | 50.362844 / 58.759024 / 48.024959 | Miss |
| M1 import (cold-full) | — | — | 33.726374 / 39.498820 / 30.604167 | 29.479551 / 32.381563 / 27.902402 | — |
| M1 construction | — | — | 12.127804 / 15.836329 / 10.953909 | 11.166169 / 13.099467 / 10.564025 | — |
| M1 first exec | — | — | 10.298926 / 13.179379 / 9.510753 | 9.592210 / 11.499796 / 9.053482 | — |
| M1 import-only child | — | — | 33.722417 / 37.581211 / 30.627090 | 29.491853 / 32.215180 / 28.027627 | — |
| M2 warm construction | 0.37 | 0.20 | 0.718011 / 1.966021 / 0.615659 | 0.700569 / 1.722783 / 0.623063 | Miss |
| M3a warm async exec | 0.35 | 0.07 | 0.078678 / 0.156555 / 0.073258 | 0.077646 / 0.149872 / 0.072767 | Miss |
| M3a warm sync exec | — | — | 0.080201 / 0.155893 / 0.073108 | 0.076243 / 0.142609 / 0.072456 | — |
| M_host warm custom call | — | — | 0.189858 / 0.411675 / 0.148139 | 0.172590 / 0.373864 / 0.146115 | — |
| M5 RSS delta, B | 35,500,000 | 10,000,000 | 13,488,128 | 12,875,776 | Miss |

### Repetition medians

| Metric | Unminified runs 1–3 | Shipping minified runs 1–3 |
|---|---:|---:|
| M1 cold total | 53.399501 / 58.154155 / 57.322936 | 53.064470 / 50.074618 / 50.362844 |
| M1 import (cold-full) | 31.777385 / 34.368347 / 33.726374 | 30.925147 / 29.269340 / 29.479551 |
| M1 construction | 11.604343 / 12.310838 / 12.127804 | 11.464259 / 10.970405 / 11.166169 |
| M1 first exec | 9.907334 / 10.497115 / 10.298926 | 9.784483 / 9.507952 / 9.592210 |
| M1 import-only child | 32.439717 / 33.863974 / 33.722417 | 30.373643 / 29.491853 / 29.411953 |
| M2 warm construction | 0.718011 / 0.714735 / 0.727640 | 0.708294 / 0.700418 / 0.700569 |
| M3a warm async exec | 0.078247 / 0.078678 / 0.079139 | 0.077646 / 0.076554 / 0.078428 |
| M3a warm sync exec | 0.078047 / 0.080201 / 0.081614 | 0.077015 / 0.076243 / 0.076143 |
| M_host warm custom call | 0.198053 / 0.189858 / 0.178966 | 0.174358 / 0.172590 / 0.165612 |
| M5 RSS delta, B | 13,555,712 / 13,363,200 / 13,488,128 | 12,972,032 / 12,875,776 / 12,382,208 |

## Artifact sizes

Each pair gives raw / gzip bytes. The unminified tree starts from the shipping package's offline npm pack manifest and receives regenerated glue from the same component. The driver counts every `.js` entry in each candidate's offline `npm pack --dry-run --json` manifest and applies gzip level 9 to each file separately. Both candidates share the same Wasm build.

| Wasm artifact | Raw / gzip bytes | Result |
|---|---:|---|
| Loader core (M6-wasm) | 236,280 / 85,530 | Pass |
| Linked core | 242,086 / 88,211 | — |
| Component | 266,541 / 93,474 | — |

| Shipped JS group | Unminified | Shipping minified |
|---|---:|---:|
| Generated glue | 565,157 / 63,043 | 273,336 / 45,167 |
| Registry | 54 / 74 | 54 / 74 |
| Other browser-reachable entry code | 69,100 / 22,669 | 69,100 / 22,669 |
| Node-only | 1,790 / 853 | 1,790 / 853 |
| All shipped JS (M6-js) | 636,101 / 86,639 | 344,280 / 68,763 |

The minified build stays selected. It reduced median cold start by 6.960092 ms in this series. The Annex H provisional browser-reachable budget is 45,000 B raw against 634,311 / 342,490 B unminified / minified. Node-only JS is within 40,000 B raw. Both whole-package gzip totals exceed 30,000 B.

### wasm-opt

**Not measured.** The owner decision on the Binaryen optimizer pin is pending. `--variant wasm-opt` emits this status and writes it to `tmp/bench-l2/wasm-opt/results.json`. Optimization flags, size deltas, and timing deltas are pending. The build leaves `wasmOpt` disabled.

### v1 size projection

The additions are planning estimates in bytes. Command rows count shared runners and parsers once.

| Kernel contribution | Raw bytes | Gzip bytes |
|---|---:|---:|
| L2 loader core, measured | 236,280 | 85,530 |
| L3–L6 language and VFS | 400,000 | 160,000 |
| Tier-1 commands | 280,000 | 112,000 |
| awk, sed and jq | 400,000 | 160,000 |
| yq formats | 230,000 | 92,000 |
| Archives and compression | 180,000 | 72,000 |
| Projected v1 loader core | 1,726,280 | 681,530 |

Recommend owner review of a Cargo-feature `slim` profile. The projected raw size exceeds 1,500,000 B.

## Verification

- `make check` passed G1–G8, K1, native Rust tests, bindings regeneration, the packed consumers, and the Node suite with 256 passes and 9 existing TODOs.
- The 30 committed L2 oracle cases passed. Child-process regressions enforce bounded wall time for shared-prefix variable lookup and restoration, relative commands under a large cwd, long PATH and IFS processing, and pipeline abort and deadline handling. The stdin tests cover an oversized input following a live-byte failure and an oversized input with a blank script. The recursion diagnostic survived full and zero output budgets.
- `harness check scope` passed C2.
- Raw samples are in `tmp/bench-l2/committed/results.json` and `tmp/bench-l2/unminified/results.json`. The reference timings use the L2 specification. This lane replayed the committed oracle snapshots.

## L2c rerun on the packed default release (superseded)

**No-go (kernel miss, superseded).** The packed default release missed the M1 cold-start and M5 RSS kernel budgets. Superseded by the fix rerun below.

`node tools/measure-l2.mjs --variant committed` ran the full Gate L2 protocol against the installed packed default release (`@sentropic/bash` as packed, minified, installed offline), with the installed `@sentropic/bash-jco` package as the matching Option D control. `make check` is green (G1–G8, K1, native Rust tests, bindings regeneration) including the 30/30 L2 parity replay on the first-party binding and on each packed package, and `harness check scope` passes. Raw data: `tmp/bench-l2/committed/results.json`.

### Revision and protocol (L2c)

| Field | Measured value |
|---|---|
| OS kernel | Linux 7.0.0-43-generic |
| CPU | AMD RYZEN AI MAX+ 395 w/ Radeon 8060S |
| Node | v22.22.1 |
| Rust | rustc 1.96.0 (ac68faa20 2026-05-25) |
| wasm-tools | wasm-tools 1.263.0 (7a2fa422c 2026-10-30) |
| Binaryen | 132.0.0 in the transpiler tool tree, unpinned for core optimization |
| Git | `2db1506` plus the `tmp/`-creation fix (now `a8890d6`), `dirty = true` (uncommitted scratch outputs only; artifacts byte-identical to the committed tree) |
| Loader Wasm SHA-256 | `35e3753f8070ccec72baa3a981eb7898adf426bb8ebc85312db147861138d96d` |
| Component SHA-256 | `308ec3d7b2d6414fe30dd60c9e8cb94f9ee28b8a8a96bd611b3d0e55e5b34e0d` |
| WIT | identical bytes in both packages (`wit/sentropic-bash.wit`) |
| Child environment | `LC_ALL=C`, `TZ=UTC`, worktree-local `TMPDIR` and npm cache, offline npm |

Same seeds (`0x6c320001`, `0x6c320002`, `0x6c320003`), 30 shuffled rounds per seed, 20 discarded warmups, then at least 1,000 samples and 2,000 ms per warm workload. Cold excludes process launch and includes all lazy I/O and compilation. M5 is median full RSS minus median empty RSS per seed.

### Snapshot invariants (L2c section 4 and 8)

The default shell restores from a build-matched passive image via the private core export `__restore_default() -> i64` (invisible to the WIT). Capture ran through the first-party adapter with production lowering and allocation order (`configure(268435456)`, `Vfs.create(134217728)`, `contain` default shell), twice, byte-identical.

- Stack pointer back at its initial value 1,048,576; the single mutable global is the stack pointer. No `table.set/grow/fill/copy/init` in the core. Quiescence held at capture: zero live borrows/fibers/pending host calls/deferred frees, `headroom().used() == 0`, reserve closed, `LOWERING == [None; 3]`.
- Initial page count 17, final page count 19 (both within the 268,435,456 B cap). Changed ranges: 2,172, sorted, bounded, disjoint, including nonzero-to-zero words; image 4,564 B in one passive segment. No shipped JS pointer constants, `refs` array, memory image or pointer-bearing manifest.
- Observed handles: Vfs id 1 and Shell id 2 (distinct, right kinds, claimed exactly once). Resource count 2; zero spare stores across two restores. Allocator usage at capture: used 8,202 B, high-water 8,847 B, ceiling 268,435,456 B.
- Snapshot size delta: plain linked core 242,534 B raw to augmented 276,760 B raw (+34,226 B); shipped loader core 270,954 B raw / 97,765 B gzip.

### Timing and memory (L2c)

Median / p95 / minimum per metric; reference values from the L2 specification. The verdict compares unrounded median-of-run medians against the inclusive kernel thresholds.

| Metric | just-bash 3.6.0 | Target | Default (restore) | Option D control | Result |
|---|---:|---:|---:|---:|---|
| M1 cold total | 118.8 | 25.0 (15.0 stretch) | 26.304 / 32.077 / 23.846 | 37.689 / 44.412 / 35.477 | Miss |
| M1 import (cold-full) | — | — | 12.709 / 16.156 / 11.671 | 15.896 / 19.679 / 14.488 | — |
| M1 construction | — | — | 5.545 / 7.469 / 5.063 | 11.818 / 14.786 / 11.130 | — |
| M1 first exec | — | — | 7.587 / 9.894 / 6.955 | 9.717 / 11.528 / 9.045 | — |
| M1 import-only child | — | — | 13.098 / 15.284 / 11.400 | 15.720 / 17.640 / 14.595 | — |
| M2 warm construction | 0.37 | 0.20 | 0.19677 / 0.72126 / 0.14276 | 0.73575 / 1.72580 / 0.63312 | Pass |
| M3a warm async exec | 0.35 | 0.07 | 0.04964 / 0.08832 / 0.04695 | 0.07813 / 0.14947 / 0.07278 | Pass |
| M3a warm sync exec | — | — | 0.04905 / 0.08597 / 0.04661 | 0.07710 / 0.15123 / 0.07221 | — |
| M_host warm custom call | — | — | 0.11704 / 0.22689 / 0.10690 | 0.17511 / 0.39949 / 0.14567 | — |
| M5 RSS delta, B | 35,500,000 | 10,000,000 | 10,696,704 | 5,468,160 | Miss |
| M6-wasm loader core | — | 1,500,000 raw and 700,000 gzip | 270,954 / 97,765 | 270,954 / 97,765 | Pass |

Per-seed M1 medians: 26.304 / 26.508 / 26.178. Per-seed M2 medians: 0.25360 / 0.18101 / 0.19677. Per-seed M3a medians: 0.04928 / 0.04964 / 0.04975. Per-seed M5: 10,504,192 / 10,696,704 / 10,821,632.

The restore fixed M2 (0.70 to 0.197 against the 0.20 budget) and M3a (0.078 to 0.050), and cut M1 from 50.36 to 26.30 and M5 from 12,875,776 to 10,696,704 B against the guarded L2 release. M1 still misses by 1.30 ms (compile-dominated import at 12.7 ms) and M5 by 696,704 B.

### Package split and JS budgets (L2c section 5)

Per-file raw/gzip bytes of the shipped JS (decimal). The default package alone carries the Annex H gate. Both candidate browser caps are reported (the owner choice is pending); the higher cap is not silently substituted.

| Shipped JS file | Raw | Gzip (level 9) |
|---|---:|---:|
| `dist/js/shared.js` | 63,469 | 21,264 |
| `dist/js/browser.js` | 1,692 | 796 |
| `dist/js/index.js` | 1,031 | 443 |
| `dist/js/node/load.js` | 739 | 429 |

- B (browser-reachable: `browser.js` + `shared.js`) = 65,161 B. Against B <= 45,000: miss, headroom -20,161. Against B <= 58,000: miss, headroom -7,161.
- N (remaining shipped JS) = 1,770 B against N <= 40,000: pass, headroom +38,230.
- T (B + N) = 66,931 B against T <= 60,000: miss, headroom -6,931.
- Z (per-file gzip sum) = 22,932 B against Z <= 30,000: pass, headroom +7,068.

The Option D control carries no JS gate; for the record its split is B = 313,566 (guarded jco glue 272,057 B), N = 1,770, T = 315,336, Z = 60,443.

The facades are deterministic minified ESM from one source graph (lockfile `oxc-minify`), factored into one browser-safe shared module per package with a binding-specific entry. `host/node/` keeps the synchronous deferred `process.getBuiltinModule` lookup after bundling; the browser entry and shared chunk have no transitive path to it. Declarations for both tarballs are staged directly from the root `types/**` tree; the companion keeps no separately maintained `.d.ts` files. Both packages install alone offline with empty dependencies and no install script, and each excludes the alternative binding. Pack manifests, G2/G5 on shipped paths, identical component/WIT/loader-core hashes and the local OCI payload input (the component bytes above; remote OCI verification stays at the release gate) are asserted by the pack tests. Real-browser timing stays with L19.

### wasm-opt

**Not measured.** Binaryen 132.0.0 is present only in the transpiler tool tree and is not pinned for offline core optimization, so `wasmOpt` stays `false` per the unapproved arm. `--variant wasm-opt` records this status. Optimization flags, size deltas and timing deltas are pending the owner pin; the build ships the verified no-opt release.

### v1 size projection (L2c section 6, snapshot counted once)

| Kernel contribution | Raw bytes | Gzip bytes |
|---|---:|---:|
| L2c loader core, measured | 270,954 | 97,765 |
| L3–L6 language and VFS | 400,000 | 160,000 |
| Tier-1 commands | 280,000 | 112,000 |
| awk, sed and jq | 400,000 | 160,000 |
| yq formats | 230,000 | 92,000 |
| Archives and compression | 180,000 | 72,000 |
| Projected v1 loader core | 1,760,954 | 693,765 |

Recommend owner review of a Cargo-feature `slim` profile. The projected raw size exceeds 1,500,000 B; the projected gzip size fits 700,000 B.

### Verification (L2c)

- `make check` green: G1–G8, K1, native Rust tests, bindings regeneration, both packed entry smoke tests, and the Node suite with 332 passes and 9 existing TODOs (0 failures). The L2 parity replay passes 30/30 on the first-party binding, the guarded jco binding, and each installed package. All four limit profiles pass on each installed package, and the L2b differential suite passes.
- Gate logic and exit gates 1–4 are covered by `test/snapshot.test.mjs` (15 tests: predicate, equivalence, isolation, refusals, growth, disposal, trap, staged browser restore, precompile provenance, jco ordinary path, logger delivery, image shape) and `test/pack.test.mjs` (10 tests: manifests, offline install, ESM/CJS/browser, declarations, hashes, G2/G5, both replay totals, all profiles).
- `harness check scope` passed C2; `harness check branch` passed C1.
- Raw samples are in `tmp/bench-l2/committed/results.json` (default install and Option D control).

## L2c fix rerun on the packed default release (superseded)

**Go on kernel, owner review of the JS budget (JS-only miss).** All kernel thresholds pass; browser JS exceeds 45,000 B (and 58,000 B) and total JS exceeds 60,000 B. W4 can proceed. Superseded.

`node tools/measure-l2.mjs --variant committed` ran the full Gate L2 protocol on the installed packed default release with the installed `@sentropic/bash-jco` control, after the PR #16 fix (TOCTOU single-read, ceiling, holder cleanup, coalesced snapshot, flattened bundle, lazy shellConfig, pooled codec, no-freeze descriptors) plus the fix-2 bundler cleanup (dead-code removal, keyword-regex hardening, flattener fixtures). `make check` is green (G1–G8, K1, Rust tests, bindings regen, 30/30 parity on both bindings and both packages). Raw data: `tmp/bench-l2/committed/results.json`.

### Revision and protocol (fix)

| Field | Measured value |
|---|---|
| OS kernel | Linux 7.0.0-43-generic |
| CPU | AMD RYZEN AI MAX+ 395 w/ Radeon 8060S |
| Node | v22.22.1 |
| Rust | rustc 1.96.0 (ac68faa20 2026-05-25) |
| wasm-tools | wasm-tools 1.263.0 (7a2fa422c 2026-10-30) |
| Binaryen | 132.0.0 in the transpiler tool tree, unpinned for core optimization |
| Git | `7576dc6` (bundler dead-code removal, keyword-regex hardening, flattener fixtures), `dirty = false` |
| Loader Wasm SHA-256 | `d78254338163a0a496e3de2885d7e5af419e2e428d48710124eea7989234a3ec` |
| Child environment | `LC_ALL=C`, `TZ=UTC`, worktree-local `TMPDIR` and npm cache, offline npm |

Same seeds (`0x6c320001`, `0x6c320002`, `0x6c320003`), 30 shuffled rounds per seed, 20 discarded warmups, then at least 1,000 samples and 2,000 ms per warm workload.

### Snapshot invariants (fix)

- Stack pointer back at 1,048,576; single mutable global is the stack pointer. No table mutation. Quiescence held at capture.
- Initial page count 17, final page count 19 (within 268,435,456 B). Changed ranges: 22, sorted, bounded, disjoint, including nonzero-to-zero words; image 15,477 B in one passive segment. No shipped JS pointer constants.
- Observed handles: Vfs id 1 and Shell id 2 (distinct, right kinds, claimed once). Resource count 2; zero spare stores. Allocator usage: used 8,202 B, high-water 8,847 B, ceiling 268,435,456 B.
- Snapshot size delta: shipped loader core 252,632 B raw / 88,621 B gzip (was 270,954 / 97,765; −18,322 B raw from 2,172 to 22 `memory.init` ops).

### Timing and memory (fix)

Median / p95 / minimum per metric; the verdict compares unrounded median-of-run medians against the inclusive kernel thresholds.

| Metric | just-bash 3.6.0 | Target | Default (restore) | Option D control | Result |
|---|---:|---:|---:|---:|---|
| M1 cold total | 118.8 | 25.0 (15.0 stretch) | 21.420 / 23.691 / 20.042 | 36.003 / 39.382 / 34.632 | Pass |
| M1 import (cold-full) | — | — | 10.434 / 12.862 / 9.757 | 15.099 / 17.239 / 14.360 | — |
| M1 construction | — | — | 3.505 / 4.389 / 3.272 | 11.598 / 13.040 / 11.126 | — |
| M1 first exec | — | — | 7.309 / 9.780 / 7.002 | 9.331 / 10.651 / 9.043 | — |
| M1 import-only child | — | — | 10.522 / 13.384 / 9.895 | 15.103 / 17.024 / 14.162 | — |
| M2 warm construction | 0.37 | 0.20 | 0.12117 / 0.58085 / 0.09869 | 0.70611 / 1.65063 / 0.61981 | Pass |
| M3a warm async exec | 0.35 | 0.07 | 0.04628 / 0.07336 / 0.04372 | 0.07643 / 0.15763 / 0.07228 | Pass |
| M3a warm sync exec | — | — | 0.04447 / 0.06943 / 0.04228 | 0.07704 / 0.14975 / 0.07229 | — |
| M_host warm custom call | — | — | 0.10968 / 0.19502 / 0.10174 | 0.17174 / 0.37244 / 0.14530 | — |
| M5 RSS delta, B | 35,500,000 | 10,000,000 | 4,200,448 | 5,654,528 | Pass |
| M6-wasm loader core | — | 1,500,000 raw and 700,000 gzip | 252,632 / 88,621 | 252,632 / 88,621 | Pass |

Per-seed M1 medians: 21.280 / 21.420 / 22.203. Per-seed M2 medians: 0.12413 / 0.11452 / 0.12117. Per-seed M3a medians: 0.04628 / 0.04630 / 0.04558. Per-seed M5: 4,153,344 / 4,200,448 / 4,347,904.

### Package split and JS budgets (fix)

| Shipped JS file | Raw | Gzip (level 9) |
|---|---:|---|
| `dist/js/shared.js` | 61,210 | 20,440 |
| `dist/js/browser.js` | 1,692 | 796 |
| `dist/js/index.js` | 1,031 | 443 |
| `dist/js/node/load.js` | 739 | 429 |

- B (browser-reachable: `browser.js` + `shared.js`) = 62,902 B. Against B <= 45,000: miss, headroom −17,902. Against B <= 58,000: miss, headroom −4,902.
- N (remaining shipped JS) = 1,770 B against N <= 40,000: pass, headroom +38,230.
- T (B + N) = 64,672 B against T <= 60,000: miss, headroom −4,672.
- Z (per-file gzip sum) = 22,108 B against Z <= 30,000: pass, headroom +7,892.

The Option D control carries no JS gate; for the record its split is B = 311,691, N = 1,770, T = 313,461, Z = 59,773.

### wasm-opt

**Not measured.** Binaryen 132.0.0 is present only in the transpiler tool tree and is not pinned for offline core optimization, so `wasmOpt` stays `false` per the unapproved arm.

### v1 size projection (fix, snapshot counted once)

| Kernel contribution | Raw bytes | Gzip bytes |
|---|---|---:|
| L2c fix loader core, measured | 252,632 | 88,621 |
| L3–L6 language and VFS | 400,000 | 160,000 |
| Tier-1 commands | 280,000 | 112,000 |
| awk, sed and jq | 400,000 | 160,000 |
| yq formats | 230,000 | 92,000 |
| Archives and compression | 180,000 | 72,000 |
| Projected v1 loader core | 1,742,632 | 684,621 |

Recommend owner review of a Cargo-feature `slim` profile. The projected raw size exceeds 1,500,000 B; the projected gzip size fits 700,000 B.

### Verification (fix)

- `make check` green: G1–G8, K1, native Rust tests, bindings regeneration, both packed entry smoke tests, and the Node suite with 345 passes and 9 existing TODOs (0 failures). The L2 parity replay passes 30/30 on the first-party binding, the guarded jco binding, and each installed package. All four limit profiles pass on each installed package.
- Exit gates 1–4 now covered by `test/snapshot.test.mjs` (20 tests: prior 15 plus single-read predicate, hostile-grant ordinary setup, ceiling liftBudget, holder failure cleanup, coalesced image) and `test/pack.test.mjs` (10 tests). The flattener is covered by `test/bundle-flatten.test.mjs` (6 collision-fixture tests: top-level rename, nested shadow, member/shorthand, keyword regex, string/comment/template immunity, slash class).
- Raw samples are in `tmp/bench-l2/committed/results.json` (default install and Option D control).

## L2c fix3 rerun on the packed default release (superseded)

**Go on all thresholds.** All kernel thresholds pass and all JS budgets pass against the provisional browser cap B <= 58,000 B decided by the owner on 21/11. W4 can start. This was the current verdict until the restack rerun below.

`node tools/measure-l2.mjs --variant committed` ran the full Gate L2 protocol on the installed packed default release with the installed `@sentropic/bash-jco` control, after the fix3 precompile (flat numeric/op ABI tables generated at build time from the WIT by `tools/abi-descriptors.mjs --emit`; the runtime WIT AST and layout compiler are dropped from shipped JS; G5-clean with no base64). `make check` is green (G1–G8, K1, Rust tests, bindings regen, 30/30 parity on both bindings and both packages). Raw data: `tmp/bench-l2/committed/results.json`.

### Revision and protocol (fix3)

| Field | Measured value |
|---|---|
| OS kernel | Linux 7.0.0-43-generic |
| CPU | AMD RYZEN AI MAX+ 395 w/ Radeon 8060S |
| Node | v22.22.1 |
| Rust | rustc 1.96.0 (ac68faa20 2026-05-25) |
| wasm-tools | wasm-tools 1.263.0 (7a2fa422c 2026-10-30) |
| Binaryen | 132.0.0 in the transpiler tool tree, unpinned for core optimization |
| Git | `4fd6882d1233`, `dirty = true` (worktree fix3 changes; artifacts byte-identical to the committed tree) |
| Loader Wasm SHA-256 | `d78254338163a0a496e3de2885d7e5af419e2e428d48710124eea7989234a3ec` |
| Child environment | `LC_ALL=C`, `TZ=UTC`, worktree-local `TMPDIR` and npm cache, offline npm |

Same seeds (`0x6c320001`, `0x6c320002`, `0x6c320003`), 30 shuffled rounds per seed, 20 discarded warmups, then at least 1,000 samples and 2,000 ms per warm workload.

### Snapshot invariants (fix3)

- Stack pointer back at 1,048,576; single mutable global is the stack pointer. No table mutation. Quiescence held at capture.
- Initial page count 17, final page count 19 (within 268,435,456 B). Changed ranges: 22, sorted, bounded, disjoint, including nonzero-to-zero words; image 15,477 B in one passive segment. No shipped JS pointer constants.
- Observed handles: Vfs id 1 and Shell id 2 (distinct, right kinds, claimed once). Resource count 2; zero spare stores. Allocator usage: used 8,202 B, high-water 8,847 B, ceiling 268,435,456 B.
- Shipped loader core 252,632 B raw / 88,621 B gzip (unchanged; the saving is JS-only).

### Timing and memory (fix3)

Median / p95 / minimum per metric; the verdict compares unrounded median-of-run medians against the inclusive kernel thresholds.

| Metric | just-bash 3.6.0 | Target | Default (restore) | Option D control | Result |
|---|---:|---:|---:|---:|---|
| M1 cold total | 118.8 | 25.0 (15.0 stretch) | 20.937 / 24.155 / 19.878 | 36.367 / 42.538 / 34.620 | Pass |
| M1 import (cold-full) | — | — | 9.801 / 12.536 / 9.265 | 14.893 / 17.199 / 14.048 | — |
| M1 construction | — | — | 3.562 / 4.491 / 3.308 | 11.602 / 13.018 / 11.128 | — |
| M1 first exec | — | — | 7.395 / 9.693 / 7.027 | 9.616 / 11.044 / 9.223 | — |
| M1 import-only child | — | — | 9.692 / 12.654 / 9.120 | 15.003 / 17.668 / 14.272 | — |
| M2 warm construction | 0.37 | 0.20 | 0.12071 / 0.57795 / 0.09860 | 0.72266 / 1.65705 / 0.62602 | Pass |
| M3a warm async exec | 0.35 | 0.07 | 0.04576 / 0.07440 / 0.04365 | 0.07653 / 0.15056 / 0.07212 | Pass |
| M3a warm sync exec | — | — | 0.04519 / 0.07377 / 0.04301 | 0.07627 / 0.15137 / 0.07146 | — |
| M_host warm custom call | — | — | 0.10836 / 0.20397 / 0.10069 | 0.17523 / 0.38733 / 0.14441 | — |
| M5 RSS delta, B | 35,500,000 | 10,000,000 | 4,102,144 | 5,431,296 | Pass |
| M6-wasm loader core | — | 1,500,000 raw and 700,000 gzip | 252,632 / 88,621 | 252,632 / 88,621 | Pass |

Per-seed M1 medians: 20.937 / 21.133 / 20.737. Per-seed M2 medians: 0.11579 / 0.12071 / 0.12224. Per-seed M3a medians: 0.04576 / 0.04554 / 0.04666. Per-seed M5: 4,102,144 / 3,981,312 / 4,153,344.

### Package split and JS budgets (fix3)

| Shipped JS file | Raw | Gzip (level 9) |
|---|---:|---:|
| `dist/js/shared.js` | 56,214 | 20,348 |
| `dist/js/browser.js` | 1,692 | 796 |
| `dist/js/index.js` | 1,031 | 443 |
| `dist/js/node/load.js` | 739 | 429 |

- B (browser-reachable: `browser.js` + `shared.js`) = 57,906 B. Against the provisional B <= 58,000 (owner 21/11): pass, headroom +94.
- N (remaining shipped JS) = 1,770 B against N <= 40,000: pass, headroom +38,230.
- T (B + N) = 59,676 B against T <= 60,000: pass, headroom +324.
- Z (per-file gzip sum) = 22,016 B against Z <= 30,000: pass, headroom +7,984.

The Option D control carries no JS gate; for the record its split is B = 311,691, N = 1,770, T = 313,461, Z = 59,773.

### wasm-opt

**Not measured.** Binaryen 132.0.0 is present only in the transpiler tool tree and is not pinned for offline core optimization, so `wasmOpt` stays `false` per the unapproved arm.

### v1 size projection (fix3, snapshot counted once)

| Kernel contribution | Raw bytes | Gzip bytes |
|---|---|---:|
| L2c fix3 loader core, measured | 252,632 | 88,621 |
| L3–L6 language and VFS | 400,000 | 160,000 |
| Tier-1 commands | 280,000 | 112,000 |
| awk, sed and jq | 400,000 | 160,000 |
| yq formats | 230,000 | 92,000 |
| Archives and compression | 180,000 | 72,000 |
| Projected v1 loader core | 1,742,632 | 684,621 |

Recommend owner review of a Cargo-feature `slim` profile. The projected raw size exceeds 1,500,000 B; the projected gzip size fits 700,000 B.

### Verification (fix3)

- `make check` green: G1–G8, K1, native Rust tests, bindings regeneration, both packed entry smoke tests, and the Node suite with 345 passes and 9 existing TODOs (0 failures). The L2 parity replay passes 30/30 on the first-party binding, the guarded jco binding, and each installed package. All four limit profiles pass on each installed package, and the L2b differential suite passes 3/3 (plus the large-read case).
- Gate logic enforces the provisional B <= 58,000 B cap decided by the owner on 21/11 (`tools/measure-l2.mjs` and `test/measure-l2.test.mjs`); the drift suite pins both `descriptors.js` and `tables.js` to the WIT (`test/abi/drift.test.mjs`).
- Raw samples were in `tmp/bench-l2/committed/results.json` (default install and Option D control), overwritten by the restack rerun below.

## L2c restack rerun on the rebased tree (superseded)

**No-go (kernel miss on M1/M5 plus JS-only miss on B/T/Z, superseded).** Rebasing onto `origin/main` pulls the L7b/L7c host code into the shipped graph: the shared chunk grows with the fs-batch driver paths and the larger facade, and the packed default now ships the four mirrored node adapters. Cold import (+27 ms) and first-exec RSS (+8.9 MB) miss M1/M5; browser JS, total JS and gzip miss B/T/Z. M2/M3a/M6-wasm and every kernel size threshold still pass, and the restore path still wins (default construction 4.3 ms vs 11.8 ms on the Option D control). Superseded by the fix4 rerun below.

`node tools/measure-l2.mjs --variant committed` ran the full Gate L2 protocol on the installed packed default release with the installed `@sentropic/bash-jco` control, on the rebased tree with the restack fixes. `make check` is green (G1–G8, K1, Rust tests, 420 Node passes with 0 failures, 30/30 parity on both bindings and both installed packages). Raw data: `tmp/bench-l2/committed/results.json` (overwrites the fix3 raw data).

### Revision and protocol (restack)

| Field | Measured value |
|---|---|
| OS kernel | Linux 7.0.0-43-generic |
| CPU | AMD RYZEN AI MAX+ 395 w/ Radeon 8060s |
| Node | v22.22.1 |
| Rust | rustc 1.96.0 (ac68faa20 2026-05-25) |
| wasm-tools | wasm-tools 1.263.0 (7a2fa422c 2026-10-30) |
| Binaryen | 132.0.0 in the transpiler tool tree, unpinned for core optimization |
| Git | `67ab9930695e758822830efef7632cf26945ed49`, `dirty = true` (uncommitted restack resolutions and rebase fixes) |
| Loader Wasm SHA-256 | `ebe2033e7b51e6dcb00e01519c25b158a9275c180cd669bdb987e243be2567cc` |
| Child environment | `LC_ALL=C`, `TZ=UTC`, worktree-local `TMPDIR` and npm cache, offline npm |

Same seeds (`0x6c320001`, `0x6c320002`, `0x6c320003`), 30 shuffled rounds per seed, 20 discarded warmups, then at least 1,000 samples and 2,000 ms per warm workload.

### Snapshot invariants (restack)

- Stack pointer back at 1,048,576; single mutable global is the stack pointer. No table mutation. Quiescence held at capture.
- Initial page count 17, final page count 19 (within 268,435,456 B). Changed ranges: 22, sorted, bounded, disjoint, including nonzero-to-zero words; image 15,510 B in one passive segment. No shipped JS pointer constants.
- Observed handles: Vfs id 1 and Shell id 2 (distinct, right kinds, claimed once). Resource count 2; zero spare stores. Allocator usage: used 8,226 B, high-water 8,871 B, ceiling 268,435,456 B.
- Shipped loader core 263,883 B raw / 92,193 B gzip (up from fix3: the L7c kernel stores and checks add ~11 KB raw).

### Timing and memory (restack)

Median / p95 / minimum per metric; the verdict compares unrounded median-of-run medians against the inclusive kernel thresholds.

| Metric | just-bash 3.6.0 | Target | Default (restore) | Option D control | Result |
|---|---:|---:|---:|---:|---:|
| M1 cold total | 118.8 | 25.0 (15.0 stretch) | 49.061 / 54.142 / 45.530 | 64.542 / 70.499 / 59.514 | Miss |
| M1 import (cold-full) | — | — | 36.738 / 40.557 / 34.122 | 42.280 / 47.784 / 39.021 | — |
| M1 construction | — | — | 4.297 / 5.319 / 3.903 | 11.833 / 14.975 / 11.230 | — |
| M1 first exec | — | — | 7.580 / 9.398 / 7.235 | 9.565 / 11.513 / 8.995 | — |
| M1 import-only child | — | — | 36.544 / 43.058 / 34.340 | 41.857 / 46.389 / 39.466 | — |
| M2 warm construction | 0.37 | 0.20 | 0.12921 / 0.60489 / 0.10527 | 0.73077 / 2.01802 / 0.63877 | Pass |
| M3a warm async exec | 0.35 | 0.07 | 0.04564 / 0.07789 / 0.04342 | 0.07755 / 0.15342 / 0.07291 | Pass |
| M3a warm sync exec | — | — | 0.04525 / 0.07589 / 0.04317 | 0.07898 / 0.15414 / 0.07155 | — |
| M_host warm custom call | — | — | 0.11025 / 0.21369 / 0.10141 | 0.17248 / 0.42831 / 0.14516 | — |
| M5 RSS delta, B | 35,500,000 | 10,000,000 | 13,017,088 | 14,534,656 | Miss |
| M6-wasm loader core | — | 1,500,000 raw and 700,000 gzip | 263,883 / 92,193 | 263,883 / 92,193 | Pass |

Per-seed M1 medians: 47.009 / 49.061 / 50.762. Per-seed M2 medians: 0.13097 / 0.12921 / 0.12722. Per-seed M3a medians: 0.04599 / 0.04514 / 0.04564. Per-seed M5: 13264896 / 12623872 / 13017088.

### Package split and JS budgets (restack)

| Shipped JS file | Raw | Gzip (level 9) |
|---|---:|---:|
| `dist/js/shared.js` | 67,313 | 23,886 |
| `dist/js/browser.js` | 1,692 | 796 |
| `dist/js/index.js` | 1,124 | 478 |
| `dist/js/node/load.js` | 739 | 429 |
| `dist/js/node/fs-errors.js` | 1,257 | 667 |
| `dist/js/node/host-paths.js` | 5,914 | 2,495 |
| `dist/js/node/overlay-fs.js` | 10,360 | 3,907 |
| `dist/js/node/read-write-fs.js` | 10,146 | 3,686 |

- B (browser-reachable: `browser.js` + `shared.js`) = 69,005. Against B <= 45,000: miss, headroom −24,005. Against the provisional B <= 58,000 (owner 21/11): miss, headroom −11,005. The L7b/L7c host modules in the browser closure add 11,099 B to `shared.js` over fix3.
- N (remaining shipped JS) = 29,540 against N <= 40,000: pass, headroom +10,460. The four mirrored node adapters add 27,677 B over fix3.
- T (B + N) = 98,545 against T <= 60,000: miss, headroom −38,545.
- Z (per-file gzip sum) = 36,344 against Z <= 30,000: miss, headroom −6,344.

The Option D control carries no JS gate; for the record its split is B = 322,852, N = 29,540, T = 352,392, Z = 73,947.

### wasm-opt

**Not measured.** Binaryen 132.0.0 is present only in the transpiler tool tree and is not pinned for offline core optimization, so `wasmOpt` stays `false` per the unapproved arm.

### v1 size projection (restack, snapshot counted once)

| Kernel contribution | Raw bytes | Gzip bytes |
|---|---|---:|
| L2c restack loader core, measured | 263,883 | 92,193 |
| L3–L6 language and VFS | 400,000 | 160,000 |
| Tier-1 commands | 280,000 | 112,000 |
| awk, sed and jq | 400,000 | 160,000 |
| yq formats | 230,000 | 92,000 |
| Archives and compression | 180,000 | 72,000 |
| Projected v1 loader core | 1,753,883 | 688,193 |

Recommend owner review of a Cargo-feature `slim` profile. The projected raw size exceeds 1,500,000 B; the projected gzip size fits 700,000 B.

### Verification (restack)

- `make check` green: G1–G8, K1, native Rust tests, bindings regeneration, both packed entry smoke tests, and the Node suite with 420 passes and 0 failures. The L2 parity replay passes 30/30 on the first-party binding, the guarded jco binding, and each installed package. All four limit profiles pass on each installed package, and the L7b/L7c suites pass in full.
- Gate logic enforces the provisional B <= 58,000 B cap decided by the owner on 21/11 (`tools/measure-l2.mjs` and `test/measure-l2.test.mjs`); the drift suite pins both `descriptors.js` and `tables.js` to the WIT (`test/abi/drift.test.mjs`).
- Raw samples were in `tmp/bench-l2/committed/results.json` (default install and Option D control), overwritten by the fix4 rerun below.

## L2c fix4 rerun on the cold-path fix (superseded)

**Go on kernel, owner review of the JS budget (JS-only miss on T/Z; B and N pass, superseded).** Making Node built-ins (`node:fs`, `node:path`, `node:crypto`, `node:util`) lazy via `process.getBuiltinModule`, moving extension/membrane/fs-batch machinery into the lazy `dist/js/core/ext.js` chunk (`import("./ext.js")`), flattening the Node adapters into `dist/js/node/adapters.js`, and deduplicating layout seeding in `facade.js` restores all kernel thresholds (`M1` 23.236 ms <= 25.0, `M5` 4,231,168 B <= 10,000,000) and brings both `B` (57,627 B <= 58,000 B) and `N` (39,835 B <= 40,000 B) under their caps. Total raw JS `T` = `B + N` = 97,462 B exceeds the pre-L7b 60,000 B cap (inconsistent with `B <= 58 KB` + `N <= 40 KB`), and `Z` = 35,382 B exceeds 30,000 B due to L7b/L7c adapters and `ext.js`. Superseded by the fix5 rerun below.

`node tools/measure-l2.mjs --variant committed` ran the full Gate L2 protocol on the installed packed default release with the installed `@sentropic/bash-jco` control. Raw data: `tmp/bench-l2/committed/results.json`.

### Revision and protocol (fix4)

| Field | Measured value |
|---|---|
| OS kernel | Linux 7.0.0-43-generic |
| CPU | AMD RYZEN AI MAX+ 395 w/ Radeon 8060S |
| Node | v22.22.1 |
| Rust | rustc 1.96.0 (ac68faa20 2026-05-25) |
| wasm-tools | wasm-tools 1.263.0 (7a2fa422c 2026-10-30) |
| Binaryen | 132.0.0 in the transpiler tool tree, unpinned for core optimization |
| Git | `149ca32f5d3fba880237420f81979327f3ab894a`, `dirty = true` (worktree fix4 changes) |
| Loader Wasm SHA-256 | `ebe2033e7b51e6dcb00e01519c25b158a9275c180cd669bdb987e243be2567cc` |
| Child environment | `LC_ALL=C`, `TZ=UTC`, worktree-local `TMPDIR` and npm cache, offline npm |

Same seeds (`0x6c320001`, `0x6c320002`, `0x6c320003`), 30 shuffled rounds per seed, 20 discarded warmups, then at least 1,000 samples and 2,000 ms per warm workload.

### Timing and memory (fix4)

Median / p95 / minimum per metric; the verdict compares unrounded median-of-run medians against the inclusive kernel thresholds.

| Metric | just-bash 3.6.0 | Target | Default (restore) | Option D control | Result |
|---|---:|---:|---:|---:|---|
| M1 cold total | 118.8 | 25.0 (15.0 stretch) | 23.236 / 29.303 / 22.071 | 39.307 / 44.725 / 36.864 | Pass |
| M1 import (cold-full) | — | — | 11.448 / 14.740 / 10.867 | 16.830 / 20.248 / 15.823 | — |
| M1 construction | — | — | 4.118 / 5.600 / 3.861 | 11.964 / 15.216 / 11.495 | — |
| M1 first exec | — | — | 7.614 / 9.138 / 7.162 | 9.681 / 12.207 / 9.275 | — |
| M1 import-only child | — | — | 11.629 / 13.430 / 10.697 | 17.007 / 20.854 / 15.922 | — |
| M2 warm construction | 0.37 | 0.20 | 0.12902 / 0.60737 / 0.10474 | 0.75272 / 1.90277 / 0.63649 | Pass |
| M3a warm async exec | 0.35 | 0.07 | 0.04598 / 0.08159 / 0.04372 | 0.07969 / 0.16787 / 0.07396 | Pass |
| M3a warm sync exec | — | — | 0.04544 / 0.07759 / 0.04315 | 0.07905 / 0.15831 / 0.07283 | — |
| M_host warm custom call | — | — | 0.12156 / 0.24540 / 0.10820 | 0.20378 / 0.44887 / 0.15342 | — |
| M5 RSS delta, B | 35,500,000 | 10,000,000 | 4,231,168 | 5,781,504 | Pass |
| M6-wasm loader core | — | 1,500,000 raw and 700,000 gzip | 263,883 / 92,193 | 263,883 / 92,193 | Pass |

Per-seed M1 medians: 22.514 / 24.815 / 23.236. Per-seed M2 medians: 0.12792 / 0.13016 / 0.12902. Per-seed M3a medians: 0.04598 / 0.04564 / 0.04601. Per-seed M5: 4231168 / 4159488 / 4634624.

### Package split and JS budgets (fix4)

| Shipped JS file | Raw | Gzip (level 9) |
|---|---:|---:|
| `dist/js/shared.js` | 55,935 | 20,253 |
| `dist/js/browser.js` | 1,692 | 796 |
| `dist/js/index.js` | 1,117 | 471 |
| `dist/js/node/load.js` | 739 | 429 |
| `dist/js/node/adapters.js` | 26,754 | 8,807 |
| `dist/js/core/ext.js` | 11,225 | 4,626 |

- B (browser-reachable: `browser.js` + `shared.js`) = 57,627 B. Against B <= 45,000: miss, headroom −12,627. Against the provisional B <= 58,000 (owner 21/11): pass, headroom +373.
- N (remaining shipped JS: `index.js` + `node/load.js` + `node/adapters.js` + `core/ext.js`) = 39,835 B against N <= 40,000: pass, headroom +165.
- T (B + N) = 97,462 B against T <= 60,000: miss, headroom −37,462 (inconsistent with B <= 58,000 + N <= 40,000; taken to owner without cutting functionality).
- Z (per-file gzip sum) = 35,382 B against Z <= 30,000: miss, headroom −5,382.

The Option D control carries no JS gate; for the record its split is B = 311,472, N = 39,835, T = 351,307, Z = 73,160.

### Verification (fix4)

- `make check` green: G1–G8, K1, native Rust tests, bindings regeneration, both packed entry smoke tests, 30/30 parity on both bindings and both installed packages, all four limit profiles, L7b/L7c suites, and cold-path non-loading assertions.
- `harness check scope` passed C2.
- Raw samples are in `tmp/bench-l2/committed/results.json` (default install and Option D control).

## L2c fix5 rerun with lazy-chunk classification and 22/11 JS budgets (superseded)

**Provenance correction (04/12).** These numbers were measured on a dirty worktree over `7185f8a`, a pre-rebase commit that is not an ancestor of the merged PR #23 head `20dbf9d` (its rebased equivalent is `5b84c7b`). A clean rebuild of `20dbf9d`, packed and installed offline on 04/12, reproduced the loader SHA-256 `ebe2033e…`, the same five JS sizes, and M1 22.94 ms over 3 × 30 matched rounds. The GO verdict therefore stands for `20dbf9d`. Superseded by the agent entry split rerun below.

**Go on all thresholds.** All kernel thresholds pass (`M1` 22.908 ms <= 25.0, `M2` 0.12338 ms <= 0.20, `M3a` 0.04550 ms <= 0.070, `M5` 4,354,048 B <= 10,000,000, `M6-wasm` 263,883 B raw / 92,193 B gzip) and all five JS budgets settled by the owner on 22/11 pass (`B_cold` 57,627 <= 58,000 B, `Z_cold` 21,949 <= 30,000 B, `B_total` 68,852 <= 75,000 B, `Z_total` 35,382 <= 50,000 B, `T` 97,462 <= 110,000 B). `measure-l2.mjs` now classifies dynamic literal `import()` chunks (`dist/js/core/ext.js`) in the browser graph (`B_total`) and adds the warm paired `new Bash()` + first verified async echo diagnostic (`M_paired`). W4 (L3 and L8a) can start. Superseded.

`node tools/measure-l2.mjs --variant committed` ran the full Gate L2 protocol against the installed packed default release and the installed `@sentropic/bash-jco` control built from the final worktree state. Raw data: `tmp/bench-l2/committed/results.json`.

### Revision and protocol (fix5)

| Field | Measured value |
|---|---|
| OS kernel | Linux 7.0.0-43-generic |
| CPU | AMD RYZEN AI MAX+ 395 w/ Radeon 8060S |
| Node | v22.22.1 |
| Rust | rustc 1.96.0 (ac68faa20 2026-05-25) |
| wasm-tools | wasm-tools 1.263.0 (7a2fa422c 2026-10-30) |
| Binaryen | 132.0.0 in the transpiler tool tree, unpinned for core optimization |
| Git | `7185f8adc57bc5f0a0311db699b815007a89ad3b` plus the worktree fix5 changes, `dirty = true` (lane mechanics forbid `git add`/`git commit`; artifacts built from the final worktree state) |
| Loader Wasm SHA-256 | `ebe2033e7b51e6dcb00e01519c25b158a9275c180cd669bdb987e243be2567cc` |
| Component SHA-256 | `ccb8e8e613fffd3ee510c2bc91f409c6b8475fd86a1a478e17f8adb834c8dc68` |
| Child environment | `LC_ALL=C`, `TZ=UTC`, worktree-local `TMPDIR` and npm cache, offline npm |

Same seeds (`0x6c320001`, `0x6c320002`, `0x6c320003`), 30 shuffled cold rounds per seed. Warm workloads (`M2`, `M_paired`, `M3a`, `M3aSync`, `M_host`) run in shuffled order per seed inside independent child processes with 20 discarded warmups, one `globalThis.gc()` + `setImmediate` yield for queued finalizers, then at least 1,000 samples over at least 2,000 ms under normal GC (no constructor retention).

### Snapshot invariants (fix5)

- Stack pointer back at 1,048,576; the single mutable global is the stack pointer. No `table.set/grow/fill/copy/init` or `elem.drop` in the core. Quiescence held at capture (`__snapshot_probe() == 7n`, zero live borrows/fibers/pending host calls/deferred frees).
- Initial page count 17, final page count 19 (both within 268,435,456 B). Changed ranges: 22, sorted, bounded, disjoint, including nonzero-to-zero words; image 15,510 B in one passive segment. No shipped JS pointer constants.
- Observed handles: Vfs (`rep = 1181232`) and Shell (`rep = 1184928`), distinct, right kinds, host-owned, resource count 2, zero spare stores. Allocator usage at capture: used 8,226 B, high-water 8,871 B, ceiling 268,435,456 B.
- Shipped loader core 263,883 B raw / 92,193 B gzip (augmented linked core `dist/kernel.core.wasm` 269,689 B raw; component `dist/kernel.component.wasm` 294,144 B raw / 100,209 B gzip).

### Timing and memory (fix5)

Median / p95 / minimum per metric in milliseconds (bytes for M5 and M6-wasm); the verdict compares unrounded median-of-run medians against the inclusive kernel thresholds.

| Metric | just-bash 3.6.0 | Target | Default (restore) | Option D control | Result |
|---|---:|---:|---:|---:|---|
| M1 cold total | 118.8 | 25.0 (15.0 stretch) | 22.908 / 25.884 / 21.580 | 39.786 / 43.546 / 36.967 | Pass |
| M1 import (cold-full) | — | — | 11.138 / 13.067 / 10.583 | 17.035 / 19.118 / 15.932 | — |
| M1 construction | — | — | 4.154 / 5.028 / 3.857 | 12.203 / 14.775 / 11.290 | — |
| M1 first exec | — | — | 7.373 / 8.119 / 7.108 | 9.904 / 11.472 / 9.174 | — |
| M1 import-only child | — | — | 11.139 / 13.164 / 10.469 | 17.328 / 20.189 / 15.906 | — |
| M2 warm construction | 0.37 | 0.20 | 0.12338 / 0.53257 / 0.10258 | 0.74690 / 1.80869 / 0.63025 | Pass |
| M_paired warm new+exec (diagnostic) | — | — | 0.26236 / 0.83187 / 0.19252 | 1.06630 / 2.40059 / 0.92673 | — |
| M3a warm async exec | 0.35 | 0.07 | 0.04550 / 0.07270 / 0.04337 | 0.07907 / 0.17583 / 0.07333 | Pass |
| M3a warm sync exec | — | — | 0.04535 / 0.07042 / 0.04328 | 0.07750 / 0.15277 / 0.07257 | — |
| M_host warm custom call | — | — | 0.11907 / 0.22573 / 0.10790 | 0.21197 / 0.45560 / 0.15371 | — |
| M5 RSS delta, B | 35,500,000 | 10,000,000 | 4,354,048 | 5,877,760 | Pass |
| M6-wasm loader core | — | 1,500,000 raw and 700,000 gzip | 263,883 / 92,193 | 263,883 / 92,193 | Pass |

Per-seed M1 medians (n = 30): 22.908 / 22.683 / 23.224. Per-seed M2 medians (n = 10,594 / 9,918 / 10,837): 0.12338 / 0.12869 / 0.12092. Per-seed M_paired medians (n = 5,621 / 6,074 / 5,615): 0.26236 / 0.24676 / 0.26446 (includes deferred cleanup/GC of each fresh shell). Per-seed M3a medians (n = 38,995 / 41,028 / 38,762): 0.04550 / 0.04487 / 0.04601. Per-seed M5: 4,323,328 / 4,659,200 / 4,354,048.

### Package split and JS budgets (fix5, 22/11 owner decision)

| Shipped JS file | Raw | Gzip (level 9) | Group |
|---|---:|---:|---|
| `dist/js/shared.js` | 55,935 | 20,253 | Cold path + browser static |
| `dist/js/browser.js` | 1,692 | 796 | Cold path + browser static |
| `dist/js/index.js` | 1,117 | 471 | Cold path (Node-only) |
| `dist/js/node/load.js` | 739 | 429 | Cold path (Node-only) |
| `dist/js/core/ext.js` | 11,225 | 4,626 | Browser lazy (`import("./core/ext.js")`) |
| `dist/js/node/adapters.js` | 26,754 | 8,807 | Node-only adapters |

| JS gate (22/11 owner decision) | Scope | Measured | Budget | Headroom | Result |
|---|---|---:|---:|---:|---|
| `B_cold` | Browser static closure (`browser.js` + `shared.js`) | 57,627 | <= 58,000 | +373 | Pass |
| `Z_cold` | Cold-path gzip (`browser.js` + `shared.js` + `index.js` + `node/load.js`) | 21,949 | <= 30,000 | +8,051 | Pass |
| `B_total` | Browser including lazy chunks (`B_cold` + `core/ext.js`) | 68,852 | <= 75,000 | +6,148 | Pass |
| `Z_total` | All shipped JS gzip (`Z_cold` + `core/ext.js` + `node/adapters.js`) | 35,382 | <= 50,000 | +14,618 | Pass |
| `T` | Total raw shipped JS (`B_total` + `N`) | 97,462 | <= 110,000 | +12,538 | Pass |

Remaining Node-only shipped JS `N` (`index.js` + `node/load.js` + `node/adapters.js`) = 28,610 B (`B_total + N = 68,852 + 28,610 = 97,462 = T`).

The Option D control carries no JS gate; for the record its split is `B_cold` = 311,472, `Z_cold` = 59,727, `B_total` = 322,697, `N` = 28,610, `T` = 351,307, `Z_total` = 73,160.

### wasm-opt

**Not measured.** Binaryen 132.0.0 is present only in the transpiler tool tree and is not pinned for offline core optimization, so `wasmOpt` stays `false` per the unapproved arm. `--variant wasm-opt` records this status. Optimization flags, size deltas and timing deltas remain pending an owner pin.

### v1 size projection (fix5, snapshot counted once)

| Kernel contribution | Raw bytes | Gzip bytes |
|---|---:|---:|
| L2c fix5 loader core, measured | 263,883 | 92,193 |
| L3–L6 language and VFS | 400,000 | 160,000 |
| Tier-1 commands | 280,000 | 112,000 |
| awk, sed and jq | 400,000 | 160,000 |
| yq formats | 230,000 | 92,000 |
| Archives and compression | 180,000 | 72,000 |
| Projected v1 loader core | 1,753,883 | 688,193 |

Recommend owner review of a Cargo-feature `slim` profile. The projected raw size exceeds 1,500,000 B; the projected gzip size fits 700,000 B.

### Verification (fix5)

- `make check` green: G1–G8, K1, native Rust tests, bindings regeneration, both packed entry smoke tests, and the Node suite with 435 tests (426 passes, 0 failures, 9 existing TODOs), including 30/30 parity on both bindings and both installed packages, all four limit profiles, L7b/L7c suites, cold-path non-loading assertions, `test/bundle-flatten.test.mjs` (13 tests including recursive lazy chunks, adapter/nested rewrites and destructuring/arrow/generator `collectDecls`), and `test/measure-l2.test.mjs` (7 tests including `M_paired`, `packageSplit` lazy-chunk classification, and all five 22/11 JS gates).
- `harness check scope` passed C2 (`BR23-EX2` declared in `BRANCH.md` for `spec/SPEC_EVOL_BASH_SANDBOX.md`).
- Raw samples are in `tmp/bench-l2/committed/results.json` (default install and Option D control).

## Agent entry split rerun (superseded)

**No-go: kernel miss (M1) and JS miss (B_cold).** Owner decision 04/12 moved `Bash.forAgent` and `bash.analyze` to the separate entry `@sentropic/bash/agent` (`forAgent(options)`, `analyze(bash, script)`; `./agent/browser` or the `browser` condition for the browser binding). The default entry ships no agent or analysis code and keeps the unchanged budgets. The split recovers 11,774 B of `B_cold` and brings `B_total` and `T` under budget; `B_cold` still misses by 4,478 B and `M1` by about 3 ms. No budget was changed. Superseded by the size and startup restore rerun below.

### Revision and protocol (split)

| Field | Measured value |
|---|---|
| OS kernel / CPU / Node | Linux 7.0.0-44-generic / AMD RYZEN AI MAX+ 395 (32 CPUs) / v22.22.1 |
| Git | `1299e7a` (branch `perf/gate-l2-restore`; recorded HEAD `b8713a2` adds only a spec commit), `dirty = false` |
| Loader core | 615,391 B raw / 220,497 B gzip (GO `20dbf9d`: 263,883 / 92,193) |
| Load | one-minute load 5.0 to 6.3 during `measure-l2`; 5.96 to 5.40 during the matched rounds, 14.7% CPU busy, 0.4% CPU pressure (not a quiet window) |

`node tools/measure-l2.mjs --variant committed` ran the unchanged protocol on the installed packed release (seeds `0x6c320001`–`0x6c320003`, 30 cold rounds each). The matched rounds use the previous lane's method (`tmp/gl2w/matched.mjs`): GO `20dbf9d`, this branch and main `fb4535f`, each installed offline, interleaved in rotated order, 3 × 30 rounds.

### Default entry against the unchanged budgets

Per the owner decision of 04/12, `N`, `T` and `Z_total` count default-entry files only and exclude the agent entry files (`agent.js`, `agent-browser.js`, `core/agent-api.js`); `B_cold`, `Z_cold` and `B_total` keep their definitions.

| Gate | Budget | GO `20dbf9d` | main `fb4535f` | Split | Result |
|---|---:|---:|---:|---:|---|
| `B_cold` | 58,000 | 57,627 | 74,252 | 62,478 | Miss (−4,478) |
| `Z_cold` | 30,000 | 21,949 | 27,852 | 23,849 | Pass |
| `B_total` | 75,000 | 68,852 | 86,146 | 74,372 | Pass (+628) |
| `Z_total` | 50,000 | 35,382 | 41,476 | 37,473 | Pass |
| `T` | 110,000 | 97,462 | 114,769 | 102,995 | Pass |
| `M1` (`measure-l2`, ms) | 25.0 | 22.908 (fix5) | 27.50 (quiet) | 27.995 / 32.355 / 25.768 | Miss |
| `M1` matched (ms) | 25.0 | 24.06 | 28.52 | 28.37 | Miss |
| `M2` / `M3a` (ms) | 0.20 / 0.07 | 0.12338 / 0.04550 | — | 0.14528 / 0.05061 | Pass |
| `M5` (B) | 10,000,000 | 4,354,048 | — | 5,562,368 | Pass |

Split files: `shared.js` 60,773 B, `browser.js` 1,705, `core/ext.js` 11,894, `index.js` 1,130, `node/load.js` 739, `node/adapters.js` 26,754. `N`, `T` and `Z_total` now count the default entries' files only; the whole package is `T_package` = 116,041 B and `Z_package` = 43,018 B. The owner validated this scope of `N`, `T` and `Z_total` on 04/12.

Matched paired deltas (median over 90 rounds): split − GO +4.20 ms (import +0.42, new +0.78, first exec +2.81), slower in 84 of 90 rounds; split − main −0.12 ms (import −0.05, new −0.08, first exec −0.02). The split leaves `M1` where main was.

### M1 breakdown (input for the M1 lot, not started)

| Phase (median, ms) | GO | Split | Delta |
|---|---:|---:|---:|
| Import | 11.78 | 12.32 | +0.42 |
| `new Bash()` | 4.35 | 5.18 | +0.78 |
| First `exec("echo hi")` | 7.64 | 10.54 | +2.81 |

- `new`: the loader core grew 2.33 times since GO (L3 parser, L8a regex, L8b, LA1 commands and the private analysis exports). A fresh-process synchronous compile measures 0.90 ms for the GO core and 1.62 ms for this core (40 interleaved runs each), which accounts for most of the `new` delta.
- First exec: +2.81 ms is not attributed. Suspects: lazy tier-up of larger kernel functions touched by the first run (parser and interpreter growth), the restore and the first fiber in a larger memory image, and the driver's deadline machinery (`raceExec`) on the first awaited setup.
- Import: +0.42 ms follows the +4,838 B `shared.js` growth.

### Remaining B_cold excess

Per-module minified sizes against GO (each file minified alone): `driver.js` +3,557 B (observability drain, deadlines and `raceExec`, traversal work, read-only redirect, metering hooks), `facade.js` +671, `abi/binding.js` +535 (of which the private `_util.guest` hook is about 140), `bytes.js` +146. None of this is agent-entry code; closing 4,478 B needs a code-size lot or an owner decision.

### Agent entry (budgets validated by the owner on 04/12)

| Measure | Measured | Budget (measured +~10%, owner 04/12) |
|---|---:|---:|
| `A_cold` (raw bytes the browser agent entry adds: `agent-browser.js` + `core/agent-api.js`) | 12,877 | 14,200 |
| `Z_agent` (gzip of agent-only files) | 5,545 | 6,100 |
| `A_total` (raw agent-only JS: `agent.js` + `agent-browser.js` + `core/agent-api.js`) | 13,046 | 14,400 |
| `MA1` first `forAgent` exec, cold (ms; import 13.59, `forAgent` 10.70, first `exec("pwd")` 19.61) | 43.93 / 49.43 / 39.96 | 48.3 |

`MA1` is the median of the three per-seed medians (43.93 / 43.46 / 45.73) under the load above. The owner validated these budgets on 04/12; `decideAgentL2` in `tools/measure-l2.mjs` applies them, separately from `decideGateL2`. All four pass on this run.

### Verification (split)

- `make check`: G1–G8, K1, cargo tests and bindings pass; the Node suite runs 695 tests, 685 pass, 9 TODO and 1 fail. The failure was `the verdict function passes all kernel and JS bounds on the measured numbers`, which read the local `tmp/bench-l2/committed/results.json` of this run and failed on the No-go above (M1 and `B_cold`). That test now skips, naming the reason, when the results file has no build fingerprint or one that differs from the current build.
- LA1: 15/15 public oracle cases replay through `forAgent` (`test/parity/la1.test.mjs`); the LA1 suites import the agent entry.
- `test/entries.test.mjs` asserts that neither default entry loads `dist/js/agent.js` or `dist/js/core/agent-api.js`.

### Unverified

- `M1` was measured under a one-minute load of 5 to 6 on 32 CPUs, not in a quiet window; GO measured 24.06 ms here against 22.94 ms in the quiet window.
- The first-exec delta (+2.81 ms) has no measured attribution; the per-module byte attribution uses single-file minification.
- The agent entry ran in Node only (Node and browser bindings); no real browser ran it.
- `@sentropic/bash-jco` ships no agent entry.

## Gate L2 size and startup restore rerun (superseded)

**Go on all unchanged Gate L2 budgets.** Stacked on `perf/gate-l2-restore`, this branch brings the default entry (`@sentropic/bash`) back under every unchanged kernel and JS budget in `tools/measure-l2.mjs` with zero behaviour change: `B_cold` 57,582 <= 58,000 B (+418 headroom, 45 B below GO `20dbf9d`), `Z_cold` 23,093 <= 30,000 B, `B_total` 71,120 <= 75,000 B, `Z_total` 37,437 <= 50,000 B, `T` 100,370 <= 110,000 B, `M1` 24.731 <= 25.0 ms (measured under 18.7–21.8 load), `M2` 0.15288 <= 0.20 ms, `M3a` 0.05096 <= 0.07 ms, `M5` 4,710,400 <= 10,000,000 B, and `M6-wasm` 620,573 raw / 222,524 gzip. In 90 interleaved matched rounds against GO `20dbf9d`, this branch is faster by a median paired delta of −0.437 ms (−3.641 ms vs the split baseline).

### Revision and protocol (gl2-size)

| Field | Measured value |
|---|---|
| OS kernel / CPU / Node | Linux 7.0.0-44-generic / AMD RYZEN AI MAX+ 395 (32 CPUs) / v22.22.1 |
| Git | `7538a53` plus `perf/gl2-size` worktree changes, `dirty = true` (lane mechanics forbid `git add`/`git commit`) |
| Loader core | 620,573 B raw / 222,524 B gzip, SHA-256 `f3920b93c0a1a8243712b564c1be83ed635343e917f85c91b480d01dbd658325` |
| Component | 650,834 B raw / 230,819 B gzip, SHA-256 `2837beba44ab3ca3db9a5b22dc2684699ead34bff96d3bcf24a43fa5ca6dcd93` |
| Load | one-minute load 18.69 to 21.76 during `measure-l2`; 30.57 to 20.59 during matched rounds (39.9% CPU busy, 0.75% CPU pressure) |

`node tools/measure-l2.mjs --variant committed` ran the unchanged protocol (seeds `0x6c320001`–`0x6c320003`, 30 cold rounds each, warm workloads >= 1,000 iterations / >= 2,000 ms) on the installed packed default release and `@sentropic/bash-jco` control. Matched rounds ran 3 × 30 rotated interleaved rounds of GO `20dbf9d`, split `1299e7a`, and `perf/gl2-size` installed offline.

### Default entry against the unchanged budgets (gl2-size)

| Gate | Budget | GO `20dbf9d` | Split `1299e7a` | `perf/gl2-size` | Result |
|---|---:|---:|---:|---:|---|
| `B_cold` | 58,000 | 57,627 | 62,478 | 57,582 | Pass (+418) |
| `Z_cold` | 30,000 | 21,949 | 23,849 | 23,093 | Pass (+6,907) |
| `B_total` | 75,000 | 68,852 | 74,372 | 71,120 | Pass (+3,880) |
| `Z_total` | 50,000 | 35,382 | 37,473 | 37,437 | Pass (+12,563) |
| `T` | 110,000 | 97,462 | 102,995 | 100,370 | Pass (+9,630) |
| `M1` (`measure-l2`, ms) | 25.0 | 22.908 (fix5) | 27.995 / 32.355 / 25.768 | 24.731 / 29.691 / 23.050 | Pass (+0.269) |
| `M1` matched (ms, 90 rounds) | 25.0 | 26.32 (load 30.6–20.6) | 29.22 | 25.97 (−0.44 vs GO) | Pass (matched) |
| `M2` / `M3a` (ms) | 0.20 / 0.07 | 0.12338 / 0.04550 | 0.14528 / 0.05061 | 0.15288 / 0.05096 | Pass |
| `M5` (B) | 10,000,000 | 4,354,048 | 5,562,368 | 4,710,400 | Pass |
| `M6-wasm` (raw / gzip B) | 1,500,000 / 700,000 | 263,883 / 92,193 | 615,391 / 220,497 | 620,573 / 222,524 | Pass |

Per-seed `measure-l2` medians: `M1` 27.451 / 24.537 / 24.731 ms (import 11.086, construction 5.305, first exec 8.076), `M2` 0.14907 / 0.15289 / 0.15288 ms, `M3a` 0.05107 / 0.05096 / 0.05047 ms, `M3aSync` 0.05015 ms, `M_paired` 0.36293 ms, `M_host` 0.15308 ms, `M5` 4,515,840 / 4,804,608 / 4,710,400 B.

Shipped default-entry JS files (raw / gzip): `shared.js` 55,877 / 21,107, `browser.js` 1,705 / 803, `core/ext.js` 13,538 / 5,537, `index.js` 1,169 / 500, `node/load.js` 1,327 / 683, `node/adapters.js` 26,754 / 8,807 (`N` = 29,250, `T` = 100,370; whole package `T_package` = 113,416, `Z_package` = 42,982). Agent entry sizes are unchanged (`A_cold` = 12,877, `Z_agent` = 5,545, `A_total` = 13,046) and `MA1` improved to 40.443 / 44.612 / 38.244 ms (per-seed 40.371 / 40.443 / 40.718; import 12.493, `forAgent` 10.640, first exec 17.289). Option D control: `M1` 43.355 ms, `M2` 0.84747 ms, `M3a` 0.08681 ms, `M5` 6,090,752 B, `B_cold` 314,224, `T` 357,012.

### Matched M1 breakdown and root causes (gl2-size)

| Phase (median over 90 rounds, ms) | GO `20dbf9d` | Split `1299e7a` | `perf/gl2-size` | Paired delta vs GO | Paired delta vs Split |
|---|---:|---:|---:|---:|---:|
| Import | 12.93 | 12.86 | 11.84 | −1.184 | −1.156 |
| `new Bash()` | 4.56 | 5.27 | 5.31 | +0.700 | +0.063 |
| First `exec("echo hi")` | 8.40 | 10.91 | 8.57 | +0.113 | −2.383 |
| Total `M1` | 26.32 | 29.22 | 25.97 | −0.437 (slower 41/90) | −3.641 (slower 15/90) |

- **First exec (−2.383 ms vs split)**: V8 `--trace-wasm-compilation-times` showed 94% of the split first-exec regression came from V8 Liftoff lazily compiling 165,478 B of WASM bytecode (383,060 B machine code) on `echo hi` because fat LTO inlined cold parser, lexer, word, VM, and expansion arms into hot functions (`Fiber::run_vm` 33.0 kB, `Lexer::run` 19.0 kB, `parse_word_impl` 7.1 kB, `Parser::parse_command` 5.9 kB, `Argument::run` 5.9 kB). Outlining cold branches with `#[inline(never)]` cut Liftoff bytecode to 93,976 B (226,776 B machine code), below GO `20dbf9d` (97,938 B / 233,652 B).
- **Import (−1.184 ms vs GO)**: Deferring `dist/js/node/adapters.js` (`OverlayFs`, `ReadWriteFs`) behind a synchronous first-use `Proxy` in `host/node/load.js` (`deferNodeAdapters: true` in `tools/bundle.mjs`) avoids parsing 26,754 B of unused Node adapter code on cold startup while preserving `typeof === "function"`, `instanceof`, and subclassing.
- **`B_cold` (−4,896 B vs split, −45 B vs GO)**: Packed ABI tables into printable ASCII base-76 varints (`tools/abi-descriptors.mjs`, `host/core/abi/tables.js`, `layout.js`), moved cold-unused helpers (`raceExec`, `sanitizeMessage`, `shellQuote`, `anySignal`, `resolveCommand`) to `core/ext.js` (`serve-custom.js`), and compacted `driver.js`, `facade.js`, `fs.js`, `limits.js`, `abi/binding.js`, and `bytes.js`.

### Verification (gl2-size)

- `make check`: green across G1–G8, K1, native Rust tests, bindings regeneration, packed consumers, and the Node suite (696 tests: 687 pass, 0 fail, 9 existing TODOs), including LA1 15/15 replay, all oracle suites, `test/measure-l2.test.mjs` (8/8 pass on the local `tmp/bench-l2/committed/results.json`), `test/entries.test.mjs` (asserting neither `dist/js/node/adapters.js` nor agent modules load on cold `new Bash().exec("echo hi")`), and `test/bundle-flatten.test.mjs` (covering `deferNodeAdapters`).
- Raw samples: `tmp/bench-l2/committed/results.json` and `tmp/matched-gl2-v4.json`.

### Unverified (gl2-size)

- Both `measure-l2` (load 18.69–21.76) and the matched rounds (load 30.57–20.59) ran on a heavily loaded shared host rather than a quiet window; quiet-window `M1` is expected to be lower still given the −0.437 ms paired delta against GO `20dbf9d`.
- Real-browser timing remains with L19; `wasm-opt` remains unmeasured pending Binaryen pin; `T`/`N`/`Z_total` default-entry scope and provisional agent budgets remain pending owner validation.

## L7a part 2 rerun under the 04/12 B_total budget

**Go.** Owner decision 04/12: B_total 75,000 -> 82,000 for L7a lazy MountableFs/memfs; startup budgets
unchanged. Branch `feat/l7a-vfs-host` at `359d0bd` (review fixes included) adds the L7a host side: `BufferEncoding`,
`maxTotalBytes`, the full `InMemoryFs`, lazy providers and `MountableFs`. The asynchronous `InMemoryFs`
bodies and the `MountableFs` router live in the lazy chunk `core/ext.js`; the cold path keeps the
synchronous surface. `node tools/measure-l2.mjs` (unchanged protocol, one-minute load 41 to 48).

| Gate | Budget | Before (`d897ef0`) | L7a part 2 | Result |
|---|---:|---:|---:|---|
| `B_cold` | 58,000 | 57,646 | 57,943 | Pass (+57) |
| `Z_cold` | 30,000 | 23,093 (gl2-size) | 23,407 | Pass |
| `B_total` | 82,000 (was 75,000) | 71,184 | 76,993 | Pass (+5,007) |
| `Z_total` | 50,000 | 37,437 (gl2-size) | 39,852 | Pass |
| `T` | 110,000 | 100,370 (gl2-size) | 106,099 | Pass |
| `M1` (ms) | 25.0 | 24.731 (gl2-size) | 24.194 (p95 27.373) | Pass |
| `M2` / `M3a` (ms) | 0.20 / 0.07 | 0.15288 / 0.05096 | 0.14416 / 0.04990 | Pass |
| `M5` (B) | 10,000,000 | 4,710,400 | 5,011,456 | Pass |
| `M6-wasm` (raw / gzip B) | 1,500,000 / 700,000 | 620,573 / 222,524 | 661,514 / 235,414 | Pass |

Shipped default-entry JS (raw / gzip): `shared.js` 56,207 / 21,438, `browser.js` 1,736 / 818, `core/ext.js`
19,022 / 7,625, `index.js` 1,200 / 513, `node/load.js` 1,152 / 638 (`N` = 29,106). Agent entry:
`A_cold` 12,899, `Z_agent` 5,564, `A_total` 13,068, `MA1` 41.665 ms. `test/measure-l2.test.mjs` passes 9/9 on
this run. Before the review fixes (`edab699`, load 5 to 6): `B_cold` 57,981, `B_total` 76,556, `M1` 23.528 ms.

Unverified: real-browser timing (L19) and `wasm-opt` (no Binaryen pin) are unchanged from the previous run.

## L7a part 3 under the 05/12 T budget

**Go.** Owner decision 05/12: T 110,000 -> 113,000 for L7a part 3 journal/compact; startup budgets
unchanged. Branch `feat/l7a-journal` at `0de8dcd` adds the `lazy-file` driver, dirty tracking,
`BashOptions.journal` and `bash.compact()`. The new code lives in the lazy chunk `core/ext.js`; the cold
path only gains the `journal` option check and a one-line `compact()` stub, paid for by moving the
read-only redirect check into the lazy fs-batch path. `node tools/measure-l2.mjs` (unchanged protocol,
one-minute load about 34).

| Gate | Budget | Before (L7a part 2) | L7a part 3 | Result |
|---|---:|---:|---:|---|
| `B_cold` | 58,000 | 57,943 | 57,981 | Pass (+19) |
| `Z_cold` | 30,000 | 23,407 | 23,470 | Pass |
| `B_total` | 82,000 | 76,993 | 81,669 | Pass (+331) |
| `Z_total` | 50,000 | 39,852 | 41,626 | Pass |
| `T` | 113,000 (was 110,000) | 106,099 | 110,775 | Pass (+2,225) |
| `M1` (ms) | 25.0 | 24.194 (p95 27.373) | 24.340 (p95 26.311) | Pass |
| `M2` / `M3a` (ms) | 0.20 / 0.07 | 0.14416 / 0.04990 | 0.14392 / 0.04992 | Pass |
| `M5` (B) | 10,000,000 | 5,011,456 | 5,201,920 | Pass |
| `M6-wasm` (raw / gzip B) | 1,500,000 / 700,000 | 661,514 / 235,414 | 788,222 / 276,255 | Pass |

Shipped default-entry JS (raw / gzip): `shared.js` 56,245 / 21,501, `browser.js` 1,736 / 818, `core/ext.js`
23,688 / 9,349, `index.js` 1,200 / 513, `node/load.js` 1,152 / 638 (`N` = 29,106). Agent entry (budgets
unchanged): `A_cold` 12,899, `Z_agent` 5,564, `A_total` 13,068, `MA1` 41.779 ms. `test/measure-l2.test.mjs`
passes 10/10 on this run, 0 skipped; its new built-tree test asserts the five JS byte budgets, so a `T`
overrun now fails `make check`. The `M6-wasm` growth is `unverified` by source: the part 2 column was
measured on its branch before the merge into `main`, and this run does not attribute the delta.

## L7a part 3 review fix under the 05/12 B_total budget

**Go.** Owner decision 05/12: B_total 82,000 -> 83,000 for the L7a part 3 compact lock; startup budgets
unchanged. Branch `feat/l7a-journal` after merging `main` `27da574` (L4-2). The review fix runs
`bash.compact()` under the volume lock: the cold facade counts in-flight async execs per shell and chains
`compact()` behind the shell setup; the lock, the per-volume serialization and the idle wait live in the lazy
chunk. The `AbortSignal.any` fallback stays. `node tools/measure-l2.mjs` (unchanged protocol, one-minute
load about 3).

| Gate | Budget | Before (part 3) | Review fix | Result |
|---|---:|---:|---:|---|
| `B_cold` | 58,000 | 57,981 | 57,958 | Pass (+42) |
| `Z_cold` | 30,000 | 23,470 | 23,511 | Pass |
| `B_total` | 83,000 (was 82,000) | 81,669 | 82,117 | Pass (+883) |
| `Z_total` | 50,000 | 41,626 | 41,864 | Pass |
| `T` | 113,000 | 110,775 | 111,223 | Pass (+1,777) |
| `M1` (ms) | 25.0 | 24.340 (p95 26.311) | 23.663 (p95 25.314) | Pass |
| `M2` / `M3a` (ms) | 0.20 / 0.07 | 0.14392 / 0.04992 | 0.14240 / 0.04962 | Pass |
| `M5` (B) | 10,000,000 | 5,201,920 | 5,480,448 | Pass |
| `M6-wasm` (raw / gzip B) | 1,500,000 / 700,000 | 788,222 / 276,255 | 891,316 / 312,834 | Pass |

Shipped default-entry JS (raw / gzip): `shared.js` 56,222 / 21,542, `browser.js` 1,736 / 818, `core/ext.js`
24,159 / 9,546, `index.js` 1,200 / 513, `node/load.js` 1,152 / 638 (`N` = 29,106). Agent entry (budgets
unchanged): `A_cold` 12,899, `Z_agent` 5,564, `A_total` 13,068, `MA1` 40.248 ms. `test/measure-l2.test.mjs`
passes 10/10, 0 skipped. The `M6-wasm` and `M5` growth includes the L4-2 kernel merged from `main`; the
split between the two is `unverified` by source.

## Binaryen wasm-opt on the shipped kernel core (current)

**Go.** Owner decision 05/12: pin Binaryen and run `wasm-opt` on the shipped core before L5-3. Branch
`build/wasm-opt` at `d437ac9` (`main` `06489b5` plus tools only). Binaryen 132 (`version_132`
x86_64-linux release, archive SHA-256 `195ddc94...0572`, only `bin/wasm-opt` extracted) runs in
`tools/build.mjs` on the kernel core after `cargo build` and before the snapshot capture, so the image
matches the shipped code. Flags: `--mvp-features --enable-mutable-globals --enable-sign-ext
--enable-bulk-memory --enable-nontrapping-float-to-int --enable-reference-types --no-inline=* -Oz`; the
result must validate with `wasm-tools validate` restricted to the same feature set. The probe and the
`kernel-test` core stay unoptimized. Budgets unchanged.

Flag selection (scratch interleaved rounds, 60 cold `new Bash().exec("echo hi")` per variant, same
installed tree with only the loader core swapped, one-minute load about 3):

| Flags (after the feature flags) | Loader core raw / gzip B | M1 median (ms) | First exec (ms) | Paired delta vs none (ms) |
|---|---:|---:|---:|---:|
| none | 891,316 / 312,834 | 23.715-23.839 | 7.86-7.90 | - |
| `-Oz` | 766,750 / 306,253 | 27.016-27.143 | 11.46-11.48 | +3.205 to +3.455 |
| `-Oz --converge` | 766,269 / 306,050 | 27.061 | 11.42 | +3.437 |
| `-Os` / `-Os --converge` | 773,649 / 773,001 raw | 26.890 / 27.126 | 11.31 / 11.37 | +3.134 / +3.259 |
| `-O2` / `-O2 --converge` / `-O3` | 782,668 / 782,313 / 777,476 raw | 27.217 / 27.364 / 27.054 | 11.33-11.59 | +3.30 to +3.45 |
| `--no-inline=* -Oz` (chosen) | 768,596 / 299,426 | 23.426 | 7.77 | -0.483 |
| `--no-inline=* -Oz --converge` | 767,636 / 299,226 | 23.512 | 7.80 | -0.228 |
| `--no-inline=* -Os` / `-O2` | 780,730 / 789,269 raw | 23.684 / 23.605 | 7.83 / 7.76 | -0.279 / -0.139 |
| `-ocimfs=0 -Oz` | 768,061 / 299,133 | 23.455 | 7.79 | -0.342 |

Every level with Binaryen inlining adds about 3.3 ms to the first exec: inlining folds the cold arms
outlined with `#[inline(never)]` (gl2-size) back into hot functions, which V8 Liftoff then compiles
lazily on `echo hi`. `--no-inline=*` must come before `-Oz` (wasm-opt runs passes in order).
`--converge` saves under 1 KB and is not kept.

Gate 10 protocol: 3 back-to-back pairs of `node tools/measure-l2.mjs` (unchanged protocol), each pair
`node tools/build.mjs --no-wasm-opt` then `node tools/build.mjs`, clean tree `d437ac9`, one-minute
load 3.5 to 7.1.

| Pair | Variant | Loader core raw / gzip B | Component raw / gzip B | M1 median / p95 (ms) | Import / new / first exec (ms) | M5 (B) | Load (1 min) |
|---|---|---:|---:|---:|---:|---:|---|
| 1 | unoptimized | 891,316 / 312,834 | 921,577 / 320,910 | 23.847 / 25.531 | 10.385 / 5.509 / 7.818 | 5,410,816 | 3.88-4.72 |
| 1 | wasm-opt | 768,596 / 299,426 | 798,857 / 307,632 | 23.482 / 26.110 | 10.263 / 5.417 / 7.737 | 5,367,808 | 4.19-4.28 |
| 2 | unoptimized | 891,316 / 312,834 | 921,577 / 320,910 | 24.142 / 26.432 | 10.617 / 5.523 / 7.978 | 5,322,752 | 3.72-3.46 |
| 2 | wasm-opt | 768,596 / 299,426 | 798,857 / 307,632 | 23.555 / 25.960 | 10.286 / 5.382 / 7.752 | 5,332,992 | 4.07-6.42 |
| 3 | unoptimized | 891,316 / 312,834 | 921,577 / 320,910 | 24.039 / 27.548 | 10.578 / 5.437 / 7.929 | 5,150,720 | 7.05-4.93 |
| 3 | wasm-opt | 768,596 / 299,426 | 798,857 / 307,632 | 23.946 / 27.243 | 10.485 / 5.365 / 7.870 | 5,230,592 | 5.31-4.07 |

| Gate | Budget | Unoptimized (median of 3) | wasm-opt (median of 3) | Result |
|---|---:|---:|---:|---|
| `M1` (ms) | 25.0 | 24.039 (p95 26.432) | 23.555 (p95 26.110) | Pass (-0.484; per pair -0.365 / -0.587 / -0.093) |
| `M2` / `M3a` (ms) | 0.20 / 0.07 | 0.14370 / 0.04977 | 0.14306 / 0.04954 | Pass |
| `M5` (B) | 10,000,000 | 5,322,752 | 5,332,992 | Pass |
| `M6-wasm` (raw / gzip B) | 1,500,000 / 700,000 | 891,316 / 312,834 | 768,596 / 299,426 | Pass (-122,720 raw, -13.8%; -13,408 gzip, -4.3%) |
| `B_cold` / `B_total` / `T` | 58,000 / 83,000 / 113,000 | 57,958 / 82,117 / 111,223 | 57,958 / 82,117 / 111,223 | Pass (JS unchanged) |

JS sizes are byte-identical between the variants (`Z_cold` 23,511, `Z_total` 41,864, `N` 29,106). Agent
entry `MA1` 40.045 / 40.559 / 41.649 ms unoptimized and 41.017 / 40.178 / 41.144 ms optimized (no budget
change; the difference is within the run spread). Option D control `M1` 39.27 to 40.21 ms in both.

Most of the raw gain is LEB re-encoding of the linker's padded indices, which gzip already compressed:
gzip drops 4.3% for a 13.8% raw drop. The M1 gain is small and within the per-pair spread (pair 3:
-0.093 ms); the interleaved screening gives the same sign (-0.483 ms paired). The cap of spec/lots/L5.md
§8.2 can be recomputed from the gzip and raw deltas above.

Verification: `make check` green on the optimized build: G1-G8, K1 (774,402 B core after the
snapshot), cargo test, bindings, the ABI check of both engines, and the Node suite (858 tests: 829 pass,
0 fail, 20 existing exclusions skipped, 9 todo). Reproducibility: G3 two-build identity covers the
wasm-opt step; two in-place builds gave the same 54 artefact hashes (loader core SHA-256
`425c088d7d935fceadca9d6cf4b364f4b7953628690abc8d80403689e6304be8`); three `wasm-opt` runs on the
same input gave identical bytes. Raw samples:
`tmp/exp/pairs/r-<pair>-<variant>.json` in the lane worktree (not committed).
