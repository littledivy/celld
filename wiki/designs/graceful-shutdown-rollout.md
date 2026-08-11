# Graceful shutdown and fast, safe rollout

**Status: phases 1-3 implemented and a loaded serial rollout validated,
2026-08-10; transport continuity remains open.** Signal-triggered bounded
handoff, restore-backlog telemetry, and certified same-node local adoption are
built. The clean path keeps ownership and reopens the exact local resident set
without per-cell R2 recovery. An 18-node rollout at 3,000 logical requests per
second retained balanced ownership and produced no terminal logical failures,
but clients observed 36,193 failed HTTP attempts and recovered 17,354 logical
operations by retry. The sections below retain the failure sequence that shaped
the implementation, including the 2026-08-09 cascading collapse and the first
cold-rematerializing preserve attempt.

This page records the implemented shutdown mechanism and the incidents that
shaped it. [[zero-downtime-upgrades]] defines the forward binary- and
application-upgrade contract. In particular, it does not require same-host
listener transfer and it does not treat application deployment as a binary
restart.

## What a deploy costs today, and why

A rolling restart restarts each node's `celld`. From the fleet's point of
view each restart is a hard kill, because there is no graceful path:

1. **No signal handler.** SIGTERM and SIGINT hit tokio's default action and
   the process dies instantly. The only graceful entry point is a
   `POST /shutdown` HTTP endpoint (main.rs:3314), which nothing in a normal
   `systemctl restart` / `docker stop` / `kubectl` flow calls.
2. **`/shutdown` does not drain.** Its handler sends on `shutdown_tx`; the
   serve loop's arm is a bare `break` (main.rs:4252) that returns and drops
   every in-flight connection and spawned request future. In-flight requests
   are dropped, not finished.
3. **No lease handoff.** The dying node leaves its owner records naming
   itself. A peer that receives a request for one of those cells reads the
   dead node's lease, sees it is still valid, and **forwards to the corpse**
   until the node lease TTL expires — `CELLD_TTL_MS`, default **10 s**. Only
   after expiry does a peer take over (logic/lib.rs:2714-2758).
4. **Cold re-warm.** When peers (or the restarted node) do take over, each
   cell cold-restores its SQLite state from the bucket. Under load, thousands
   of concurrent restores inflate object-store latency past the request
   timeout, and the retries amplify — the collapse mechanism recorded in
   [[fleet-cold-activation-r2-storm]].

So a deploy pays four separate costs: dropped in-flight requests, a 10-second
window of requests forwarded to a dead node, and a cold-restore burst that can
spiral under load. Multiply by every node in the roll.

## What already exists, and the one thing that does not

The handoff primitive is already built. `release_owner`
(ownership_store.rs:256) blanks a cell's owner record (`node: ""`, keeping the
epoch, guarded on the current ETag so it is safe under a race). A blank owner
record is the **immediate-takeover** case in the logic core
(logic/lib.rs:2489): a peer that reads it takes over at once with `epoch+1`,
no TTL wait. `release_owner` is reached through `Effect::ReleaseOwner`, which
the logic core emits from exactly one place: per-cell pressure eviction with
rebalancing (logic/lib.rs:3058). The `Message::Evict { rebalance: true }`
path (main.rs:1224) is its only trigger.

The gap is not the primitive. The gap is that **nothing calls it at
shutdown.** There is no node-wide "release all my cells," and the shutdown
path never touches eviction or release.

Readiness plumbing also mostly exists: `ready_to_serve()` (logic/lib.rs:500)
already reports unhealthy when the node is `fenced`. What is missing is a
`draining` state that flips health to unhealthy at the *start* of a shutdown,
so a load balancer sheds the node before teardown rather than during it.

## Design: the mechanism, not an orchestrator

