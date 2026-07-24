# Design D — don't do this

One sentence: shelve Cells permanently; the honest case for it.

## The case

1. **Nobody is making money selling this abstraction.** Rivet — the direct
   occupant, competent team, YC — has ~$500k disclosed funding after 3+ years.
   Restate: no Series A. Letta pivoted away from server-side stateful agents.
   The revenue in the category sits with workflow engines (Temporal, riding
   enterprise orchestration budgets), sandboxes selling raw compute, and model
   providers. "Durable objects as a product" has no demonstrated business
   ([[competitors]], [[agent-state-market]]).
2. **Distribution is already decided at the API layer.** Cloudflare Agents SDK:
   732k downloads/week, agents-as-DOs, alarms, SQLite — free with the platform.
   Competing with a bundled default needs a 10x wedge, and "self-hosted + no
   lock-in" historically converts worse than it polls.
3. **The foundation is still wet.** Litestream 0.5.x has an open cluster of
   restore/data-loss issues; VFS write mode is experimental; no Rust-native
   alternative exists. Building "never loses your agent's brain" on a
   replication layer under active hardening imports someone else's risk schedule
   ([[litestream-05]]).
4. **The giants can close the gap at will.** Cloudflare could ship a real
   workerd DO backend; Fly promised an open-source Sprites. Either event
   vaporizes the positioning. (Counter-counter: CF has had 4 years and workerd
   DO storage is still marked EXPERIMENTAL local-disk; their incentive runs the
   other way.)
5. **Opportunity cost.** This is v1's deepest lesson ([[cells-v1-lessons]]): the
   project died not on technology but on focus and GTM ambiguity. If v2 gets
   evenings-and-agents attention while Deno needs the same attention, both
   suffer. A design doc is cheap; a half-maintained distributed runtime with
   users' agent brains inside is a liability with a reputation attached.

## What would change the verdict

- A committed decision on GTM BEFORE code (the v1 failure, fixed).
- Cost structure near zero: agent-built, DST-verified, no headcount.
- A wedge with current momentum: the DO-exodus + OpenClaw-security moments are
  NOW; both were absent in 2025.
- Scope contract enforced structurally (the "never" list, LoC budget,
  bucket-only coordination) so the sprawl that killed v1 cannot recur.

All four exist or are choosable today — which is why this page is the
counterweight, not the recommendation. But if the requirement is "venture-scale
revenue within 18 months," D is the correct answer: the evidence does not
support that outcome for anyone in this category yet.


