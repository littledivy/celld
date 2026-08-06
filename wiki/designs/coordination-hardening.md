# Coordination hardening — tracker

**Live tracker.** Two external reviews of celld's coordination layer
arrived within days of each other and largely found the same things by
different methods. This page consolidates their findings with our own
follow-ups, maps the overlap, and tracks status. Update statuses here;
the source analyses stay frozen.

Inputs:

- **Cellarium v1.8** — Yusuke Tanaka's parallel design, reviewed in
  [`history/cellarium-review-2026-08-06.md`](../history/cellarium-review-2026-08-06.md)
  (source: `raw/2026-08-06-cellarium-design-v1.8.md`). Design-first:
  fourteen review rounds over a from-scratch spec of the same problem.
- **Heyang Zhou's TLA+ review and patch** — model-checked the shipped
  protocol, found four concrete bugs plus a split-brain acked-write
  loss, and sent minimum fixes. Patch:
  `raw/2026-08-06-heyang-lease-patch.eml`; specs and tests:
  losfair/celld branch `tla-lease-safety-final` (pinned `a5443ef8`);
  his docs snapshotted at `raw/2026-08-06-heyang-specs-readme.md` and
  `raw/2026-08-06-heyang-external-consistency-proposal.md`.

That two independent efforts — one designing forward from first
principles, one model-checking backward from our code — converged on
the same weaknesses is the strongest possible signal about where they
are.

## Heyang's findings, briefly

Model scope: node leases, cell ownership, and their ordering; S3
linearizable; clocks perfect and shared (generous — violations need no
skew). All four bugs reproduced against the real decision core in his
branch's `crates/logic/tests/lease_safety.rs`.

- **BUG-1**: fence deadline anchored to lease-CAS *completion* while
  `expires_ms` was sampled *before* the round trip — the node serves
  past the deadline every peer reads, for an unbounded window. Plus an
  off-by-one (`> ttl` where peers test `expires_ms > now_ms`).
- **BUG-2**: an expired lease could be renewed — the renewal CAS is
  guarded on the lease's own ETag, which no peer contends, so it
  cannot retract a takeover already entitled to proceed. Split brain.
- **BUG-3**: an initial acquisition slower than the TTL installed a
  lease already dead to every peer (two round trips, `expires_ms`
  sampled before both; the BUG-2 continuity check only ran with a
  prior lease).
- **BUG-4** (liveness): `StartNodeLease` is a one-shot, so a
  continuous node whose first acquisition failed served nothing
  forever. Lazy nodes already recovered.
- **Split-brain durability loss** (`CelldPersistence.tla`): the output
  gate proves durability *within the writer's epoch prefix*, never
  that the prefix is still the live lineage. Under split brain a
  confirmed commit lands in an orphaned prefix and the next activation
  restores past it. Mutual exclusion is a *precondition* of RPO=0.
  Split brain is reachable today via clock skew (demonstrated:
  deterministic at 11s+ against the 10s TTL), VM suspend
  (`CLOCK_MONOTONIC` stops), or a blocked runtime.
- **Ungated egress**: `op_fetch`, service bindings, cell-to-cell RPC,
  and self-opened WebSocket frames leave the process before the write
  they follow is proved durable (repro: the 500-response write whose
  outbound charge already left). The gate covered only responses,
  hibernatable WS frames, and co-hosted dispatch.
- **No reset on failed proof**: a cell whose durability proof failed
  stayed resident and served the unproven write from local memory
  after telling the caller it failed.

His fixes: the four lease-timing corrections (anchor at sample time,
inclusive fence, renewal-must-precede-expiry, retry state); **C1** —
after each durability proof, one GET of `own.json`, refusing the ack
if the record no longer names this node at this epoch (a linearizable
read suffices: the LTX PUT preceded it, so any later takeover restores
a lineage containing the position); **C2** — every egress path awaits
the same ticket the response gate uses; **C3** — `StopCause::Reset`,
discarding the local image so the next activation restores from the
bucket. TLC: C1+C2+C3 hold durability and external consistency **even
under split brain**; what they cannot restore is single-copy read
semantics.

