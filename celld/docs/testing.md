# Testing

celld is new — a couple of releases old — so it cannot point at years in
production. This page is what it points at instead.

celld makes a small number of hard promises: an acknowledged write is durable,
a cell has at most one writer, and code written for Cloudflare Workers and
Durable Objects behaves the same here. Each promise is tested by trying to
break it, at the layer where it is easiest to falsify: the API contract by
differential execution against Cloudflare's own runtime, the coordination
protocol by deterministic simulation, and the whole system by breaking live
fleets.

## Conformance: two runtimes, one output

The compatibility claim is tested differentially. Workers and Durable Objects
programs — real applications, storage and alarm workouts, web-platform API
checks — run twice: on workerd, the same binary Cloudflare runs in
production, and on celld, on identical bytes. The outputs must match exactly.
That proves two things at once: the program is genuine Cloudflare code, and
celld reproduces the contract. There is no room for a test that encodes our
own runtime's opinion of what the API should do.

The corpus only grows. Every API surface celld gains arrives with fixtures
that must produce identical output on both engines, and suites are ported
from workerd's own tests: the Durable Objects contract, the web-platform
globals, the upstream Web Platform Tests. A release additionally replays
representative storage, SQL, alarm, streaming, WebSocket, and lifecycle
scenarios through the full `celld` binary in every deployment mode it ships.

## Simulation: the protocol under adversarial schedules

The bugs that kill systems like this one live in the coordination — an
ownership handoff interleaved with a crash, a lease renewal racing a takeover,
an alarm firing against a half-restored cell. Those windows are nanoseconds
wide and open once a month; waiting for them is not a test strategy. So the
coordination protocol — ownership acquisition, epoch fencing, leases, wake,
routing retries, pressure and eviction — is implemented as a
[pure decision core](https://github.com/denoland/celld/tree/main/crates/logic)
with no I/O of its own and driven in a simulator: the object store is an
in-memory model with injectable latency, compare-and-swap races, and lost
responses; clocks skew; nodes crash at any await point; cells are played by
scripted adversaries — the handler that never returns, the write stream
killed halfway through. V8 stays outside the boundary deliberately: it is
foreign nondeterminism, not protocol.

Every simulated run is driven by a seeded scheduler, so a schedule that
falsifies a property is not a flake — it is a seed, and the seed replays the
failure exactly, every time, until the bug is dead. Properties are checked for
safety (two writers in one epoch, a lost acknowledged write, a resurrected
lease) and for liveness (every armed alarm eventually fires, ownership
converges after a crash). A property is not considered held until it has
survived tens of thousands of seeds; the core protocols have run through
millions of distinct schedules.

Simulation has a classic failure mode of its own: the checker that cannot
fail. So the checkers are themselves tested — deliberately sabotaged variants
of the protocol are run against the properties to confirm that the properties
notice. A suite that stays green against a broken protocol is a bug in the
suite.

## Live fleets: what simulation cannot see

Simulation is deliberately blind to real S3 tail latency, real kernel and
filesystem behavior, V8 under memory pressure, and the general awkwardness of
machines. So the third layer is a standing fleet lab: commodity VMs from
ordinary providers, a real bucket, and a rotation of workloads — chat rooms
under WebSocket swarms, working sets shifting across tens of thousands of
uniquely checksummed cells behind hard residency ceilings, deployment
cutovers under load, density ramps to the memory boundary. It qualifies
releases; between releases it pushes density and fault coverage further.
Every run leaves an archived evidence bundle —
configuration, verification sweeps, per-node journals, kernel logs, phase
timings — and a red run is preserved with the same care as a green one,
because a failure the harness caught is a result, not a retry.

Faults are injected between verification passes that fetch cells through
arbitrary nodes and check their durable state exactly — status, body, and
full message ledger — so every run has a clean before-and-after. A cell may
go briefly unavailable while ownership moves, but its committed state must
survive intact and be served again from a live node.

The scenarios attack every seam we know of. `SIGKILL` a node mid-write-stream
and *delete its local database*, so recovery can only come from the bucket:
every acknowledged write is recovered, because the output gate held each
response until the write was durable. Freeze an owner, write to its cells
through peers, thaw it: it discovers its lease has moved and refuses to serve
stale state rather than resurrect it — the peer writes land exactly once, at
most one writer per epoch. Cut a node off from the bucket: it self-fences,
because "I can't replicate" means "I must stop owning," not
degraded-but-serving. Halt a whole host at the provider level, mid-workload:
its cells move to survivors, and the host rejoins with no duplicate
residency. Across every run of every scenario, no acknowledged write has been
lost and no committed state corrupted: the verification sweeps return zero
body, status, or missing-message failures.

## A few numbers we trust

Each number carries the condition it was taken under — a number without its
conditions is a rumor.

- **Epoch fencing holds under stampede.** Five hundred concurrent claimants
  contesting ownership of the same cells, 5,500 acquisition attempts: one
  writer per epoch every time, zero violations.
- **A warm resident request is local.** A request to an already-resident cell
  does zero bucket operations and returns in **p50 ~1.1 ms, p99 ~7 ms**
  (fixed-host measurement). Only cold activation pays for object storage.
- **A durable write costs one bucket round-trip.** That round-trip *is* what
  RPO=0 means — the response is held until the write is in the bucket — so the
  single-write latency floor is the storage round-trip, not something the
  engine can optimize away. Concurrent writes to one cell batch onto a shared
  upload, so per-cell throughput is not one-round-trip-per-write.
- **Restores are fast enough to be routine.** A 62 MB cell restores from the
  bucket in 1.35 s. Placement treats restoring a cell as ordinary work, not a
  disaster procedure.
- **Ten small nodes held real scale.** A ten-node fleet of 4-vCPU/8-GB
  machines carried **10,000 resident cells and 20,000 concurrent WebSockets**,
  and after halting two of the ten, every cell's data was available again on a
  survivor within ~11 s at the tail (with reserve headroom).

## The failure edges we intend to find

Confidence also means knowing where a policy stops holding, so those edges are
recorded rather than tuned away. The clearest one is reserve headroom: a fleet
packed to its hard resident ceiling has nowhere to place cells displaced by a
node loss, so simultaneous multi-node failure at the ceiling degrades where a
fleet with headroom does not. Measuring both sides of that line — healthy
restoration with reserve, and the red case without — is part of the work, not
an embarrassment to hide.

If you find an edge we haven't — a schedule that breaks a guarantee, a fault
we didn't inject, a number that doesn't reproduce — that is exactly the bug
report we want: [github.com/denoland/celld/issues](https://github.com/denoland/celld/issues).
