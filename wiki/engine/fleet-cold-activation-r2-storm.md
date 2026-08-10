# Fleet cold-activation overload spiral

**Status: cancellation correction validated on the fleet; a loaded serial
rollout remains unsafe; observed 2026-08-09 and refined 2026-08-10.** A rolling
restart under load can leave cold-route work alive after every caller has
disconnected. A resident ceiling then turns that work into a long activation
queue and eviction churn. Object-store latency can trigger the overload, but
it did not sustain the 2026-08-10 recurrence.

This is an availability failure. The incident found no acknowledged write
loss and did not test RPO=0. A correction must preserve the existing rules for
an ambiguous ownership CAS and an output-gated write.

## A balanced reproduction isolated cancellation from skew

At 04:58Z, the same fleet reached 3,001 successful requests per second with
approximately 0.7 timeout failures per second. All 18 nodes held between
2,148 and 2,305 cells. No node reported pressure, shedding, or queued cold
work. This result corrected the earlier skewed baseline: a balanced fleet can
serve the 3,000 rps workload.

A serial binary rollout then restarted two loaded nodes. Each stop consumed
the complete 30-second Docker grace. The first node logged 37 failed
ownership releases and 10 Tokio shutdown panics. The second logged 26 failed
releases and seven panics. The rollout advanced while failures were still
10-16% because `restoring=0` excluded cold work that already held an
activation permit. Failures returned to zero approximately two minutes after
the rollout stopped.

A later full restart removed almost all residency. A new load ramp reproduced
the cancellation spiral from a balanced empty fleet. At 39 seconds, the fleet
held 18,355 cells with a range of 932-1,124 per node, but it served only 156
rps and recorded 6,656 timeouts in the ten-second driver windows.
`restoring` reached 3,495. At 79 seconds, it reached 11,606 and the two driver
windows contained 15,951 timeouts. The drivers stopped before the ramp
reached 3,000 rps.

This run separates two properties. Placement distributed abandoned work
evenly, so an even resident count did not mean healthy load distribution.
The missing cancellation alone can create the positive-feedback queue from a
balanced start.

## Fleet validation of the correction

The corrected binary repeated the balanced cold-start procedure on the same
18-node fleet. At 39 seconds, it served 206 successful requests per second,
recorded approximately 621 timeout failures per second, held approximately
15,300 residents, and reported approximately 2,300 restores. At 79 seconds,
it served 873 successful requests per second, recorded approximately 960
timeout failures per second, held approximately 30,000 residents, and reported
approximately 3,000 restores. The old binary served 156 and 235 successful
requests per second at the same checkpoints, while its restore backlog grew
from 3,495 to 11,606.

The corrected fleet converged instead of entering positive feedback. It held
2,169-2,307 residents per node, served 3,000 successful requests per second,
and reported zero failures for more than 70 seconds. A second empty-fleet ramp
ended with all 40,050 cells distributed at 2,179-2,300 per node and nine
consecutive zero-failure ten-second windows. No node reported pressure or
shedding in either steady observation.

A same-binary loaded restart then exposed a separate rollout limit. The first
node exited cleanly but reached its 25-second deadline with 574 residents still
occupied and 128 evictions in flight. Driver failures peaked near 300 per
second and returned to zero after approximately 140 seconds. The restarted
node then held only 122 residents while peers held 2,283-2,425, so the rollout
stopped before node 2. The cancellation correction prevents the unbounded
orphan-work spiral. It does not preserve warmth or balanced ownership across a
loaded process restart.

## The 2026-08-10 incident was not a clean capacity test

The 18-node fleet used a 5,000-cell resident ceiling, 96 concurrent cold
activations, and four concurrent evictions per node. Two drivers offered 3,000
requests per second across 40,000 cells. Each request had a one-second client
deadline.

A deployment restart and an earlier 3,000 rps run overlapped first. The
drivers ran from 03:06:29Z to 03:11:06Z while the serial restart ran from
03:06:27Z to 03:18:54Z. Nodes restarted early retained the cells that they
acquired under load. Nodes restarted later discarded their warm state after
the load stopped. The next run therefore started with ownership and residency
skew. It does not establish that a balanced, warm fleet fails at 3,000 rps.

The second run started at 03:29:44Z. Successful throughput peaked near 2,000
rps during the ramp, then fell as the offered rate reached 3,000 rps. At 179
seconds, the drivers reported 896 successes per second and 2,104 timeout
failures per second. The timeout share was 70%. Both drivers stopped at
03:32:50Z.

## Evidence for orphaned route work

Four nodes reached the resident ceiling and developed long route waits. The
other 14 nodes reported a maximum activation-slot wait below one millisecond.

| node | residents | mean slot wait | maximum slot wait | mean capacity wait | mean restore |
| --- | ---: | ---: | ---: | ---: | ---: |
| n1 | 5,000 | 321 s | 441 s | 40.6 s | 11.0 ms |
| n2 | 5,000 | 349 s | 474 s | 41.3 s | 8.9 ms |
| n3 | 5,000 | 342 s | 499 s | 39.9 s | 9.6 ms |
| n5 | 5,000 | 105 s | 177 s | 27.0 s | 14.2 ms |

The `activation_slot_wait_us` measurement is the time before the first route
effect starts. For a dormant cell that also waits for capacity, the capacity
wait overlaps that measurement. Remote-owner routes on the same nodes still
showed waits longer than 300 seconds, so the activation queue itself was
blocked. Restore latency was two to four orders of magnitude smaller.

