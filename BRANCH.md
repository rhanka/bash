# SZ-BC2 S5c-2 — process substitution `<(...)` and the `$(< file)` shorthand

## Objective
Second seam of slice S5c (`spec/lots/SZ-BC2.md` §6.2) for the private `bc2` candidate, stacked on S5c-1
(`feat/szbc2-s5c`): input process substitution `<(...)` in argument words, backed by `/dev/fd/<n>` VFS files,
cleanup at command end and on every unwind, the `ProcSubstCap` limit (`maxFileDescriptors`), and `$(< file)`
for literal VFS targets. Output process substitution `>(...)` stays a compile-time rejection (seam S5c-3).

## Scope / Guardrails
- Branch `feat/szbc2-s5c2` in `tmp/szbc2-s5c2`. Commit in `tmp/lane-clone` and deliver `tmp/lane.bundle`.
- Keep the default release byte-identical (shipped core gzip delta 0). Select the candidate only at compile time.
- At most 900 changed lines in this slice and 150 per commit, merge commits and generated snapshots excluded.
- Bounded work per poll, no recursion on input-controlled depth, no panic paths, no `core::fmt`. `sh2: unsupported`
  only at compile time, before any effect.

## Branch Scope Boundaries (MANDATORY)
- **Allowed Paths (implementation scope)**:
  - `BRANCH.md`
  - `kernel/src/fiber/bc2.rs`
  - `kernel/src/fiber/bc2/**`
  - `test/szbc2-s5c2.test.mjs`
  - `test/szbc2-s5c.test.mjs` (rows that expected an S5c-2 construct to be rejected)
  - `test/cases/szbc2-s5c2/**`
  - `test/parity/szbc2-s5c2.test.mjs`
- **Forbidden Paths (must not change in this branch)**:
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - `.track/**`
  - `bench/**`
  - `tools/**`
- **Conditional Paths (allowed only with explicit exception when not already listed in Allowed Paths)**:
  - `kernel/**`
  - `test/**`
  - `DIVERGENCES.md`
  - `test/parity/exclusions.json`
- **Exception process**:
  - Record BRxx-EXn with reason, impact and rollback before extending scope.

## Feedback Loop
Rejected before effects in this seam: `>(...)` (seam S5c-3), `< <(...)` and other redirect targets, a process
substitution outside an argument word (assignment, `for` list, command name), any word joined to a following `<(`
or `>(` (shipped joins some prefixes and splits plain ones), `$(< file)` on `/dev`, host-mount or non-literal targets,
and, from S5c-1, every command of a capture body that opens with a redirect (quoted, escaped, fd-0,
`;`/newline/comment-terminated, backquote and non-plain-target shorthand forms, `<(< f cat)`). The modelled shorthand is an unquoted plain target within one scan step.

Review round 1 (PR #346): bare-redirect captures rejected (by the S5c-1 redirect-first rule, merged), `$(< file)` charged against `maxSubstitutionDepth`,
`<((...))` no longer read as arithmetic, joined words rejected, bounded shorthand lookahead.

## Plan / Todo (lot-based)
- [x] Lexer and compiler: `<(...)` as a whole argument word, compiled as a process capture child.
- [x] Dispatch: `/dev/fd/<n>` allocation (63 down to 10), `ProcSubstCap`, file write at capture end, `$?`
  restored, cleanup at command end, abort, `exit` in a stage and function return.
- [x] `$(< file)` for literal VFS targets (host mounts and `/dev` rejected at compile time).
- [x] Rust tests, `test/szbc2-s5c2.test.mjs` differential and fuzz, oracle case `test/cases/szbc2-s5c2`.