celld must own the mechanism and must not own the orchestration. Only celld
knows about cells, leases, the output gate, and in-flight work, so only celld
can drain and hand off. Which node restarts next, batch size, image
distribution, canary percentage, and rollback are the orchestrator's job —
Kubernetes, Nomad, systemd, and Compose all already do rolling updates well,
and every one of them uses the same contract: stop the old process with
SIGTERM, wait for the new one to report ready, proceed to the next. If celld
behaves correctly inside that universal contract, every one of those tools
delivers a safe, fast rollout with no celld-specific command to learn. celld
ships no `celld rollout`. The engine contract is three pieces.

### 1. Signal → graceful shutdown

Add a `tokio::signal::unix::signal(SignalKind::terminate())` (and
`interrupt()`) source as a `select!` arm beside main.rs:4252, feeding the
existing `shutdown_tx`. A SIGTERM now begins a graceful shutdown instead of
killing the process. The orchestrator already sends SIGTERM and already grants
a grace window (`terminationGracePeriod`, systemd `TimeoutStopSec`) before
following with SIGKILL, so celld only has to do the right thing inside that
window it is already given.

### 2. Two-phase drain and handoff

On the shutdown signal, in order:

1. **Begin draining.** Set a `draining` flag that `ready_to_serve()` /
   `healthy()` reads (main.rs:3304), so `/health` returns unhealthy and the
   load balancer stops sending new requests to this node. Keep serving what is
   already in flight.
2. **Refuse new work, drain in-flight.** Stop `listener.accept()`, answer
   every new request with a 503 plus `Connection: close` (a request for a
   cell the node just released would otherwise re-claim it and undo the
   handoff), explicitly close idle HTTP/1 keep-alives, and keep polling the
   `connections`, `do_calls`, `websockets`, and `gate_calls` futures until
   they complete or a deadline passes.
3. **Release all owned cells — bounded.** `Event::ReleaseAll` marks the core
   draining, and a pump keeps at most `max_releases` handoffs in flight
   (`CELLD_RELEASES`, default 128), taking the next resident as each one
   completes. An unbounded walk here would start a durability proof per cell
   at once — a 5,000-cell node would recreate the restore storm against the
   bucket, and trip the eviction-ceiling invariant besides. A cell that is
   active when the drain begins is skipped and picked up by the pump the
   moment its activity finishes, so in-flight work completes on the node
   serving it and the cell still leaves before exit. Every `own.json` is
   blanked, so peers take over immediately (no 10 s TTL wait). The pump also
   walks cells already evicted to `Dormant` with their record kept — a
   sticky or idle eviction, or a release whose earlier write failed — and
   blanks those records directly; releases in flight count against the same
   `max_releases` ceiling as the proofs.
4. **Exit clean.** Exit as soon as the handoff, its release writes, and the
   in-flight work are all done — an idle node exits at once — bounded by the
   overall deadline so one stuck request, release, or actor status probe
   cannot wedge shutdown past the orchestrator's grace window. The drain
   waits on `occupied == 0 && releasing == 0`: a released cell leaves
   occupancy before its record write commits, so an exit gated on occupancy
   alone aborts its own releases mid-flight. Exit without unwinding because
   a deadline can leave live V8 tasks that cannot be destructed safely.

The bounded pump, the request gate, and the active-cell pickup came out of
the 2026-08-09 review of the first implementation, which shipped none of the
three: it fanned out an eviction per resident in one event (an instant
`validate` panic past `max_evictions`, before any storm), released before the
drain so active cells were skipped forever, and its DST test used one cell,
which hid all of it.

Loaded validation on 2026-08-10 exposed two adapter gaps. Hyper can end a failed
connection without dropping its service future, so the connection now aborts
its active Worker requests explicitly. A cancelled Worker also drops its
ordinary host ops while preserving explicit `waitUntil` work. These changes
let a dropped Worker-to-Durable-Object route reach the core's `Event::Cancel`.

