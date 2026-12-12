# SZ-BC track file (append-only)

Committed by lot BC-0 (spec/lots/SZ-BC.md §7.4). The conductor appends here, in a PR against
`spike/sz-bc` that changes this file only; no builder lane writes an entry.

## Plan (first entry)

The plan is the owner's answers Q5 (a) and Q7 (a), ratified with the spec: the experiment runs both tracks,
in sixteen lots, with at most 9,600 changed lines and five checkpoints.

| Track | Stages | Closing lots | Stopped by | State |
|---|---|---|---|---|
| interpreter | A to D | BC-7 | KA, KB, KC, KD | in progress |
| programs | P on C | BC-6 and BC-8c | KA, KB, KP | in progress |

- `not run`: the plan leaves the track out. `stopped`: a stop record names it and no later owner decision
  restarts it. `complete`: neither holds, and its closing lots are merged with their exit gates passed.
  `in progress`: otherwise.
- No stop record, skip record or abandonment record exists yet.
- A stop is per track; only an owner decision restarts a stopped track (7.3).