The shed counters continued to increase after both drivers stopped. From
03:35Z to 03:42Z, n1, n2, n3, and n5 shed another 1,058, 1,080, 1,060, and
421 cells respectively. This work had no live external caller.

The 1% Parquet trace sample provides an independent view:

- 1,657 of 3,695 `celld.fetch` spans failed near 1.008 seconds with `The
  client has disconnected`.
- All 3,994 sampled `celld.cell_fetch` spans succeeded. Their p95 duration was
  0.6 ms.
- After the drivers stopped, the sample contained 966 `celld.cell_fetch`
  spans and 44 `celld.cell_startup` spans, but no top-level `celld.fetch`
  spans.

The application handler was healthy. Cell execution and startup continued
after the ingress requests had ended.

## The production path drops cancellation before routing

Direct Durable Object ingress creates a cancellation channel in
`main.rs`. Dropping the Hyper request sends on that channel. However,
`dispatch_do_call` deliberately waits for `app.request(scope)` before it
observes the channel. `AppHandle::request_with_mode` sends a
`Message::Request` and waits on a oneshot reply with no drop guard.

The logic core already has `Event::Cancel`. `State::cancel` removes a request
from `WaitingActivation` or `WaitingCapacity` when no other request needs the
cell. Production `main.rs` never emits that event. The actor therefore keeps
the request in its maps and queues after the receiver disappears. When the
route eventually completes, sending the reply fails, but ownership, restore,
runtime startup, and publication have already happened.

The 15-second operation deadline does not bound this interval. It starts for
an ownership, capacity, restore, startup, or publication effect. A cell can
wait indefinitely in `WaitingActivation` before any effect exists.

## The resident ceiling amplifies the missing cancellation

An activation permit covers the complete cold route. `WaitingCapacity` also
holds that permit. On a full node, a request for a dormant cell that still
names the node as owner waits for an eviction. Only four evictions can run at
once, and each one must prove durability before it releases capacity.

Enough dormant requests consume all 96 activation permits. Fast ownership
reads for unrelated cells then wait behind them. The requests reach their
one-second client deadlines, but the missing cancellation keeps their places
in both queues. Each completed eviction admits old work, which restores a cell
for an absent caller and creates more replacement churn at the ceiling.

The resulting loop is:

1. A restart under load creates cold demand and ownership skew.
2. Some nodes reach their resident ceilings.
3. Self-owned dormant cells wait for capacity while holding activation slots.
4. Unrelated cold routes queue behind those slots.
5. Clients disconnect, but their route requests stay queued.
6. Eviction and activation service abandoned work instead of current demand.

Slow object-store restores can begin this loop, as in the first rollout
collapse. In the measured recurrence, the long tail came from queue and
capacity waits after restore latency had recovered.

## Why the tests stayed green

The deterministic model applies to the events it receives. The activation
budget test explicitly proves that `Event::Cancel` removes a queued cold
route. That test is useful and correct. The adapter does not deliver the live
disconnect as that event.

The black-box request-cancellation test waits until a handler is running
before it disconnects. It verifies request-signal and handler-abort semantics,
not a disconnect during ownership resolution or activation admission.
Capacity tests wait for successful responses and do not abandon a cold route
while a full node is waiting for an eviction.

A regression test needs the missing composition: occupy the activation or
resident budget, start another cold request, disconnect it before its first
route effect, and prove that it causes no later restore, startup, publication,
or capacity replacement.

The implemented black-box regression creates 32 Worker-to-Durable-Object cold
routes with one activation slot and delays every ownership operation. It waits
until all 32 routes enter admission, disconnects every caller, and then submits
a live sentinel. The test leaves 31 routes queued on `fcfdc8fb`. The corrected
binary leaves at most the one ownership operation already in flight and passes
three consecutive runs. A separate test keeps an idle HTTP/1 connection open
and proves that shutdown closes it and exits in less than five seconds.

The correction changes the rollout signal too. `restoring` now counts every
cell that holds an activation permit plus every cell queued for one. A
capacity waiter already holds a permit, so the count includes active and
queued cold work exactly once. The fleet gate requires two consecutive zero
observations before another restart.

## Correction boundaries

The first correction gives each HTTP connection ownership of its active Worker
request IDs. A transport close aborts those requests even when Hyper retains a
service future. A cancelled Worker with no `waitUntil` work drops its host ops,
and every Durable Object host op owns an internal cancellation channel. Dropping
that route waiter emits `Event::Cancel`.

Cancellation in an admission queue removes all work. An ownership operation
that is already in flight can still finish because an ambiguous CAS requires
reconciliation, but it does not retain the caller or execute its handler. Any
deliberate warming after cancellation needs a separate bounded background
budget.

The resident-cap path also needs isolation from ordinary route resolution.
A capacity waiter must not consume every permit needed to discover that an
unrelated cell already has a remote owner. A request deadline or a bounded
admission deadline must cover the pre-effect activation queue, and overload
must return a prompt failure instead of retaining minutes of work.

Add counters for activation queue depth and age, cancellation by phase,
orphaned completion, and capacity replacement. `capacity_lookup_us` is
currently emitted but never populated because `ReadCapacityPeers` completes
without an effect timing record. Repair that measurement before the next
fleet experiment.

Do not validate a fix by increasing `CELLD_ACTIVATIONS`. More concurrent cold
I/O can recreate the object-store storm and hide the cancellation defect. Use
a balanced cold start, a controlled cap, and a client deadline shorter than a
blocked activation. Then verify that queue depth falls when callers leave.