The first GCE node run (2026-08-10,
[gce-run-friction-2026-08-10](../history/gce-run-friction-2026-08-10.md))
found the release race the fixture latency had been hiding: the drain exited
on `occupied == 0` while the release write — a GET plus a retry-free
conditional PUT — was still in flight, so a graceful stop left `own.json`
owned and the successor waited out the node lease. Localhost minio answers
inside one 50 ms drain poll; a real bucket does not. Fixed 2026-08-11: the
core exposes `releasing()`, the drain waits for it to reach zero, the pump
releases `Dormant`-kept records, an indefinitely failed release is retried
while the drain window is open, and a rejected release settles instead of
re-reading a record this node can never blank. The DST ratchets in
`tests/dst/src/timed_release.rs` fail if any of it is removed. A
node-lease delete on exit was considered and left out: the released
records already make the lease irrelevant to takeover, and a lease
write on the exit path is new failure surface for a 10 s payoff that
only materializes when everything else already failed.

### Loaded-fleet result

A same-binary restart at 3,000 rps tested the complete shutdown contract on an
18-node fleet. The first node stopped without a panic or SIGKILL, but its drain
used the complete 25-second deadline. It exited with 574 residents still
occupied and 128 evictions in flight. The two drivers peaked near 300 failures
per second and recovered to zero failures after approximately 140 seconds.

The safety gate stopped before node 2. The restarted node held 122 residents,
while each peer held 2,283-2,425. The fleet never reported `restoring=0` during
the 180-second gate because ordinary cold misses continued under healthy load.
The pre-roll baseline itself had 1-7 restores per node. Exact zero therefore
does not distinguish a drained restart burst from a healthy active fleet.

An unloaded serial reset returned all 18 nodes to zero residents. The unchanged
3,000 rps ramp then converged to 40,050 residents, with 2,179-2,300 per node,
and produced nine consecutive zero-failure ten-second windows. This recovery
proves that the runtime correction can sustain balanced load. It does not prove
that a loaded serial rollout is safe. Do not continue such a rollout after one
node until the orchestrator accounts for both a relative restore backlog and
persistent ownership skew.

### 3. Readiness paces the roll — on the restore backlog, not a health gate

The first draft of this phase said `/health` should report not-ready until a
freshly started node "re-acquired ownership and warmed." That does not survive
contact with the architecture. Ownership is lazy: a restarted node starts empty
and, with a round-robin ingress and no consistent hashing, its old cells
re-home to whatever peer next routes to them, not back to it. The node warms
only on traffic it cannot receive until it is ready — a deadlock — so "warmth"
cannot mean "my cells are hot." Worse, a health check that fails under load is
the classic antipattern that turns a busy fleet into a dead one: every node
sheds at once, capacity goes to zero, and the outage is total.

So phase 2 does not touch `/health`. A node that is cold-restoring is still
serving and stays in the load balancer. Instead the node publishes its
**cold-activation backlog** — cells that hold an activation permit plus cells
queued behind the activation ceiling (`State::activation_backlog`,
`activation_permits` + `activation_waiters`) — into its lease load record
(`NodeLoadWire.restoring`). A capacity waiter already holds a permit, so this
counts every admitted or queued cold route exactly once. The backlog is zero
only when the node has no cold work at that instant. A healthy active fleet can
keep a small nonzero backlog because new cold misses continue to arrive.

The orchestrator reads it. The restarted node itself is empty, so its own
backlog is ~0 at once; but the burst lands on its **peers**, and the rollout
already waits on every peer through `celld diagnose`. `fleet.sh wait_ready`
currently requires every peer to report `restoring=0` twice before it restarts
the next node, so an initial zero sample cannot advance the roll before new cold
work arrives. The loaded-fleet result above shows that this condition fails safe
but can remain false forever. The next gate must compare the post-restart
backlog with the healthy pre-restart baseline and must also reject ownership
skew. This keeps the split clean: celld owns the mechanism, and the orchestrator
owns the pacing policy.

## The honest limit: handoff is necessary, not sufficient

