# Changelog

Notable changes to `@sentropic/bash` and `@sentropic/bash-jco`. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

No version has been published on npm yet. This file starts with the work that prepares the first pre-release; for
earlier changes, see the git history.

## [Unreleased]

### Added

- `yq` reads and writes XML, TOML, INI and CSV (#406).
- Changelog, feature matrix and npm metadata. The README now documents installation, usage, limits and known gaps.

### Changed

- `@sentropic/bash` no longer ships the WebAssembly component, which cuts about 1 MB from the packed size.
  `@sentropic/bash-jco` still ships it (#421).
- The kernel is smaller, through more `wasm-opt` flags (#422) and the removal of unreachable panic data (#423).
- `@sentropic/bash-jco` is marked `private` to prevent an accidental publish (#424).

### Fixed

- Variables and command substitutions inside unquoted brackets and extglobs are expanded: `echo [$A]`,
  `[[ x == @($A) ]]` (DEF-D1, #425).
- Associative array keys are expanded: `m[$k]=v`, `${m[$k]}`, `((m[$k]++))` (DEF-D2, #426).

### Internal

- Size budget caps are tightened to the CI measurements (#424).
- The size gate reads an approved size raise from the selected option of the decision (#427).
