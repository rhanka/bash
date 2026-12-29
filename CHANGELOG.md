# Changelog

Notable changes to `@sentropic/bash` and `@sentropic/bash-jco`. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

No version has been published on npm yet. This file starts with the work that prepares the first pre-release; for
earlier changes, see the git history.

## [Unreleased]

## [0.1.0-rc.0] - 2026-12-28

First pre-release candidate for `@sentropic/bash` under the `next` dist-tag (`@sentropic/bash-jco` remains `private`
at `0.0.0`). Security tests are not completed yet.

### Added

- Browser lazy-loading pilot tooling and verification harnesses (`tools/lazy/`, `tools/size-trials/`,
  `host/lazy/{assets,verify}.js`; zero shipped byte change on default entrypoints) (#441, #444, #446, #447, #448, #449).

### Changed

- `@sentropic/bash` version set to `0.1.0-rc.0` (`publishConfig.access: "public"`, `publishConfig.tag: "next"`).
- `README.md` explicitly warns that this is a pre-release and that security tests are not completed yet.
- `publish-npm.yml` verifies `package/NOTICE` alongside `package/LICENSE` and pins `node-version: 22.22.1` (#443).

### Fixed

- `yq` shares `jq` environment loading for `env` and `$ENV` (DEF-D3, #436).
- `M4_sed` and `M4_grep` fast paths: `M4_sed` ~3× faster (`0.074×` `just-bash`), `M4_grep` ~2.5× faster (`0.078×`) (#440).
- `M3bW` arithmetic fast path: ~2.1× faster (`0.159×` `just-bash`), closing the last ratio-cap breach (#442).

## [0.1.0] - 2026-12-27

First pre-release preparation for `@sentropic/bash` under the `next` dist-tag (`@sentropic/bash-jco` remains `private`
at `0.0.0`).

### Added

- `yq` reads and writes XML, TOML, INI and CSV (#406).
- Changelog, feature matrix and npm metadata. The README now documents installation, usage, limits and known gaps (#429).

### Changed

- Switched `@sentropic/bash`, `@sentropic/bash-jco`, `@sentropic/bash-companion`, and the Rust crates
  (`kernel/Cargo.toml` and `probe/Cargo.toml`) from MIT to Apache-2.0 and added `NOTICE` files before
  the first npm publication.
- `@sentropic/bash` is set to version `0.1.0` with `"private"` removed (`publishConfig.access: "public"`,
  `publishConfig.tag: "next"`).
- `@sentropic/bash` no longer ships the WebAssembly component, which cuts about 1 MB from the packed size.
  `@sentropic/bash-jco` still ships it (#421).
- The kernel is smaller, through more `wasm-opt` flags (#422), removal of unreachable panic data (#423), and
  deduplicating `ldexp` into `bin_op` (#432).
- `@sentropic/bash-jco` is marked `private` to prevent an accidental publish (#424).

### Fixed

- Variables and command substitutions inside unquoted brackets and extglobs are expanded: `echo [$A]`,
  `[[ x == @($A) ]]` (DEF-D1, #425).
- Associative array keys are expanded: `m[$k]=v`, `${m[$k]}`, `((m[$k]++))` (DEF-D2, #426).
- Re-enabled four parity cases that already match `just-bash` 3.6.0 strictly: `l6a/13`, `l6a/33`, `l6a/37`, and
  `l14a-s4/32b` (#430).
- `jq` `ldexp` short-circuits on non-numeric input without evaluating its argument (DEF-D4, #432), and returns `NaN`
  on empty exponent streams (`1|ldexp(empty)|isnan` -> `true`).
- `printf` preserves output, consumes one argument, and advances full UTF-8 scalars on unexpected placeholders
  (DEF-D5, #433).

### Internal

- Size budget caps are tightened to the CI measurements (#424).
- The size gate reads an approved size raise from the selected option of the decision (#427).
- Recorded owner merge approval for PR #430 in Track (#431).
