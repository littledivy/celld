# Release lab

The release lab is celld's empirical hill-climb mechanism: run a realistic
standalone fleet, isolate one limit at a time, preserve exact evidence, turn
runtime findings into deterministic tests where possible, and expand the
workload when the remaining cost is a real dependency floor.

The executable harness and complete command reference live in
[`../tests/lab/README.md`](../README.md). This page is
the durable summary of the method, known-green envelope, and current red
frontiers. Chronological run detail belongs in each run's commit message and
collected `.state/results/` evidence; runs through 2026-08-06 are in the
retired log (`git show 1100d816:wiki/history/log.md`).

## Non-negotiable shape

- The fleet runs with **no CMCP** enrollment, presence, deployment push, or
  storage provisioning. `celld deploy` and each daemon use the shared bucket
  directly.
- Peers advertise Tailscale MagicDNS names. celld authenticates peer HTTP but
  does not terminate TLS, so the encrypted overlay supplies confidentiality.
- A clean performance or cost claim starts from a fresh R2 bucket. Dirty
  historical buckets are useful only for explicit migration, reconciliation,
  and coexistence experiments.
- Every candidate is a clean exact commit and every result records the image,
  component hashes, runtime policy, node inventory, workload manifest, and
  evidence checksum.
- Vultr provisioning climbs 1 → 2 → 4 → 6 → 8 → 10 nodes. The eleventh node is
  a credentialless driver/spare, outside the ten-node cost denominator.
- A dedicated reaper VM holds a separately scoped Vultr credential and deletes
  only exact-tagged lab resources after a six-hour workload lease. Parent R2
  and operator Vultr credentials never leave the operator machine.

## Two build lanes

**Candidate lane.** `fast-candidate.sh` builds the public Dockerfile locally,
reuses BuildKit caches, archives an exact commit, and loads it onto the fleet.
This is the quick red/green loop and is not release evidence.

**Release lane.** A surviving commit passes the complete private gate, is
exported to the public repository, and is built by the public release workflow.
Final fleet evidence uses the immutable GHCR manifest digest and verifies the
public commit, Cargo version, celld binary, and esbuild version on every node.
(Evidence from the external-replicator era also pinned a Litestream binary;
that binary left the image when the backend was removed on 2026-08-04 — see
[`retire-fake-litestream.md`](../designs/retire-fake-litestream.md).)

Source-only warm candidate builds have taken roughly 23–27 seconds; build,
pack, transfer, and load has taken about a minute. The cache boundaries in the
public Dockerfile prevent an ordinary celld edit from rebuilding V8 or the
AWS dependency graph. The harness also prunes superseded
rebuildable images while retaining the installed rollback point and evidence.

## One iteration

1. State one falsifiable hypothesis and change one runtime or operating-policy
   variable.
2. Preregister workload, duration, deadlines, correctness oracle, resource
   ceiling, and expected ownership transition.
3. Reproduce the smallest known-red transition before increasing scale.
4. Capture phase-level timings, driver output, exact ledgers, diagnostics,
   process restarts, journals, resource samples, and ownership distribution
   before changing failed state.
5. Fix the cause, not the bound. Add the cheapest test that fails without the
   correction, including DST when the mechanism can be modeled sans I/O.
6. Repeat the identical experiment, then repeat independently before promoting
   a claim.

Move to another workload when latency localizes to object storage or network,
the tail is sparse and not repeatable, or a proposed optimization would add
more protocol/state complexity than the measured cost warrants. The purpose is
wide release confidence, not perfecting one percentile indefinitely.

## What the phase timings mean

Every snapshot summarizes structured events at p50, p95, p99, max, and mean:

- cell route: latch, owner/node lookup, capacity selection, lease permit,
  conditional acquire, replica discovery, restore, and registry insertion;
- isolate startup;
- stateless Worker queue and execution;
- WebSocket route resolution and local/peer dispatch; and
- outer WebSocket connection work through preparation of HTTP 101.

This separation has repeatedly prevented a network or R2 tail from being
misnamed as V8 execution, and has exposed serial restore, queueing, and
admission bugs that unit-scale testing could not show.