## The three-way overlap

| Issue | Cellarium v1.8 | Heyang | celld today |
| --- | --- | --- | --- |
| Lease expiry anchored at send-time sample; delay budget; equality toward fencing | §6.8 lease-safety conditions, stated as spec obligations | BUG-1/BUG-3, found and fixed | broken until patch lands |
| Renewal after expiry must fence, never resurrect | §6.8 inequality | BUG-2, found and fixed | broken until patch lands |
| Zombie ack into an orphaned lineage | §5.4: epoch-in-path protects data, epoch-in-head protects the promise; head CAS per commit | C1: ownership GET per proof (read, not CAS) | ack rests on fence timing alone |
| Non-durable state leaking through side effects | invariant 6; §6.8 continuous outputs | C2 egress gating, all channels | only responses/WS/co-hosted gated |
| Kill-and-rebuild on failed proof / non-clean stop | §6.2.1 + invariant 13 | C3 `StopCause::Reset` | cell stayed resident |
| Fail-forever liveness | liveness under partial synchrony (§10.7) | BUG-4 retry state | broken until patch lands |
| Empty-epoch resurrection; seals | §5.6: takeover marker + seal | **not addressed** (see below) | open — task #1 |
| Zombie *reads* (single-copy semantics) | invariant 10: leader-lease authority on every output | out of scope of his proposal, named as the residual | open — task #4 |
| ObjectIncarnation (delete/recreate) | §8.3 | not covered | open — task #5 |
| Wake-token attempt-uniqueness | §7.7 | not covered | open — task #6 |
| Exhaustive model checking of the lease core in CI | M0 gate, ~200-line spec | **done** — three specs with Broken* self-tests | adopt — task #3 |

Interaction worth stating precisely: **C1 narrows finding #1 but does
not close it.** With C1, acked writes survive empty-epoch chains (the
restore falls back to the old prefix, which contains everything acked
— his induction). What remains is *phantom resurrection*: a write
refused with a definite failure, or never acked, persists in the old
prefix, and a later activation behind an empty intermediate epoch
restores it. The takeover marker + seal converts "refusing to
acknowledge a write in an orphaned epoch" from a hope into a fact.

## DST versus TLC — the honest comparison

Our DST did not find BUG-1 through BUG-4; they shipped. TLC found them
in a two-node model in bounded time because the lease state machine is
small enough to enumerate exhaustively, and the bugs live in timing
interleavings (a round trip straddling an expiry) that scenario-driven
DST only hits if someone writes that scenario. The DST is stronger on
every other axis — it executes the real decision core, covers the
whole protocol surface plus faults, and its scenarios are regression
ratchets — but exhaustiveness on a small hostile subspace is the one
thing it does not do. This is exactly Cellarium §10.5's division of
labor: protocol small-configs → exhaustive model checking;
composition → DST. The two are complementary — but they carry
different maintenance costs. A spec must be kept in sync with a moving
implementation by hand or it silently checks yesterday's protocol; a
DST scenario executes the real core and cannot drift. Decision (ry,
2026-08-06): port every TLC counterexample trace to a DST scenario
**now**, landing with the fixes; adopting the specs themselves into CI
is deliberately the *last* work item, taken only once the protocol
surface they would pin has stopped moving.

Heyang's specs test their own teeth (`Broken*` configs re-derive each
counterexample), which meets the house rule that a checker earns its
place by failing when the mechanism breaks.

## Work items

Tracked in the session task list; statuses maintained here.

