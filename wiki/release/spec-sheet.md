# celld spec sheet

**Updated 2026-08-04.** This is the compact predicted-versus-measured ledger.
Conditions travel with every value; a result from local MinIO, a warm resident
cell, or a ten-node Vultr fleet is not silently generalized to another path.
Exact run history is in the git log and, through 2026-08-06, in the retired
log (`git show 1100d816:wiki/history/log.md`); the current lab envelope is in
[`release-lab.md`](release-lab.md).

Status labels:

- **MEASURED** — observed under the stated conditions;
- **DERIVED** — arithmetic from measured inputs;
- **PREDICTED** — not yet validated in the named environment; and
- **LIMIT** — product or safety boundary rather than expected performance.

## System boundary

| property | value | status |
| --- | --- | --- |
| runtime authority | S3-compatible bucket for deployment, node sessions, ownership, fencing, and LTX | implemented |
| serving control plane | none required | implemented and lab-proven |
| writer model | one authoritative writer per cell fencing epoch | measured in contention, DST, and process faults |
| replication | in-process `celld-ltx`, one SQLite database per cell; no external replicator exists | implemented; external Litestream backend removed 2026-08-04 ([`retire-fake-litestream.md`](../designs/retire-fake-litestream.md)) |
| peer transport | authenticated private HTTP; no built-in TLS | LIMIT |
| topology | single-region private network for v0.0.1 | LIMIT; multi-region remains predicted |
| compatibility | supported Wrangler/Workers/DO subset, not full Cloudflare platform | LIMIT |

## Density and capacity

| parameter | current value | status and conditions |
| --- | ---: | --- |
| public planning density | 1,000 resident cells / 8 GB node | conservative model; tested at ten-node scale |
| fleet residency | 10,000 cells / ten 4-vCPU, 8-GB nodes | MEASURED, exact workload ledgers |
| concurrent WebSockets | 20,000 held across the same ten-node fleet | MEASURED |
| trivial resident marginal | about 3.7 MB/cell including celld + the Litestream child at the earlier density measurement | MEASURED under the retired external Litestream replicator; needs re-measurement against `celld-ltx`; application heap is additional |
| celld isolate share | about 1.19 MB/cell in the earlier decomposition | MEASURED |
| evicted database overhead | roughly 1 MB/registered DB in the retired external Litestream model | MEASURED under that replicator; needs re-measurement against `celld-ltx`; reason evicted density is not “free” |
| availability reserve | hard ceiling must exceed normal occupancy | MEASURED; N-2 green at 1,563/1,250 high/low with 1,000 normal residents/node |

Historical note: a 750-cell synchronized-upload OOM (MEASURED) drove a default
child `GOMEMLIMIT=512MiB` on the external Litestream replicator. That child was
removed 2026-08-04, so the row is retired; `celld-ltx` replication memory has
no equivalent measured bound yet.

The 1,000-cell public denominator is not a maximum. It is the largest simple
planning point with measured fleet behavior and room for application heap,
activation bursts, replication, file cache, and node loss. The lab's red
20,000-addressable/roughly-10,000-resident ring shows that a hard cap is also a
scheduler constraint, not just memory arithmetic.

## Request and workload performance

| path | result | status and conditions |
| --- | --- | --- |
| local resident DO request | p50 1.14 ms, p99 7.0 ms | MEASURED in fixed-host remeasurement; zero bucket ops |
| local warm Worker hello | p50 0.42 ms in earlier fixed-host run | MEASURED |
| distributed stateless no-op | 55.7k fleet RPS | MEASURED, ten loopback generators, concurrency 256/node |
| distributed CPU fixture | 40.3k fleet RPS | MEASURED knee near concurrency 64/node, 100k deterministic JS iterations |
| actor rings | about 1,267 ten-hop traversals/s; p99 6.04 s | MEASURED, 1,000 simultaneous rings / 10,000 cells |
| WebSocket attach | workload-dependent; phase timing required | LIMIT; cold activation/R2 dominates tails, so no context-free number is published |
| static assets | correctness/cutover green; throughput result still open | MEASURED semantics, performance TBD |

Warm local requests perform no bucket round trip. Cool/cold activation does,
and recent lab experience shows that R2 time-to-first-availability and tail
latency can dominate at concurrency even when byte throughput is high. Report
activation phases rather than folding them into “connection latency.”

## Availability and robustness

