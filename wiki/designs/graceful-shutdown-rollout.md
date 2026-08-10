# Graceful shutdown and fast, safe rollout

**Status: design, 2026-08-10.** Motivated by the standing-fleet rollout
incidents of 2026-08-09 (`~/.celld-lab/episodes.jsonl`): deploying a new
image to 18 nodes drove the fleet into a cascading collapse at 36k rps, and
into the start of the same spiral even at 6k. A deploy today is
indistinguishable from a fleet-wide crash. This is a real gap for a system
whose pitch is fleet resilience.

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
2. **Stop accepting, drain in-flight.** Stop `listener.accept()`, but keep
   polling the `connections`, `do_calls`, `websockets`, and `gate_calls`
   futures until they complete or a deadline passes. This is the change from
   the bare `break` to a bounded drain.
3. **Release all owned cells.** Walk the node's resident/owned cells and issue
   the release — either `Message::Evict { rebalance: true }` per cell or a new
   `Message::ReleaseAll` that pushes `Effect::ReleaseOwner` for each. Every
   `own.json` is blanked, so peers take over immediately (no 10 s TTL wait)
   the instant they next route to those cells.
4. **Exit clean.** Return `Ok(())` / `exit(0)`, bounded by an overall deadline
   so one stuck request cannot wedge shutdown past the orchestrator's grace
   window.

### 3. Readiness reflects warmth (paces the roll)

`/health` should report not-ready on a freshly started node until it has
re-acquired ownership and warmed, then ready. Because every orchestrator waits
for ready before restarting the next node, honest readiness makes the
orchestrator pace the roll correctly with no pacing logic in celld. This is a
smaller, independent change and can land after phase 1.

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
warmth across the swap. Warmth preservation is the deepest and is out of scope
here: committed cell state is already safe via `restore_cell`, but the
in-memory V8 isolate and open SQLite handles are lost on any process swap,
including the existing exec-in-place re-exec (control_plane.rs:76). Preserving
them would need a new successor-handoff or shared-memory mechanism and is its
own design.

## Phasing

1. **Signal + drain + release + clean exit.** The high-value, well-scoped
   change. Turns a deploy from a fleet-wide crash into a drained handoff with
   immediate takeover. This is the one to build first.
2. **Readiness warmth gating.** `/health` not-ready-until-warm, so orchestrators
   pace the roll without celld pacing logic.
3. **Restore backpressure and/or warmth preservation.** Removes the last cost,
   the cold re-warm, so a roll is safe even under full load without easing it.

Phase 1 alone would have turned both of the 2026-08-09 incidents from
collapses into bounded, drained restarts, and it is measurable against tonight's
before-numbers.
