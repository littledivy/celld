# Fleet cold-activation overload spiral

**Status: cancellation and warm-reload corrections validated on the fleet; an
unplanned self-fence still creates a long cold-recovery tail; observed
2026-08-09 through 2026-08-11.** A process restart under load can leave
cold-route work alive after every caller has disconnected. A resident ceiling
then turns that work into a long activation queue and eviction churn.
Object-store latency can trigger the overload, and a single node-lease failure
reproduced its availability tail on 2026-08-11.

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

## One R2 500 reproduced the cold tail after 75 clean minutes

The 2026-08-11 candidate isolated the node-lease actor from request work and
made planned reloads resume certified local replicas. A serial rollout resumed
14,131 cells across its last seven nodes, restored no remote replica, and
completed 1.65 million logical requests with no terminal failure. A client gate
waited for three clean ten-second windows after each process gap, so retry waves
could not overlap.

The complete fleet then ran at 3,000 logical requests per second with 20
durable writes per second. It completed approximately 13.56 million requests
over 74 clean minutes. No raw attempt failed, the restore count reached zero,
and all 18 processes kept renewing their leases.

At 12:12:29Z, n16 started a normal node-lease renewal with approximately 6.67
seconds of proven authority. R2 returned HTTP 500 after 4.071 seconds. The
conditional write was therefore ambiguous. It left 2.581 seconds on the prior
lease. The decision core started its required read-back, but the read did not
complete before that proven authority expired. The monotonic watchdog fenced
the process at 12:12:35.859Z with exit code 3. The other 17 nodes did not fence
or restart.

This fence was correct. The candidate lease's additional 5.914 seconds were
not authority because the failed PUT could not prove that the candidate record
landed. Continuing to serve would have violated the node-lease exclusion rule
and the RPO=0 contract.

The availability result was still poor. Systemd restarted n16 in approximately
three seconds, but the unplanned exit had no clean-reload certificate. The new
process resumed zero local cells and restored 2,054 replicas from the bucket.
The node then held 4,566 `db.sqlite` files: the prior 2,512-cell population and
the new reconstructed population. Six minutes after the fence, the drivers had
recorded 807 terminal logical timeouts and 1,728 failed attempts. The terminal
tail remained active after 11 minutes even though the fleet again reported all
18 authoritative peers, no pressure, and no shedding.

Recovery then caused two more fences. At 12:29:17Z, n3 completed a renewal in
154 ms with 9.845 seconds on its new lease. It did not start another recorded
renewal, and its watchdog fenced it 9.877 seconds later. At 12:40:00Z, n17
started a renewal after the n3 recovery wave. R2 closed the TLS connection
without a close notification after 5.018 seconds. The ambiguous attempt left
1.632 seconds of prior authority, and n17 fenced at 12:40:07Z. The n3 fence has
no corresponding storage attempt, so the dedicated actor still has an
unexplained scheduling gap under recovery load. The n17 fence is a second
correct response to a genuine ambiguous store operation.

At 12:55:35Z, n11 then started another renewal. R2 returned HTTP 503 after
4.137 seconds. The attempt left 2.514 seconds of prior authority, and n11
fenced at 12:55:42Z. Its restart moved another five write-hot cells to peers,
where two new serial restores selected 8,064- and 8,460-transaction chains.
This was the fourth fence in the recovery and the third with a recorded
ambiguous R2 operation. It extended the same fixed-cell timeout tail.

The n17 fence exposed a different recovery bound. Eight write-hot cells shared
n17 as their previous owner. Each restore selected an L0 chain with 5,394 to
8,138 transactions. The restore code downloaded every LTX object serially.
One 5,394-file cell took 654 seconds from `sealed restore source` to
`restored remote replica`; two 7,601- and 8,118-file cells took 962 and 1,002
seconds. Requests for those cells timed out while the ownership records already
named the new nodes. The drivers therefore recorded terminal write failures
for a small fixed cell set while reads and writes to other cells stayed healthy.

The correction downloads independent LTX objects concurrently and preserves
their plan order for the merge. A semaphore shared by every activation limits
the complete node to 64 object reads, so the change does not multiply the bound
by the 96-cell activation budget. The public sequential restore entry point and
the LTX object format do not change. A black-box two-node takeover test delays
each replica GET and requires overlapping reads from multiple acknowledged LTX
files.

The scheduler correction therefore fixed the earlier local-starvation fence,
but it did not make a genuine storage ambiguity cheap. The next correction
must preserve the fence and address two separate liveness boundaries:

1. Give the node-lease write and its read-back a budget derived from the
   remaining proven lease time. The isolated lease client must not inherit a
   generic retry budget longer than the lease it protects.
2. Make a safe process fence recover warm local state without trusting stale
   paths. A directory can contain multiple dead epochs, so scanning
   `db.sqlite` paths alone does not prove which replicas were resident or still
   owned when the process stopped.

The current model already reconciles an ambiguous node-lease write by reading
the exact generation. The missing evidence is adapter timing: the runtime logs
the conditional write but not the start, outcome, or remaining-authority budget
of the read-back. Add that telemetry and a black-box delayed-PUT plus delayed-GET
test before changing the retry policy. Do not weaken the monotonic fence to
make this experiment green.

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