Graceful shutdown removes two of the four costs outright — dropped in-flight
requests, and the 10-second forward-to-a-corpse window. It does **not** remove
the cold-restore cost; it relocates it. When a draining node blanks its owner
records, its peers take over and cold-restore those cells from the bucket, so
the restore burst moves to the peers at handoff time instead of being paid
when the node restarts. Spread across the surviving peers it is smaller and
proactive rather than reactive, but the object-store dependency is unchanged.

At fleet scale under load, the roll therefore still needs one of: the
orchestrator easing offered load during the deploy (belt-and-suspenders, and
trivial once readiness gates the pace); backpressure or coalescing on
concurrent cold restores so a restore burst cannot outrun the object store
([[fleet-cold-activation-r2-storm]] is the same root cause); or preserved
warmth across the swap.

## Clean same-node reload

The first preserve implementation retained the owner records and files but did
not reconnect them. A replacement handled the first request for each cell as a
normal same-node acquisition: read `own.json`, advance the epoch with a CAS,
and restore from R2 because the old live `db.sqlite` was not an `.evicted`
snapshot. The loaded-fleet trial therefore preserved placement but produced the
same cold-rematerialization failure wave. It also exposed an unbounded local
leak: the cache pruner counts `.evicted` files, not live-named databases left by
process exits. One node held 30,539 `db.sqlite` files for about 2,200 residents.

The corrected protocol uses the existing filesystem layout as the cell
inventory and one fixed-size certificate as the clean-shutdown proof. It does
not write a manifest of cell IDs:

1. The old process stops every ingress source, drains active work and output
   gates, and blocks background wake and pressure admissions.
2. It takes the exact `(cell, epoch)` resident projection from the decision
   core, closes those runtimes and replication handles, and retains their live
   database and WAL paths.
3. It deletes every other live-named database. This first clean stop repairs
   the historical leak; `.evicted` snapshots remain a separate bounded cache.
4. Only after the resulting filesystem inventory exactly equals the resident
   projection does it atomically write `.clean-reload.json`. The certificate
   contains the stable node ID and the old process generation, not cell IDs.
5. The replacement consumes that certificate. Its initial node-lease CAS must
   replace the exact named generation while the prior lease is still live. A
   missing, expired, or competing generation disables local adoption.
6. After that CAS succeeds, the core scans the paths and reopens each cell at
   the existing epoch. The ordinary activation ceiling bounds isolate startup,
   and readiness stays false until every local activation settles.

The restart therefore performs a fixed number of R2 lease operations. It does
no per-cell owner read, owner CAS, replica listing, or replica restore. Local
work remains proportional to the resident count because the replacement must
reopen each SQLite database and V8 realm.

The safety boundary is deliberate. A local path grants no authority. Only the
conditional replacement of the exact live node generation enables adoption.
After an unclean stop, an expired lease, a failed cleanup, a missing resident
path, or an inventory mismatch, no certificate is published or accepted and
the existing per-cell recovery path remains authoritative. The output gate
still re-reads `own.json` before acknowledging a write, so a clock-skew
takeover cannot turn a late upload to the resumed epoch into an acknowledged
lost write.

## Phasing

1. **Signal + drain + release + clean exit.** The high-value, well-scoped
   change. Turns a deploy from a fleet-wide crash into a drained handoff with
   immediate takeover. This is the one to build first.
2. **Restore-backlog pacing.** The node publishes its cold-activation backlog
   (`restoring`) in its lease. The first exact-zero fleet gate fails safe under
   continuous load, so a baseline-relative backlog and ownership-balance gate
   remain. This is not a `/health` gate — see section 3.
3. **Clean same-node reload.** Reopen the certified local resident set under a
   single node-generation CAS, with no per-cell remote recovery.
4. **Restore backpressure.** Bound the hard-crash and failed-fast-path cold
   recovery that a clean reload cannot remove.

Phase 1 alone would have turned both of the 2026-08-09 incidents from
collapses into bounded, drained restarts, and it is measurable against tonight's
before-numbers.
