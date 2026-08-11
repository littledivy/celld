# Zero-downtime upgrades

**Status: proposed, 2026-08-10.** The clean same-node reload mechanism is
implemented and has preserved ownership and local SQLite state across a loaded
18-node binary rollout. The retry-aware client completed that rollout with no
terminal logical failures, but it observed 36,193 failed HTTP attempts. Hot
application replacement is not implemented: standalone nodes read the current
deployment at startup, and a managed deployment notification currently re-execs
the complete celld process.

This page defines the forward contract. [[graceful-shutdown-rollout]] records
the implemented shutdown and clean-reload mechanism and the incidents that
shaped it. [[deployments]] records the application artifact, pointer, canary,
and schema-migration model.

## Decision

celld will not depend on Pingora and will not require file-descriptor transfer
between two processes. That mechanism can provide excellent continuity on one
Linux host, but it is not the portable contract used by Kubernetes, systemd,
Nomad, or a container scheduler that replaces a process on another machine.

The portable design uses stable logical identity, readiness, bounded drain,
generation fencing, persistent state, and bounded request waiting or retry.
Same-host process overlap can remain a future optimization, but correctness and
the availability claim cannot depend on it.

Binary and application upgrades are separate operations:

| axis | binary upgrade | application upgrade |
| --- | --- | --- |
| changes | celld, V8, the host API, LTX implementation | the immutable Worker bundle and bindings |
| process replacement | required | not required in the target design |
| ownership change | none on the clean local path | none |
| local SQLite reopen | required | not required |
| safe transition unit | one logical node | one stateless generation or one cell |
| rollback | restart the previous exact executable | select the previous compatible bundle |
| hard problem | an absent owner process | state and protocol compatibility between app versions |

Application deployment is therefore the easier availability problem. It is not
necessarily the easier correctness problem because a new application can
migrate durable state that an old application cannot read.

## What zero downtime means

The phrase hides three different guarantees. They must remain separate.

1. **Durability continuity:** no acknowledged write is lost, and no stale
   process can acknowledge output. This is the RPO=0 invariant and is required
   in every planned and unplanned transition.
2. **Logical request continuity:** every well-formed operation admitted during
   a planned upgrade completes successfully within a documented deadline. A
   bounded internal wait or an idempotent client retry can satisfy this level.
3. **Transport continuity:** no TCP connection, HTTP attempt, WebSocket, or
   stream is interrupted. This requires a continuously present network endpoint
   and protocol-specific draining. It is not the portable baseline.

The initial product target is durability continuity plus logical request
continuity. celld must not describe a rollout as zero downtime merely because
the fleet stays reachable or retries eventually make a benchmark green. The
rollout evidence must report both terminal logical outcomes and failed
transport attempts.

Transport continuity can be promised only for a deployment shape that supplies
a stable ingress and supports the relevant connection-drain protocol. It cannot
be an unconditional engine claim.

## Non-goals

- Do not embed a fleet rollout controller in celld. The orchestrator selects
  the node order, batch size, maintenance window, pause, and rollback.
- Do not require two celld processes to execute one cell concurrently.
- Do not treat a local database path as ownership authority.
- Do not make the Managed Control Plane part of serving correctness.
- Do not claim that an arbitrary application rollback is safe after a schema
  migration.
- Do not hide raw failed attempts from telemetry.

## Current measured baseline

The 2026-08-10 LAX fleet held 40,088 resident cells on 18 nodes. Two drivers
offered 3,000 logical requests per second through HAProxy, including 20 durable
writes per second with application idempotency keys. A serial preserve reload
completed in approximately seven minutes.

The clean reload kept the same cell placement and performed a fixed number of
remote lease operations per node. It avoided per-cell owner reads, owner CASes,
replica listings, and R2 rematerialization. The replacement reopened the local
resident paths at the existing epochs.

The remaining 8-12 second process gap produced:

- 31,005 HTTP 500 attempts from healthy ingress nodes that still resolved a
  cell to the temporarily absent owner;
- 5,188 HTTP 502 attempts during the load balancer's backend-health race;
- 17,354 logical operations that succeeded after at least one retry;
- zero terminal logical failures across 1,503,031 offered operations; and
- a worst observed logical latency of 13.909 seconds.

The 500s are an engine routing problem. Logs identify `peer owner unreachable`
with a connect failure to the node being replaced. The 502s are an ingress
continuity problem. A node-local readiness check reduces that race but cannot
remove propagation delay from every load balancer or service proxy.

This result establishes a useful baseline. It does not establish transport
continuity, and it depends on a 30-second logical deadline and idempotent
writes.

## Portable orchestrator contract

