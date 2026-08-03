# Simulations

celld's reliability claims come from running a real fleet and breaking it on
purpose. This page records what we broke and what survived, so the confidence
in celld rests on observed behavior rather than on design intent. It grows as
we re-run more scenarios.

Every result below comes from a live ten-node fleet carrying ten thousand
resident Durable Object cells — one SQLite database each, continuously
replicated to an S3-compatible bucket, with a single authoritative writer per
cell fenced by an epoch in the object-store path. Faults are injected between
verification passes that fetch cells through arbitrary nodes and check their
durable state exactly: status, body, and full message ledger. Across every
scenario here, **no committed cell state was ever lost or corrupted.**

## What survived

**A hard process crash loses nothing.** SIGKILL a node and its resident cells
are orphaned instantly. Every one was re-acquired and served from its
replicated state by a surviving node; a 30-cell sample recovered 30/30, with
time-to-availability around 5.7 s median and 11.5 s worst case.

**A returning partitioned owner cannot corrupt state.** We froze a node so it
still believed it owned its cells, wrote to those same cells through peers, and
thawed it. It discovered its lease had moved and self-fenced instead of serving
stale data. All 15 affected rooms verified clean afterward — the peer write
present exactly once, the original seed intact, ledgers consistent. No
split-brain: at most one writer per epoch, enforced through the bucket, even
against an owner that comes back to life.

**A node that cannot replicate stops owning.** Killing a node's Litestream
replication process is caught within about two seconds: the node self-fences
rather than accept writes it cannot prove durable. "I can't replicate" is
treated as "I must stop," not as a degraded-but-serving state.

**Losing a whole host is a non-event for the data.** Powering off an entire
node mid-workload orphaned its cells; a 20-cell sample recovered 20/20 at
around 5.9 s median, and the host rejoined cleanly with no duplicate residency
when it came back.

Between each fault, full verification sweeps returned zero body, status, or
missing-message failures.

These recovery times are consistent with the earlier engine's measured N-2
availability restoration (roughly 5 s median), which is the bar celld is meant
to hold.

## The failure edges we intend to find

Confidence also means knowing where a policy stops holding, so those edges are
recorded rather than tuned away. The clearest one is reserve headroom: a fleet
packed to its hard resident ceiling has nowhere to place cells displaced by a
node loss, so simultaneous multi-node failure at the ceiling is expected to
degrade where a fleet with headroom does not. Measuring both sides of that line
— healthy restoration with reserve, and the red case without — is part of the
work, not an embarrassment to hide.

## Status

This is an early, deliberately incomplete ledger. It currently covers the
single-fault cases above. Multi-node loss at the packing ceiling,
sustained-churn workloads, and longer network partitions are being re-run and
will be added here as they land, each with the same before-and-after
verification discipline.
