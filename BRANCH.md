# Feature: L16a-1 S14 DEFLATE matching

## Objective

Build resumable LZ77 matching and block histograms for the gzip encoder.

## Scope / Guardrails

- Lot L16a-1, slice S14 (A14).
- Use the assigned worktree and its lane clone for commits via Make.
- Keep the matcher unlinked from the shipped kernel until A3 integrates it.
- Use the recorded 33-lazy case unchanged.
- Zero Python. All new text in English.

## Branch Scope Boundaries (MANDATORY)

- **Allowed Paths (implementation scope)**
  - `BRANCH.md`
  - `kernel/src/cmd/parts/lz77.rs`
  - `kernel/tests/l16a1-s14.rs`
  - `test/cases/l16a1-s14/**`
  - `test/l16a1-s14.test.mjs`
  - `test/parity/l16a1-s14.test.mjs`
  - `test/registry/l16a1-s14.json`
- **Forbidden Paths**
  - `Makefile`
  - `package.json`
  - `.github/workflows/**`
  - `.githooks/**`
  - `LICENSE`
  - `size-budget.json`
  - All other slices and shared registry files.
- **Conditional Paths**
  - None.
- **Exception process**
  - Declare the exception ID, reason, impact and rollback in Feedback Loop before editing.

## Feedback Loop

- No scope exceptions.

## Plan / Todo (lot-based)

- [ ] Port the recorded case and verify its hash.
- [ ] Implement the window, policies and histograms.
- [ ] Verify native token parity and the zero-byte shipped size ceiling.

## Review follow-up

- Keep the existing A14 path boundaries and recorded fixtures.
- Check the encoder distance limit, lazy cutoffs, distant triples and probe limits
  against the gzip oracle. Cover the position-zero sentinel and inspect fast matches
  in stored and compressed blocks.
- Exercise the native matcher under concurrent tests and compare the shipped core
  with the PR base.