celld exposes a mechanism rather than an orchestration product. A compatible
orchestrator must be able to perform this sequence:

1. Stage an exact binary or application artifact without changing live traffic.
2. Ask one target to drain and make its readiness probe fail.
3. Allow a configured grace period for active work and durability gates.
4. Replace or update the target.
5. Wait for the target to publish a fresh generation and become ready.
6. Require workload and fleet health to remain inside policy before proceeding.
7. Stop and restore the previous exact artifact when a gate fails.

Kubernetes implements this shape with readiness and startup probes, a `preStop`
hook, `terminationGracePeriodSeconds`, and a rolling controller. A StatefulSet
plus a persistent volume can preserve one logical node's identity and local
state. A Deployment or rescheduling event that cannot preserve both must use
the ordinary handoff and remote recovery path.

Kubernetes endpoint removal is asynchronous with process termination. The
engine and client therefore cannot assume that readiness removes every ingress
race before the process exits.

## Binary upgrade state machine

A binary upgrade replaces the engine process and every V8 isolate. The stable
object across that replacement is the logical node, not its PID, container ID,
Pod UID, or IP address.

```text
serving
  -> draining
  -> locally certified
  -> replacement absent
  -> successor adopting
  -> serving

failure before certification -> handoff or ordinary recovery
failure after certification  -> fenced successor recovery or rollback
deadline expiry              -> ordinary expired-node takeover
```

### 1. Stage

The orchestrator places the exact new executable or image beside the old one.
It keeps the previous exact selector available. Staging does not alter the node
lease, owner records, local databases, or readiness.

Old and new binaries coexist during every fleet rollout even though they do not
serve as the same logical node concurrently. Release metadata must therefore
declare peer-protocol, node-record, owner-record, LTX, clean-certificate, and
deployment-manifest compatibility. A rollout stops before replacement when the
two versions cannot interoperate in both directions. Persistent format changes
use an expand/contract sequence so the staged rollback binary can still read
state written during the canary.

### 2. Announce a planned replacement

The old process changes its node lease from `serving` to `restarting`. The
record includes its current process generation and a bounded replacement
deadline. Cell owner records continue to name the logical node.

This is one remote mutation per process, not one mutation per resident cell.
Peers that resolve a cell to the node can now distinguish a planned absence
from a dead owner.

The lifecycle field is a hint, not authority. Its generation and expiry are
covered by the same conditional-write rules as the node lease. A stale process
cannot extend or clear a successor's lifecycle state.

### 3. Drain

The process fails readiness, stops accepting new application work, closes idle
keep-alives, and finishes every admitted request, actor call, output gate,
service call, asset call, and WebSocket policy action within a deadline.

The process does not release cell ownership on the clean local path. It freezes
new alarm and pressure work, closes the exact resident set, prunes non-resident
live paths, and writes the existing fixed-size `.clean-reload.json`
certificate only after the filesystem inventory matches the core projection.

### 4. Replace and adopt

The successor starts with the same stable `CELLD_NODE` and persistent data. Its
first node-lease CAS must replace the exact predecessor generation before that
lease expires. The CAS also publishes the successor's current address, so a
Kubernetes Pod IP or container address can change without changing cell owner
records.

Only that successful CAS authorizes consumption of the local certificate. The
successor reopens the certified cells at their existing epochs under the normal
activation ceiling. It reports not-ready until adoption settles. A path alone
never grants authority.

Any missing path, inventory mismatch, expired lease, competing generation,
unsupported storage format, or failed CAS disables local adoption. The node
then uses the ordinary fenced handoff and remote restore path.

### 5. Route through the replacement window

A healthy peer that resolves a request to a `restarting` logical node must not
immediately translate a connection refusal into a generic HTTP 500. It does
the following within a small, bounded budget:

1. Re-read the node lease after backoff.
2. Forward to the successor when the generation and address advance.
3. Stop waiting when the request is cancelled or its deadline expires.
4. Return `503 Retry-After`, with a machine-readable planned-restart reason,
   when the bounded wait cannot complete.

Only a connect failure that proves the request did not reach the owner is safe
for transparent engine retry. A truncated response is ambiguous because the
old process could have committed the operation. The graceful drain prevents
that case for admitted planned-upgrade work; idempotency keys remain necessary
when a client retries a non-idempotent operation after an ambiguous failure.

Waiting must have its own concurrency and memory ceiling. It must not hold an
activation permit, a resident slot, or a durability permit while the owner is
absent. Cancellation must remove the waiter immediately.

### 6. Fence and recover

