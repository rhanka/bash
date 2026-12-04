# fix/la1-analysis-test-entry

Hotfix for main after PR #44. PR #42 added a coproc analysis witness that calls `bash.analyze`. PR #44 moved
`analyze` to the `@sentropic/bash/agent` entry. Each PR was green alone, but their combination fails one test on main.
This branch calls `analyze(bash, script)` from the agent entry.

## Allowed Paths
- `test/la1-analysis.test.mjs`
- `BRANCH.md`

## Forbidden Paths
- Everything else (harness.profile.json defaults).

## Conditional Paths
- None.
