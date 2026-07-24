# Candidate comparison

Scored against [[design-principles]] and the user-set criteria: immediately
useful, money path, agent-buildable, sprawl-resistant.

|                           | A runtime                                               | B library                              | C product                 | D don't       |
| ------------------------- | ------------------------------------------------------- | -------------------------------------- | ------------------------- | ------------- |
| Holdable in head          | yes, if scope contract holds                            | best                                   | no (channels/support)     | n/a           |
| Immediately useful        | 2-3 mo                                                  | weeks                                  | mo + taste                | —             |
| Popularity wedge          | DO exodus + fork/PITR                                   | framework adapters                     | OpenClaw wave             | —             |
| Money path                | hosted BYO-bucket tier                                  | none                                   | prosumer subs, small      | —             |
| Moat                      | hibernation econ + DST harness + bucket-native          | none (pattern copyable)                | none (feature for others) | —             |
| Sprawl risk               | medium (runtime surface)                                | low, but unravels toward A (waker)     | HIGH                      | none          |
| Agent-buildable           | high (sans-IO core, DST loop)                           | highest                                | low (product taste)       | —             |
| Unique vs [[competitors]] | yes: only open + isolate + bucket + proven exactly-once | partially (S3 backend for others)      | no (Moltworker et al.)    | —             |
| Kills v1's failure modes  | yes (bucket-only coord, GTM decided)                    | yes technically, repeats GTM ambiguity | no (new sprawl axis)      | yes trivially |

## How they actually relate

These are not four parallel roads; B and C are A's phases wearing trench coats:

- B = A's `store` + `core` crates with a TS facade. Every line of B is on A's
  critical path. Its adapters (LangGraph checkpointer, Claude SessionStore, pi
  sessions) are A's adoption wedge.
- C = a flagship demo + pricing anchor on top of A. Built as a product company,
  it sprawls; built as ONE example agent + a "host your own" guide, it is A's
  best marketing.
- D = the null hypothesis. Its conditions-to-proceed (GTM decided first, ~zero
  cost structure, current wedge, structural scope contract) become A's
  preconditions rather than a refutation.

## Decision

**A, staged through B, demoed via C, disciplined by D.** Sequence:

1. Ship B's core first (store/core/sim + `litecell` facade) — weeks, immediately
   useful, and every line survives into A.
2. Grow to single-node celld, then multi-node (the already-simulated lease logic
   against real S3).
3. Adapters + one C-style flagship demo for the launch story.
4. Revenue, if pursued: invoiced enterprise support + partner-operated hosting
   only — NO self-serve hosted tier (standing decision 2026-07-16, Deploy fraud
   experience; [[design-principles]] #11). Partners price against Sprites/Rivet
   anchors ([[competitors]]).

Kill criteria (D's teeth, pre-committed): if by end of stage 3 there is no
external adoption signal (users we didn't recruit), stop — archive with the wiki
intact. If litestream's restore-issue cluster is still bleeding when stage 2
needs it, pause stage 2 and ship stage 1 + adapters only.


