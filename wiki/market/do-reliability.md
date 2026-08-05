# Durable Objects: reliability and reputation

**Summary.** Cloudflare Durable Objects is the reference implementation of the
abstraction Cells targets. As of mid-2026 it has a documented
operational-reputation problem: repeated incidents with wide blast radius (D1,
Workflows, Agents, AI Search all sit on DO), and a public assessment culture
that now says "never a system of record." The complaint is not the programming
model — people love the model — it is operability: no customer visibility, no
remediation options, single- machine placement. This is the market opening for
[[cells-v1-lessons]] v2.

## Facts

- Incident "Durable Objects Increased Errors", 2026-07-16, Europe + APAC. Seven
  components listed as affected: AI Search, Artifacts, Containers, D1, Durable
  Objects, Workers Assets, Workflows. Timeline: 16:39 UTC investigating → 16:49
  identified → 17:25 fix applied, recovery beginning → 18:17 resolved. 46 min
  detection→recovery, 98 min end to end. **No root cause was ever disclosed
  publicly** — the report says "identified" and stops. [1]
- orangecloud.report (@CherryJimbo) scores DO 2/10: "Technically impressive,
  operationally terrifying. Should have stayed an internal primitive."
  Sub-scores — reliability 2, pricing honesty 7, DX 4, trajectory 5 ("the
  breakdown explains the score. It is not an average") — so the indictment is
  specifically operational; pricing is not the complaint. Key sentence: "Each
  object lives on one machine at a time, so bad hardware can take a whole set of
  objects offline. If they coordinate something important, that layer is simply
  gone **until placement recovers**, and the customer has nothing useful to act
  on." Failure modes cited: I/O gate deadlocks, uninspectable storage growth,
  per-object throughput ceilings, weak observability. "The length of
  Cloudflare's own 'Rules of Durable Objects' page says a lot about the
  product's complexity." Verdict: treat DO as "a coordination cache you can
  afford to lose, never a system of record or a fleet's single point of
  failure"; caution extends to D1, Queues, Workflows, Agents because they depend
  on DO. Suggested alternatives: Workflows for durable step sequences, Queues
  for deferred work. Page self-describes as personal, anecdotal opinion from
  production use; unaffiliated with Cloudflare. Last updated 2026-07-12. [2]
- DO's SQLite backend is Litestream-inspired: WAL entries streamed to object
  storage, batched every 16MB or 10s; PITR up to 30 days. [3]
- **First-party disclosure of routine eviction** (Agents SDK docs): DOs are
  evicted by (a) inactivity timeout ~70-140s, (b) "code updates / runtime
  restarts — non-deterministic, **1-2x per day**", (c) a hard 15-minute alarm
  handler cap. On eviction the upstream HTTP connection "is severed permanently"
  and in-memory state is lost. The whole fiber API exists to survive this.
  [[durable-execution-fibers]]. [4]

## Inferences

- DO's blast radius grows as Cloudflare stacks more products on it; each
  incident strengthens the case for a self-hostable equivalent. Seven products
  named on one incident is the concrete number.
- The undisclosed root cause is the illegible-failure argument in Cloudflare's
  own voice: the operator knew within 10 minutes what broke and the customer
  still does not. Nothing about a managed DO lets you answer "what happened to
  my object" — you read a status page that declines to say.
- orangecloud's suggested alternatives contradict its own caution list:
  Workflows and Queues are both built on DO. There is no in-platform escape
  hatch from the DO dependency — which is exactly the ground a self-hosted
  equivalent occupies.
- Weight the review as sentiment, not measurement: one practitioner's anecdotal
  production experience, self-flagged as such. Its value is that this is the
  assessment a prospective DO user now finds; the reputational fact is real even
  where the technical claims are unaudited.
- The two liabilities to position against: (a) lock-in — DO state is not
  exportable, you design for Cloudflare's world; (b) illegible failure — when it
  breaks you watch a status page. A cell that fails as "a process on your
  machine + inspectable LTX files in your bucket" is a categorically different
  failure mode.
- The operative phrase is "until placement recovers": DO fuses writer identity
  with machine location, so losing the location loses the identity and only the
  vendor can restore it. Unpacked in [[regional-pinning]].
- The strongest exhibit is now first-party, not the review: an outage is an
  event, but vendor code-pushes evicting a customer's agent 1-2x/day is the
  documented **steady state**. No self-hosted system needs a durable-execution
  API to survive its own operator ([[durable-execution-fibers]]).
- "Perfectly reliable" is the wrong bar; **legible failure** plus a public
  simulation harness ([[deterministic-sim-testing]]) is achievable and is a
  promise Cloudflare structurally cannot make.

## Designing out the I/O gate deadlock (absorbed from do-traps.md)

Of orangecloud's four traps (gate deadlocks, uninspectable storage growth,
throughput ceilings, weak observability), the legibility traps are structural
wins (the state and process are the customer's) and the throughput ceiling is
inherent to single-writer — measure and publish it, do not pretend to beat it.
The **I/O gate deadlock is the one inherited trap Cells can genuinely design
out**, because the concurrency layer is ours on raw `rusty_v8`; embedding
workerd would have inherited it whole ([[runtime-choice]]).

DO's model: `blockConcurrencyWhile(cb)` blocks every other event until `cb`
resolves, and input gates close around asynchronous storage. The sole backstop
against a hang is a **30-second timeout that resets the object** — a
data-losing mini-outage. Hold the gate across something that never completes
(a reentrant gate need, or a stalled external `fetch()`) and the object
freezes for up to 30 s, then is reset out from under its clients. Four moves
shrink this to near-nothing; three require owning the runtime:

1. **SQLite-synchronous-first removes the async-KV input gate.** DO's own
   docs: SQLite storage operations are synchronous and do not yield the event
   loop, so "you rarely need `blockConcurrencyWhile`." The gate-around-storage
   hazard is largely a KV-era artifact; Cells is SQLite-per-cell, so the
   storage path does not yield and needs no gate closed around it.
2. **Route long external waits through the durable fiber API, not a held
   gate** ([[durable-execution-fibers]]): a long external wait becomes a
   durable step that also survives eviction. Documented rule: the state-lock
   protects in-memory state across a **local** await; never wrap external I/O
   in it.
3. **Legible, not silent.** Owning the concurrency layer, a held/reentrant
   gate cycle can be detected and surfaced as a typed error naming the holding
   fiber and stack, instead of a blind 30-second stall→reset. Keep a bounded
   backstop, but make it inspectable.
4. **Make it a tested invariant.** A deterministic-sim schedule constructs a
   reentrant gate-hold and asserts bounded resolution or a typed error — never
   an unbounded stall ([[deterministic-sim-testing]]).

Cells preserves the documented 30-second reset backstop for compatibility, but
the gate implementation, failure diagnostics, and deterministic tests are
ours. Open: how much gate-cycle context can be surfaced without adding
bookkeeping to ordinary dispatch, and the right bounded backstop when a user
wraps `fetch()` in the state-lock anyway.

## Sources

- [1] https://www.cloudflarestatus.com/incidents/kdnfshk5vs51 — snapshot
  [[raw/2026-07-16-cloudflare-status-do-increased-errors]] (fetched 2026-07-16,
  re-fetched and archived 2026-07-22; unchanged, no public root cause)
- [2] https://orangecloud.report/products/durable-objects/ — snapshot
  [[raw/2026-07-12-orangecloud-durable-objects]] (fetched 2026-07-16, re-fetched
  and archived 2026-07-22; page last updated 2026-07-12, still 2/10)
- [3]
  https://simonwillison.net/2024/Oct/13/zero-latency-sqlite-storage-in-every-durable-object/
  (via simonwillison.net/tags/litestream/, fetched 2026-07-16)
- [4]
  https://developers.cloudflare.com/agents/runtime/execution/durable-execution/
  — snapshot [[raw/2026-06-16-cf-agents-durable-execution-fibers]] (page updated
  2026-06-16, fetched 2026-07-22)
- Gate-deadlock section: `raw/do-docs-2026-07-23/api__state.md`
  (`blockConcurrencyWhile` semantics, the 30-second reset timeout, input gates
  around async storage; fetched 2026-07-23), inference over
  [[runtime-choice]], [[durable-execution-fibers]], and
  [[deterministic-sim-testing]].