## Known-green envelope

These are measured results, not target claims:

| hill | strongest clean result |
| --- | --- |
| fleet residency | 10,000 resident cells across ten Vultr nodes |
| WebSockets | 20,000 concurrent clients held after the connection-epoch fix |
| N-2 node loss | all 10,000 cells retained on eight survivors with 1,563/1,250 high/low watermarks; affected-request availability p50/p95/p99/max 4.9/10.9/11.2/11.2 s; exact ledgers |
| recurring alarms | 1,000 hibernating cells × 3 generations, exactly 3,000 fires; lateness p50/p95/p99/max 8.63/11.47/15.10/21.19 s (arm-time durable entries, dedicated 1 s wake tick) |
| actor rings | 1,000 independent ten-cell rings, 10,000 addressable cells; 151,993/151,993 hops, about 1,267 traversals/s, p99 6.04 s |
| static deployment | `celld deploy`, A→B rolling switch, zero integrity/status mixing; expected transport interruption only when directly addressed nodes restart |
| stateless Workers | ten local generators: about 55.7k fleet no-op RPS; CPU workload knee near concurrency 64 at about 40.3k RPS |
| storage partition | one node black-holed from R2 under load: self-fence at 11.7 s against a 10 s TTL, zero integrity errors, all 1,000 ledgers exact, recovery p99 6.1 s |

The N-2 result established a policy point: the configured hard resident ceiling
is not a steady-state target. A failure claim needs explicit admission reserve.
Ten nodes at 1,000 residents need a 1,563 ceiling (or equivalent spare
capacity) to retain roughly 20% headroom after losing two nodes.

The alarm result established another: resident scheduling is precise to the
500-ms poll (p99 494 ms), while hibernated alarms pay a roughly 19-second p99
restore/admission tax at this scale. Serial wake had been p99 174 seconds;
bounded activation concurrency fixed the mechanism rather than relaxing the
oracle.

## Important fixes harvested by the lab

- blocking restore work moved off Tokio's only runtime thread;
- cold activation continues independently when an ingress client times out;
- capacity admission forwards to a healthier peer instead of returning a
  client-visible retry;
- pressure shedding is bounded and separate from admission pressure;
- one oldest-first stateless Worker queue replaced per-isolate queues that
  stranded remote WebSocket opens;
- new process sessions used fresh Litestream watch directories so memory
  tracked current residency rather than every database from experiment history
  (external-replicator era; backend retired 2026-08-04);
- the Litestream child received a default `GOMEMLIMIT=512MiB` to bound
  synchronized small upload buffers (external-replicator era; the child no
  longer exists, and the OOM it fixed is recorded in the spec sheet);
- due alarm activations run with bounded concurrency;
- cell activation publishes residency only after restore, runtime startup, and
  registry insertion all succeed;
- dead-node reconciliation retires markers incrementally, deduplicates cells
  across expired generations, and backs off permanent failures; and
- lab evidence is scoped to the measured window and exact installed image.

## Current red frontiers

### More addressable cells than residency

Two thousand concurrent ten-cell rings create 20,000 addressable cells while
the fleet can keep about 10,000 resident. A simultaneous whole-fleet takeover
remains red. Runtime Workers and activation slots become expensive waiters, and
nested actor calls can form a residency wait graph while R2/replication work
is contended (these runs predate the celld-ltx switch; replication was the
external Litestream child). More Workers increase the number of waiters rather
than throughput.
This needs an architectural scheduling/admission change, not another pool-size
tuning pass.

The strongest safe configuration tested in that red shape was 128 stateless
Workers and 96 concurrent activations, retaining 32,919 of 40,000 connections.
This experiment is deliberately beyond the 10,000-resident v0.0.1 proof, but it
is the next important eviction/residency hill.

**2026-08-02 — measured, and it is oversubscription rather than a defect.**
`ACTOR_BENCH_ACTORS` counts ring *groups* and each group addresses `ring_size`
distinct cells, so the two configurations are 10,000 and 20,000 cells against a
fleet ceiling of 10 x 1,000. The green run sits exactly at capacity; the red one
is 2x oversubscribed. Fleet-wide residency of 9,000 is correct saturation, not
over-counting.