The replacement window is bounded. If no valid successor appears before the
lease deadline, peers use the ordinary expired-node takeover path. They never
wait indefinitely for a planned restart and never accept a late local
certificate after another node advances a cell epoch.

The output gate continues to verify current cell ownership before acknowledging
a write. Planned replacement does not weaken the RPO=0 proof.

## Application upgrade state machine

An application deployment must not restart celld. The engine already has the
immutable bundle and CAS pointer model; it needs a live generation transition
inside the running process.

Today this is not true. `celld deploy` tells operators to restart existing
nodes. The managed deployment agent executes the current celld binary again
when it receives a deployment notification. That preserves some process
identity but still interrupts the listener and rebuilds the runtime. It is an
intermediate implementation, not the target contract.

### Artifact preparation

Each node downloads and validates the immutable target bundle before it changes
traffic. Validation covers hashes, module sizes, required engine features,
bindings, classes, and migrations. A failed preparation leaves the current
generation untouched.

Nodes poll `deploy/current.json` as a backstop. A notification only reduces
latency; it is not authority and is not required for convergence.

### Stateless Worker transition

A node can construct the new stateless runtime generation beside the old one.
After construction succeeds, one atomic generation pointer sends new requests
to the new runtime. The old runtime finishes its admitted requests and is then
destroyed.

This is conventional red/green inside one celld process. It requires no owner
change, SQLite reopen, process restart, or node-readiness failure.

### Stateful cell transition

A Durable Object remains a single writer. Two application versions never
execute the same cell concurrently. Each cell changes version at a safe point:

1. Resolve the cell's target version from the rollout pointer and a stable hash
   of its ID.
2. Stop admitting new calls to that cell and queue them within a bound.
3. Finish its active calls, output gates, and explicitly retained background
   work.
4. Seal the old isolate and retain the owned SQLite and replication handles.
5. Construct the new isolate against the same owned storage and epoch.
6. Atomically mark the cell as running the new application version.
7. Release queued calls to the new isolate.

The transition does not release ownership and does not restore from R2. Its
unavailable unit is one cell for one isolate startup, not one process for every
cell on the node.

An idle or hibernated cell selects its target version on its next activation.
A continuously resident cell needs a maximum version age so `--drain` cannot
leave old code alive forever.

### Canary and rollback

Application rollout is by cell population, not traffic splitting. A stable
hash assigns the same cells to a canary percentage on every node. The
orchestrator expands the percentage only after logical failures, latency,
durability, alarms, and resource use remain healthy.

Rollback selects the previous immutable bundle and transitions affected cells
at their next safe point. It is valid only when the previous code understands
the current durable schema and cross-version protocol. Expand/contract schema
changes and explicit compatibility metadata are the supported path. A pointer
flip cannot reverse an incompatible SQLite migration.

During a partial rollout, v1 and v2 cells can call one another. Their service,
RPC, alarm, and serialized storage contracts must therefore be compatible for
the entire rollout and rollback window.

### Long-lived connections

A portable process replacement cannot keep an established WebSocket or stream
alive after its process exits. The binary-upgrade baseline sends an explicit
service-restart close signal, gives the client time to reconnect through a
healthy endpoint, and preserves application session state in the cell. This is
logical session continuity, not transport continuity.

An application upgrade can pin an admitted connection to its old stateless or
cell generation until it closes. A maximum connection or generation age is
still required, or one connection can retain old code indefinitely. A forced
transition uses the same explicit reconnect contract.

## Platform mappings

### systemd and Docker

- Keep `CELLD_NODE` and `/var/lib/celld` stable.
- Stage the new executable or image before stopping the old process.
- Invoke the preserve drain, and set `TimeoutStopSec` or `docker stop --time`
  beyond the celld drain deadline.
- Restart the same logical service and require readiness before proceeding.

### Kubernetes

- Use a stable logical node identity. A StatefulSet ordinal is the natural
  source when a Pod represents one celld node.
- Mount persistent local state when clean adoption is required.
- Use `/__celld/health` for readiness and startup probes.
- Use a `preStop` action to begin preserve drain and wait for it to finish, and
  make the Pod grace period longer than the complete hook plus celld deadline.
- Publish the new Pod address through the node-generation CAS. Do not store a
  Pod IP permanently in each cell owner record.
- Pace one unavailable logical node at a time unless measured fault reserve
  permits a larger batch.

`maxSurge` does not make two active copies of one logical celld node safe. A
surge Pod can prepare an artifact or join as a different empty node, but it
cannot serve the old node's cells until the generation fence transfers
authority.

### Unstable local storage

When the scheduler cannot reattach the old local data, the clean adoption path
is unavailable. The old process must hand off cells before exit when possible;
after a crash, the fleet uses expired-owner takeover and remote restore. This
path costs work proportional to the affected cells and must remain protected by
restore backpressure.