| # | Item | Source | Status |
| --- | --- | --- | --- |
| 1 | Empty-epoch resurrection: takeover marker + seal, restore excludes sealed epochs, DST scenario | Cellarium §5.6 | open |
| 2 | Review and land Heyang's patch (BUG-1..4, C1, C2, C3), with the TLC counterexample traces ported as DST scenarios in the same change; his `crates/logic/tests/` placement is not taken — coverage stays in `tests/` | Heyang | **landed 2026-08-06** — see the landing notes below |
| 3 | Adopt the TLA+ specs themselves; TLC in CI | Heyang + Cellarium M0 | **deferred to last** — sync burden; DST scenarios carry the ratchet meanwhile |
| 4 | Read authority: a stale owner serves reads for up to a TTL; decide and enforce the read promise | Cellarium inv. 10; Heyang residual | open |
| 5 | `deleteAll`/recreate lineage; incarnation dimension; conformance case | Cellarium §8.3 | open |
| 6 | Wake-token attempt-uniqueness; delete-after-completion lifecycle | Cellarium §7.7 | open |
| 7 | SQLite pragma/`VACUUM` surface vs celld-ltx (`wal_autocheckpoint`, checkpoint pragmas, `ATTACH`) | Cellarium §8.4 | open |
| 8 | Design record: write-ack fencing — status quo timing vs C1 GET vs per-commit head CAS | Cellarium §5.4/§6.2; Heyang C1 | **recorded 2026-08-06** — [`write-ack-fencing.md`](write-ack-fencing.md); C1 is the landed floor, head CAS the recommended target, decision open |
| 9 | Tier-2 degradation rules recorded before the fast-durability tier starts | Cellarium §6.5/§6.6 | **done 2026-08-06** — constraints recorded in [`rpo-zero.md`](rpo-zero.md) follow-up 2 |

Costs acknowledged up front: C1 adds one GET per durability proof (on
a path already waiting for replication); C2 makes an outbound `fetch`
after a write wait for durability — correct, and the place an
`allowUnconfirmed`-style opt-out will be asked for; C3 turns an
unprovable write into a cell restart. These are the prices of the
promises already claimed in [`rpo-zero`](rpo-zero.md).

## Landing notes (item 2, 2026-08-06)

Cherry-picked losfair/celld `f6bc32ab` with three drift resolutions
against main: `NodeAuthority::Inactive` → `Lapsed` and
`inactive_since_mono_ms` → `idle_since_mono_ms` (renames), his
`Phase::Dormant` (unowned) → today's `Phase::Inactive` in the
`StopCause::Reset` arm, and the two js.rs dispatch sites where main
had since added the `before` write-position sample — both the sample
and the egress-gate enter are kept.

The TLC counterexamples live in `tests/dst/src/lease_safety.rs`
(BUG-1 anchor + equality fence, BUG-2 late-landing renewal and late
renew timer, BUG-3 expired install, BUG-4 retry-not-die), and C3 is
asserted in the existing gate tests, which now require
`ReleaseResponse(Err)` *and* `StopRuntime(Reset)` followed by an
ownership re-read. Teeth verified: all six lease scenarios fail
against the pre-patch core — the late renewal visibly re-arms
generation-2 timers, the late renew timer visibly issues the CAS.
`timed.rs` now pins the fence to the *published* `expires_ms` of the
record in the modelled store rather than a constant offset from CAS
completion, which is the property TLC actually checked.

Two follow-ups recorded rather than taken here:

- **C1 sits in the shell** (`main.rs` intercepts the durability proof
  and re-reads `own.json`), which cuts against [`rpo-zero`](rpo-zero.md)'s
  rule that gate behavior is modeled in `celld-logic`. The shell maps
  an ownership mismatch to a definite failure, so the core's C3 reset
  composes correctly — but the ownership-confirm step should migrate
  into the core as an Effect/Event so DST can drive it. Folded into
  item 8, which owns the C1-vs-head-CAS decision anyway.
- **C2 has no conformance-level regression yet.** The egress gating is
  V8-side; the private corpus should gain a black-box case shaped like
  Heyang's repro (write, outbound call, kill before durability —
  assert the call never left). C3 *does* have one: the former
  "refuses to hibernate state the bucket cannot restore" runtime test
  pinned the wedged-resident behavior C3 removes — it now asserts the
  reset and, once replication heals, that the unacknowledged write
  never reappears (the black-box `FailedIsNotServed`).