Reproduces from a freshly restarted fleet: 1,000 rings gives 643 rps with zero
failures, 2,000 rings gives 12.9 rps with 419 client timeouts, `capacity_wait`
p99 5.18s, `restore_us` 3.6ms. An admission-latch fix (`may_admit`, waiters no
longer asserting node pressure) was written, shipped to the fleet, and moved
nothing: 13.18 rps against 12.86. The waits are genuine, so the latch was not
the binding constraint.

The knee was then measured, and it is a defect rather than a limit. Sweeping
oversubscription against the 10,000-cell ceiling, restarting the fleet between
every point:

| ratio | cells  | rps   | failures | p50     |
|-------|--------|-------|----------|---------|
| 1.00x | 10,000 | 692.7 | 1        | 134ms   |
| 1.05x | 10,500 | 565.5 | 297      | 80ms    |
| 1.10x | 11,000 | 108.3 | 336      | 150ms   |
| 1.20x | 12,000 | 12.8  | 475      | 8,269ms |
| 2.00x | 20,000 | 12.9  | 419      | 7,801ms |

The knee sits between 1.05x and 1.10x, and 1.20x is already indistinguishable
from 2.00x — past the knee the system is in a fixed-cost stall rather than
doing proportionally more work.

Two mechanism hypotheses have been tried and both are dead, each having
survived a plausible story, a passing simulation, and a fleet deployment: the
global admission latch (fix shipped, 13.18 rps against a 12.86 baseline — no
effect, kept only as a correctness improvement) and strict-LRU eviction under
cyclic access (sampled eviction shipped, 39.7 and 34.9 rps against 108.3 for
LRU — actively worse, reverted). See the retired log for both.

The surviving lead is that a ring traversal re-touches its cells over several
seconds, so recently-used cells are in flight and evicting one stalls a nearly
finished traversal. That predicts a measurement before any fix: how often is
an evicted cell re-activated within one traversal's lifetime?

### Historical deployment classes

The long-lived actor bucket contains replicas for `Counter` and `ChatRoom`
while the active deployment exposes `BenchActor`. Reconciliation correctly
restores durable truth and fails actor-name validation, retaining its markers,
but the system has no class rename/delete migration contract. Native
`celld deploy` now rejects rename, delete, transfer, non-SQLite, and malformed
migration metadata before publishing any object; it no longer converts an
unsupported requested transition into an ordinary deployment. CMCP-published
manifests and already-historical classes still need an explicit quarantine or
migration policy. Backoff prevents a restore storm; it is not that policy.

### Partition-shaped storage faults

The first real partition (2026-08-01) found celld's data safety intact and
its self-fence PROMISE broken: with R2 black-holed (packets dropped, not
refused) the renewal future parked inside the lease lock and the fence
decision behind it never ran, so a node served 124 seconds past a 10-second
TTL. An independent watchdog thread now owns the fence and it verifies at
11.7 seconds on the same fault. The general lesson outlives the fix: a fault
that HANGS is a different fault from one that FAILS, and every celld test
before this one injected the failing kind. Fault matrices should carry both
shapes wherever a timeout or a lease is load-bearing.

### Object-store tails and diagnostics

R2 behaves well as the durable spine but poorly as an unbounded synchronous
fan-out target. The lab should keep activation and reconciliation concurrency
bounded, reuse local replicas, and distinguish bytes-throughput from
time-to-first-availability. `celld diagnose` also needs to prioritize live
leases or avoid sequential per-expired-record cost: readiness should scale with
the current fleet, not every process generation ever written.

## Next experiments (2026-08-01 first-principles review)

The lab so far has proven load (density, sockets, RPS, alarms) and crash-fault
recovery (process kill, VM loss). It has not yet tested the safety invariant
under partition, the storage spine failing, realistic state sizes, durability
under an acked-write definition, or time. Ordered by leverage:

1. **Split-brain fencing under real partition.** One-writer-per-epoch has only
   been validated in DST and by killing owners; a dead node cannot misbehave.
   Partition a live owner (open WebSockets, writes in flight, optional clock
   skew) with iptables/`tc` so it keeps running while its lease expires and a
   peer takes over. Oracle: no divergent ledger, the fenced process commits no
   replicated write, exact fencing latency. A red result here invalidates the
   product thesis, which is why it must be run for real.
