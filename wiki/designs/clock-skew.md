# Clock skew: what the node lease promises without a shared clock

**Status: analysis complete, fix undecided (2026-08-07).** This page owns
the skew story: what overlaps, by how much, what contains it, and the
menu of fixes with their real costs. The decision at the bottom is
open (ry). Provenance: denoland/celld#132 (mizchi), which reproduced
the overlap through the public `State::on_event` API, and the residual
[`coordination-hardening.md`](coordination-hardening.md) already named:
"split brain is reachable today via clock skew."

## Three clocks, one comparison

A node lease crosses three clocks that nothing synchronises:

- the **owner's wall clock** writes `expires_ms = anchor + ttl`;
- a **peer's wall clock** judges it: entitlement is
  `now_peer >= expires_ms`;
- the **owner's monotonic clock** fences it: authority ends at
  `anchor + ttl` of monotonic time.

The owner CAS is atomic, but it cannot reach into the old owner's
local authority state. A peer whose wall clock runs `s` ms ahead of
the owner's becomes entitled `s` ms before the owner's fence fires,
and for that window two owner epochs hold local authority at once.
This is not a protocol bug in the BUG-1..4 sense; it is what wall
clock TTL leases mean.

## The boundary of the TLA+ result

Heyang's model gave every node a perfect shared clock — deliberately,
and generously: his four bugs need no skew, and each was a real
shipped defect. Their fixes are ratcheted in
`tests/dst/src/lease_safety.rs`. Mutual exclusion under skew was
therefore never proved, and is in fact false. The two results
compose, they do not overlap: with shared clocks the hand-off is
exact; with skew `s` the overlap is exactly bounded by `s`.

## What holds today

- **The overlap is bounded by the skew.** Before the lease-timing
  corrections, BUG-1 made the window unbounded (a whole CAS round
  trip past every peer's entitlement). Now the owner fences at
  `anchor + ttl` on its own monotonic clock, no matter what any other
  clock says.
- **Zero skew, zero overlap.** A peer defers one millisecond before
  the published expiry and is entitled at it — the same instant the
  owner's fence fires.
- **The overlap cannot lose acknowledged writes.** C1 (the
  post-durability-proof ownership recheck), C2 (all egress gated),
  and C3 (reset on failed proof) hold durability and external
  consistency even under split brain — TLC-checked. Mutual exclusion
  is an availability-and-cleanliness property here, not the thing
  RPO=0 rests on.

All three claims are executable:
`tests/dst/src/lease_skew.rs` demonstrates the overlap at 5ms of skew
against the 90ms test TTL, pins the fence that bounds it, and pins the
exact zero-skew hand-off. The demonstration is an anti-vacuity
ratchet: it *asserts the overlap happens*, so the day a fix lands it
fails and forces this page and its own header to be rewritten.

## The acceptance test, verbatim

The property #132 asks for, which fails on today's core and becomes
the acceptance test of any fix:

```rust
#[test]
fn mutual_exclusion_holds_under_clock_skew() {
    const SKEW_MS: u64 = 5;
    let a = owner_node();
    let effects = b_reads_a_lease_at(ANCHOR_MS + TTL_MS - 1 + SKEW_MS);
    assert!(!(a.node_authoritative() && is_takeover(&effects)));
}
```

Observed failure: `CasOwner { epoch: 2, takeover: true }` issued while
node A is still authoritative.

## The siblings margin cannot fix

The same residual lists **VM suspend** and **a blocked runtime**.
Suspend is the instructive one: `CLOCK_MONOTONIC` stalls, so a resumed
owner believes it has lease time left while the fleet moved on hours
ago. No peer-side margin touches that — the peer already took over,
correctly. The fix is owner-side and nearly free, because every core
event carries `now_ms`: fence when the owner's **own wall clock**
passes `expires_ms`, in addition to the monotonic deadline. That
closes suspend to within the owner's own clock sanity, and any skew
fix below should carry it along.

## The fix menu

Mutual exclusion under *unbounded* skew is unachievable with wall
clock TTL leases. Every real fix picks a skew budget `M` and spends it
somewhere.

**1. Peer-side margin.** Entitlement becomes
`now_peer >= expires_ms + M`. Exclusion holds for skew <= `M`; a dead
node's cells move `M` later than today. One predicate in the core —
every judge of a *foreign* lease (the route path's lease read, the
dead-node scan, the wake scan) funnels through a single
`lease_live(record, now_ms, margin)` with `M` in `Config`, so the DST
can turn it. Renewal cadence unchanged: the owner's obligations still
end at `expires_ms`.

**2. Owner-side early fence.** The dual: the owner serves only to
`anchor + ttl - M`, peers unchanged. Same bound, but the cost lands on
the owner as a shorter effective lease and a tighter renewal deadline.
Takeover latency is the cheaper currency, so option 1 dominates this
unless renewal pressure is ever the scarce thing.

**3. Observer-side monotonic aging.** Drop the wall-clock comparison:
a peer records `(etag, first_seen_mono)` and is entitled only after
the *same* record has sat unchanged for a full TTL on the peer's own
monotonic clock. Renewals CAS a new etag every `ttl/3`, so a live
record never ages — that is how aging distinguishes live from dead
with no wall clock at all. Absolute skew becomes irrelevant; only
clock-rate drift matters (microseconds over a 10s TTL), so `M` is
effectively zero and nobody's NTP is trusted.

Costs of 3, in honest order: **takeover latency** — a first observer
waits up to a full TTL, and that lands on the request path when a
user request hits a freshly dead owner; **state** — per-node
observations in the core, and a two-phase shape in every scan; **S3
ops** — a distant third. Steady-state routing is unchanged (live
etags keep moving; the route cache serves repeats), requests during
the aging window share one observation, and the scans amortize to
zero extra reads by carrying last sweep's etags into this one — one
extra sweep of latency, not extra GETs. A dead-owner takeover goes
from one lease GET to two-to-four. Node deaths are rare; this is
noise.

## Recommendation, and the open decision

Option 1 plus the suspend cross-check, `M` defaulting to something
honest like `ttl / 5`: a small, DST-first change whose acceptance test
already exists, with option 3 recorded here as the upgrade path if
fleet clock discipline ever becomes untrustable. Whichever lands, the
TLA+ spec should grow bounded skew (`|skew| <= M`) and re-check mutual
exclusion — that is the difference between the DST trace passing and
the property holding for all traces.

**Decision: open (ry).** Until it closes, #132 stays open, the
demonstration test keeps the overlap from being forgotten, and C1-C3
keep it from costing anything durable.
