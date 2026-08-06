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
composition → DST. The two are complementary, and we should run both:
adopt the specs (task #3), and port every TLC counterexample trace to
a DST scenario so the fix is ratcheted in the harness we actually run
per-commit.

Heyang's specs test their own teeth (`Broken*` configs re-derive each
counterexample), which meets the house rule that a checker earns its
place by failing when the mechanism breaks.

## Work items

Tracked in the session task list; statuses maintained here.

| # | Item | Source | Status |
| --- | --- | --- | --- |
| 1 | Empty-epoch resurrection: takeover marker + seal, restore excludes sealed epochs, DST scenario | Cellarium §5.6 | open |
| 2 | Review and land Heyang's patch (BUG-1..4, C1, C2, C3), each fix with a DST scenario; decide test placement (his tests sit under `crates/logic/tests/`, our policy keeps coverage in `tests/`) | Heyang | open — priority: BUG-1/BUG-2 are live split-brain paths |
| 3 | Adopt the TLA+ specs; TLC in CI; port counterexample traces to DST | Heyang + Cellarium M0 | open |
| 4 | Read authority: a stale owner serves reads for up to a TTL; decide and enforce the read promise | Cellarium inv. 10; Heyang residual | open |
| 5 | `deleteAll`/recreate lineage; incarnation dimension; conformance case | Cellarium §8.3 | open |
| 6 | Wake-token attempt-uniqueness; delete-after-completion lifecycle | Cellarium §7.7 | open |
| 7 | SQLite pragma/`VACUUM` surface vs celld-ltx (`wal_autocheckpoint`, checkpoint pragmas, `ATTACH`) | Cellarium §8.4 | open |
| 8 | Design record: write-ack fencing — status quo timing vs C1 GET vs per-commit head CAS | Cellarium §5.4/§6.2; Heyang C1 | open — C1 is the cheap middle; head CAS additionally buys clock-free write safety and a natural home for seals |
| 9 | Tier-2 degradation rules recorded before the fast-durability tier starts | Cellarium §6.5/§6.6 | open |

Costs acknowledged up front: C1 adds one GET per durability proof (on
a path already waiting for replication); C2 makes an outbound `fetch`
after a write wait for durability — correct, and the place an
`allowUnconfirmed`-style opt-out will be asked for; C3 turns an
unprovable write into a cell restart. These are the prices of the
promises already claimed in [`rpo-zero`](rpo-zero.md).