2. **R2 outage and brownout injection.** The bucket is membership, ownership,
   deployment, and durability, and it has never failed in any experiment.
   Black-hole R2 egress mid-load: do resident cells keep serving, what do
   lease renewal and fencing do, is restoration a thundering herd? Then
   brownout with injected 200 ms–5 s latency to map which paths are
   synchronously coupled to storage tails.
3. **Acked-write RPO measurement.** A driver records every HTTP-acked write;
   `kill -9` the owner at varying write rates; count acked-but-lost writes.
   The originally proposed gate — Litestream's `POST /sync {wait:true}` —
   shipped differently: the in-process output gate
   ([`rpo-zero.md`](../designs/rpo-zero.md)) holds each write's response until
   replication, and RPO=0 is now measured and default-on. The surviving
   insight stands: durability is a measured, tunable axis whose price is
   per-write replication latency.
4. **Root-cause the persistent degraded restore regime.** The h32→h16 revert
   not recovering (restore p50 2.5 ms → ~9 s, sticky) is the most alarming
   unexplained result in the log. The observation predates the celld-ltx
   switch (restore then ran through the external Litestream child), so first
   re-establish whether the regime exists at all under celld-ltx. If it does,
   bisect per-restore timing into R2 GET, replica restore, executor queue
   wait, and SQLite open; test whether node restart or replica reuse clears
   it. Name the mechanism before any more tuning.
5. **Chain-depth admission staircase on the clean ring bucket.** Mint the
   scoped parent for `celld-ring-lab-20260801`, hold overcommit fixed at 2x,
   sweep hop depth 1/2/3/5/10. The wait-graph model predicts collapse
   threshold scales inversely with depth; confirm or kill it quantitatively,
   then probe the candidate fix (caller releases residency while awaiting
   downstream) on the same corpus.
6. **Per-cell state-size staircase.** Every run to date uses toy databases.
   Seed cohorts at 1/10/100/1000 MB of SQLite and measure restore time,
   replication lag, hibernation cost, memory, and R2 cost as functions of
   size. This likely moves the residency and cold-wake numbers by an order of
   magnitude, direction unknown.
7. **Write-throughput hill.** No experiment has pushed durable write rate.
   Find max sustained writes/s for one hot cell and fleet-wide; watch WAL
   growth, sync cadence, and replication memory. Historical, still
   unexplained: the external Litestream child's RSS was measured at
   2.9–3.2 GB on idle nodes despite the 512 MiB `GOMEMLIMIT`; the child is
   retired, but verify celld-ltx does not reproduce the shape.
8. **72-hour soak with churn.** Longest run so far is minutes-to-hours; the
   product claim is always-on. Three days of mixed load with periodic rolling
   deploys, node restarts, and alarm cadence, sampling memory, bucket object
   count, LTX/marker accumulation, and $/cell-day. Answers whether marker
   hygiene converges or merely decelerates growth.
9. **Noisy-neighbor isolation.** All workloads are homogeneous and polite.
   One hostile cell per node (CPU spin, heap growth, alarm spam, 100 MB
   responses); measure p99 damage to colocated cells, Worker-pool starvation,
   and whether pressure eviction targets the offender or its victims.
10. **Cold-activation decomposition and warming.** The 19-second p99
    hibernated-wake tax is the worst user-visible green-envelope number.
    Instrument activation stages (ownership CAS, R2 fetch, restore, V8 init),
    then test replica reuse and due-alarm prefetch against the same
    1,000-room wake corpus. Target cold wake p99 under 2 s or a measured
    explanation.

Still queued from earlier reviews: alarm storms combined with node loss and
rolling deploy; class migration/quarantine on a deliberately dirty bucket;
multi-region WAN topology (deferred until 1–2 pin down storage coupling); and
a real load-balancer retry contract scoped by the cutover run.

The roadmap is a queue, not a requirement to combine every stressor into one
uninterpretable run.