| event | result | status and conditions |
| --- | --- | --- |
| two of ten nodes halted | all 10,000 cells retained; p50/p95/p99/max availability restoration 4.9/10.9/11.2/11.2 s | MEASURED with 20% post-failure headroom and exact ledgers |
| same failure at zero reserve | 2,409 rooms unavailable at deadline; p99 121.9 s | MEASURED RED; hard-cap occupancy is not safe policy |
| bucket partition | self-fence at 4.80 s with 5-s TTL in earlier process test | MEASURED |
| hard-kill sustained writes | zero acknowledged writes lost: the output gate holds each write's response until it is replicated, so a mid-stream `SIGKILL` + wipe + cold-restore recovers every acked write (20/20 and an 8-cell/156-write run, 0 lost) | MEASURED; **RPO=0, default-on ([[rpo-zero]])**, matching Durable Objects. The gate's cost is per-write bucket-round-trip latency |
| restore curve | 0.06 s at 8 KB to 0.72 s at 62 MB | MEASURED with local object store; R2 adds network/object latency |
| rolling compatible deploy | static A→B cutover with no content/status mixing | MEASURED |
| incompatible class history | restore fails validation and markers remain/retry with backoff | known LIMIT; migration/quarantine unbuilt |
| more addressable than resident | 2,000 ten-cell rings over ~10k resident cap remains red | known LIMIT; scheduler/residency wait graph |

Public reports should describe the N-2 metric precisely: time until requests
for cells on halted nodes became available on live nodes under the stated
reserve policy.

## Alarm behavior

| workload | lateness p50 / p95 / p99 / max | result |
| --- | --- | --- |
| 1,000 resident cells, 3 generations | 0.260 / 0.472 / 0.494 / 0.500 s | exactly 3,000/3,000 |
| 1,000 inactive cells, 3 generations | 9.79 / 16.03 / 18.72 / 24.40 s | exactly 3,000/3,000 |

No early, missing, duplicate, pending, room, message, or ledger error was found
in the clean inactive run. The roughly 19-second p99 is the measured
restore/admission cost; resident scheduler precision follows the 500-ms poll.
Alarm durability, like all cell writes, is RPO=0: the output gate holds a
write's response until it is replicated, so an acknowledged write — alarm arm
included — is durable, matching Durable Objects. See [[rpo-zero]].

## Cost model

The paid lab quote for each Vultr `vc2-4c-8gb` node was $40/month. The ten-node
resident denominator was therefore $400/month, or **$0.04 compute per resident
cell-month at 10,000 cells**, before R2, storage, network, support, and CMCP.
The eleventh driver/spare brought maximum experiment exposure to $440/month but
is not part of the website denominator.

| cost | current treatment | status |
| --- | --- | --- |
| compute / resident cell-month | $0.04 at the tested 1,000 cells/node and recorded $40 plan | DERIVED |
| inactive cell | replication memory + disk + bucket bytes/wake work | shape measured under the retired external Litestream replicator; needs re-measurement against `celld-ltx` and fresh dollar reconciliation |
| warm request bucket cost | zero operations | MEASURED |
| node leases and waker | per-node/per-fleet, not per-cell idle loop | implemented; provider-dollar report pending |
| active LTX writes/compaction | workload and cadence dependent | must be counted by purpose in final report |
| CMCP rate | website hypothesis only | billing unbuilt; not a contract |

Do not publish a single “times cheaper” ratio without the workload's residency,
node plan, utilization, fault reserve, R2 operations, and compared Cloudflare
meters. Density changes the headline dramatically.

## Object storage

| property | state |
| --- | --- |
| conditional writes for ownership/fencing | required and implemented for supported S3-compatible providers |
| warm request operations | zero |
| idle per-cell operations | intended zero; verified after quieting the retired external Litestream replicator, must be re-asserted for `celld-ltx`; keep regression gate |
| activation | ownership CAS plus replica discovery/restore; phase count varies with state |
| dirty historical bucket | can contain hundreds of expired sessions/generations; valid robustness input, invalid clean performance baseline |
| R2 under concurrency | tail latency is a measured risk; bound admission/reconciliation fan-out |
| bucket/compute locality | MEASURED 2026-08-04: a WNAM bucket with ewr compute pays ~2x per durable PUT (165→320 ms) and cold GET (104→213 ms) vs a co-located client. Co-locate compute and bucket region |

The final release report must count GET/PUT/LIST/delete, bytes, retries, and
latency by purpose and reconcile them against provider observations. Durable-write
and cold-activation latency are only meaningful with the bucket/compute region
pair stated: the durable write is one R2 PUT (WAL capture ~1.3 ms), so its latency
*is* the PUT latency, which the region pairing can double.

## Open measurements

- fresh exact-release cost and R2 operation report for the complete 10k run;
- static-asset throughput and deployment-cache behavior;
- mostly-idle WebSocket maximum and limiting resource;
- 100,000 durable cells with a 10,000-resident hot set;
- cross-region bucket and proxy latency;
- deployment class migration/quarantine behavior; and
- `celld diagnose` scaling after hundreds of expired sessions.

The measurement method is in [`measurement-plan.md`](measurement-plan.md).