Zero logical downtime across arbitrary node loss ultimately requires a warm or
hot replica that can assume ownership. A planned-restart protocol cannot turn
missing storage into a local restart.

## Rollout gates and telemetry

Every upgrade records both the mechanism and the client result.

Binary rollout gates:

- exact executable or image revision;
- one authoritative generation per logical node;
- resident floor and ownership balance;
- local-adoption count and rejection reason;
- restore backlog, pressure, shedding, and durability backlog;
- planned-owner waiters and their age;
- raw connect, timeout, 500, 502, and 503 attempts;
- retry-recovered and terminal logical operations; and
- logical latency through at least one maximum request deadline after the last
  replacement.

Application rollout gates:

- immutable bundle and pointer generation;
- prepared, active, draining, and failed runtime generations by node;
- cell population by application version;
- per-version logical error and latency;
- per-cell transition time and queue depth;
- alarm and service-call behavior across versions; and
- schema and feature compatibility failures.

Readiness proves that one process can serve. It does not prove that a rollout
is healthy. The orchestrator advances only after a sustained workload-health
window as well as the ownership and resource gates.

## Required tests

The deterministic model must cover:

- exact predecessor-to-successor generation replacement;
- two would-be successors racing for one logical node;
- lease expiry before, during, and after local certification;
- a successor with a different network address;
- cancellation and bounded capacity for planned-owner waiters;
- a crash at every binary-upgrade state transition;
- a late old process attempting to publish or acknowledge output; and
- fallback from rejected local adoption to ordinary recovery.

The runtime matrix must cover:

- a Kubernetes-shaped replacement with a stable node ID, persistent data, and
  a changed IP;
- zero per-cell R2 ownership or replica operations on the clean path;
- no overlap between old and new cell execution;
- ambiguous connection failure and idempotent write retry;
- stateless generation swap while old requests remain active;
- stateful per-cell version transition with retained SQLite state;
- a failed new bundle that leaves the old generation serving; and
- compatible and incompatible rollback.

The fleet test must report terminal logical outcomes separately from raw
attempt failures. A green retry ledger without the raw ledger is not acceptable
evidence.

## Delivery phases

1. **Name the binary replacement window.** Add the generation-bound
   `restarting` lifecycle state and return a deliberate 503 instead of a
   generic owner-unreachable 500 when bounded waiting expires.
2. **Bound peer continuity.** Re-resolve a planned successor after proven
   connect failures, with cancellation and a separate waiter ceiling. Repeat
   the 18-node rollout and measure whether owner-unreachable attempts disappear.
3. **Prove the portable shape.** Add a black-box changed-address replacement
   and publish systemd, Docker, and Kubernetes examples that use the same
   engine contract.
4. **Remove process restart from application deploy.** Prepare and atomically
   swap stateless runtime generations inside one process.
5. **Move stateful cells by code generation.** Implement the bounded per-cell
   safe-point transition and stable-hash canary rollout.
6. **Add compatibility policy.** Gate application expansion and rollback on
   engine features, application protocol, and durable-schema metadata.

Transport-level socket handoff is not on the critical path. Reconsider it only
if the portable mechanism meets the logical continuity target and raw ingress
failures remain a material product problem.

## Open questions

- What is the maximum planned-restart wait, and how does it compose with an
  ingress and client deadline?
- Does the node lease contain the complete lifecycle state, or does it point to
  a separate generation record?
- Can a failed successor safely restart the previous binary after it has
  replaced the node generation but before every local cell reopens?
- Which background tasks must finish before a stateful application version can
  change, and which can be transferred?
- Where is the active application version recorded for alarms and diagnostics
  when a cell is hibernated?
- What schema-compatibility declaration is enforceable rather than advisory?
- Which request classes can celld retry transparently, and which require an
  application idempotency key?

## Sources

- [[graceful-shutdown-rollout]] — implemented drain, handoff, clean local
  adoption, and fleet incidents.
- [[deployments]] — immutable application artifacts, population canaries, and
  schema migration.
- [Pingora quick start](https://github.com/cloudflare/pingora/blob/main/docs/quick_start.md)
  — same-host listener transfer and old-process drain.
- [Kubernetes Pod lifecycle](https://kubernetes.io/docs/concepts/workloads/pods/pod-lifecycle/)
  — readiness, terminating endpoints, and the termination grace period.
- [Kubernetes container lifecycle hooks](https://kubernetes.io/docs/concepts/containers/container-lifecycle-hooks/)
  — `preStop` ordering and deadline behavior.
