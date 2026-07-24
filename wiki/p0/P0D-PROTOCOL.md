# P0-D: the ownership protocol and real durability, measured

The single-writer guarantee and the durability guarantee are the two things a
storage engine's nameplate must state precisely. Neither had ever been built or
tested. Both now have numbers.

Host and setup as [`RESULTS.md`](RESULTS.md). MinIO on loopback, 2 vCPU.

---

## 1. Ownership: exactly-one-writer under concurrency — **holds**

Implemented the design's protocol directly
([`p0d/src/main.rs`](../../runtime-tests/p0/p0d/src/main.rs)): `own.json` holding
`{node, epoch, lease_expires_ms}`; create via `If-None-Match: *`; take over an
expired lease via `If-Match: <etag>` with `epoch+1`. Then attacked it with N
concurrent acquirers on an already-expired lease, so **every racer contends on
every round**.

| racers | rounds | attempts | acquisitions | lost (412) | errors | I1 one winner/epoch | I2 epochs monotonic |
| ------ | ------ | -------- | ------------ | ---------- | ------ | ------------------- | ------------------- |
| 50     | 20     | 1,000    | 40           | 960        | 0      | **true**            | **true**            |
| 200    | 10     | 2,000    | 16           | 1,984      | 0      | **true**            | **true**            |
| 500    | 5      | 2,500    | 15           | 2,485      | 0      | **true**            | **true**            |

**5,500 contended attempts, zero invariant violations, zero errors.** Note that
acquisitions _fall_ as concurrency rises — at 500-way, 2,485 of 2,500 attempts
correctly lose with a 412. That is the protocol working: contention converts
into rejection, not into two owners.

### Latency and throughput of the coordination path

| metric                   | value             | conditions                                 |
| ------------------------ | ----------------- | ------------------------------------------ |
| acquire latency p50      | **6.0 ms**        | one GET + one conditional PUT, local MinIO |
| p90 / p99                | **7.4 / 14.8 ms** |                                            |
| max                      | **140 ms**        |                                            |
| contended CAS throughput | **~700/s**        | 2 vCPU against local MinIO                 |

⇒ ~3 ms per object-store op locally. Against real S3 at ~25 ms/op
([[object-storage-cas]]), an acquire is **~50 ms**, which is the dominant term
in cool activation — and it is paid once per acquisition, never per request.

---

## 2. Durability: RPO under hard kill — **0 seconds at realistic rates**

`SIGKILL` on the replicating process, with no graceful shutdown and no final
sync. Writers commit monotonic sequence numbers; the restored database is
checked for the highest surviving sequence.

| workload                | sustained rate   | db size | rows lost | **RPO** |
| ----------------------- | ---------------- | ------- | --------- | ------- |
| one row per txn         | ~49 rows/s       | small   | **0**     | **0 s** |
| batched, sustained 40 s | 460 rows/s       | 8 MB    | **0**     | **0 s** |
| batched, sustained 40 s | 500 rows/s       | 8.9 MB  | **0**     | **0 s** |
| batched, sustained 40 s | **1,387 rows/s** | 24.7 MB | **0**     | **0 s** |

Also tested at sync intervals of 1 s, 2 s and 10 s with per-row commits: **zero
loss at all three**. `sync-interval` is a polling ceiling, not a batching window
— litestream drains the WAL continuously and keeps up.

**This is materially better than [[spec-sheet]] §4 predicted** (RPO 0 / — / 10
s). At sustained rates up to ~1,400 rows/s (~390 KB/s of row data) on this box,
a hard kill loses **nothing**.

### Where it does lose data

A burst that completes _faster than the first sync_ is lost entirely: 200,000
rows written in 0.9 s, then killed immediately, restored to zero. That is not
replication falling behind — it is replication never having started. The honest
formulation:

> **RPO ≈ the age of the oldest unreplicated WAL byte**, which is ~0 while the
> write rate is below drain rate, and equals the burst duration for a burst
> shorter than one sync cycle.

**A nameplate must not say "RPO 0".** It must say: _0 at sustained rates below
the drain rate; up to one sync interval for a burst that outruns it._

### Attempting to bracket the drain ceiling — harness-limited

Pushed with 4 KB rows to find where RPO stops being zero:

| target  | **achieved**   | db grown | rows lost | RPO |
| ------- | -------------- | -------- | --------- | --- |
| 2 MB/s  | 126 KB/s       | 4.3 MB   | **0**     | 0   |
| 8 MB/s  | 266 KB/s       | 9.0 MB   | **0**     | 0   |
| 32 MB/s | **1,066 KB/s** | 36 MB    | **0**     | 0   |

**The ceiling was not reached — the writer was.** A shell `sqlite3` per tick
tops out around 1 MB/s, well below whatever litestream can drain. So the
defensible claim is a _floor on the ceiling_:

> **RPO = 0 for sustained writes up to at least ~1 MB/s per cell.** Above that,
> unmeasured.

For context, that is far beyond any realistic agent workload — agent state is
kilobytes per turn — so **RPO is 0 for the target workload**, with the caveat
stated rather than hidden. Closing the real ceiling needs an in-process Rust
writer, which is Stage 1 work, not Stage 0.

---

## 3. Restore time — the other half of the failover number

| rows    | db size | LTX objects | restore | integrity |
| ------- | ------- | ----------- | ------- | --------- |
| 1,000   | 8 KB    | 7           | 0.11 s  | ok        |
| 10,000  | 8 KB    | 6           | 2.43 s  | ok        |
| 100,000 | 13.8 MB | 10          | 0.30 s  | ok        |
| 500,000 | 62 MB   | 11          | 1.35 s  | ok        |

**Restore tracks LTX chain shape, not database size** — 62 MB restored in 1.35 s
while a 8 KB database took 2.43 s. The outlier is chain depth and compaction
state, not bytes. This is good for the failover claim (large cells are not slow
to recover) and bad for predictability (a deep uncompacted chain is slow
regardless of size).

⇒ **Failover = lease TTL + restore ≈ 30 s + 0.1–2.5 s.** The TTL dominates
completely, which means the published failover number is a _policy choice_, not
a physical limit. Worth stating that way.

---

---

## 4. The self-fence — built and measured

[`P0C-FENCING.md`](P0C-FENCING.md) Finding 4 showed a fenced node gets **no
error signal**: its writes succeed into a dead prefix forever. So it must stop
itself. Implemented in [`p0d/src/main.rs`](../../runtime-tests/p0/p0d/src/main.rs) (`selffence`): hold
ownership, renew on a timer, run a workload standing in for
serving/alarms/outbound calls, and **halt when too long has passed since the
last _successful_ renewal**.

### Result — bucket unreachable at t=10 s, TTL 5 s, renew 1 s

| event                  | t          | detail                                        |
| ---------------------- | ---------- | --------------------------------------------- |
| acquired               | 0 s        | epoch 1                                       |
| bucket partitioned     | 10 s       |                                               |
| renewal starts failing | 12.1 s     | ~2 s to notice (connect timeout + tick)       |
| **SELF_FENCED**        | **14.7 s** | 5,647 ms since last renewal, workload stopped |

**Fence latency after partition: 4.7 s.** Overshoot past the TTL: **647 ms**,
bounded by the renewal interval — the fence is only evaluated on the tick.

⇒ **Check the fence more often than you renew**, or the overshoot _is_ the
renewal interval. Cheap to fix and easy to miss.

### The clock question — NTP is not what makes this safe

The fence uses the **monotonic** clock (`Instant`), never wall clock. Elapsed
time since a local event needs no agreement with any other machine, so NTP
accuracy is irrelevant to it.

Demonstrated by stepping the system clock **backward 5 minutes** mid-partition:

|                               |                                                            |
| ----------------------------- | ---------------------------------------------------------- |
| wall clock stepped back       | 300 s, at t=12 s                                           |
| **SELF_FENCED**               | **t=16.1 s**, 7,002 ms since last renewal                  |
| a wall-clock fence would have | computed `now < lease_expires` forever and **never fired** |

**This is the whole answer to "doesn't NTP handle it?"** NTP keeps clocks close
_when it is working_; it also fails silently, and VMs step clocks on live
migration, suspend/resume and steal time. A node with a broken clock does not
know it is broken. Spanner needed GPS and atomic clocks precisely because NTP is
not sufficient for correctness.

The design rule that follows:

> **Monotonic clock for the self-fence (a local decision). Wall clock only for
> the expiry stamp written into the shared object (where being wrong costs a
> wasted takeover attempt, not a second writer).**

With that split, clock skew cannot cause two writers. It can only cause a node
to attempt takeover early — which the CAS then rejects.

---

## What still has no error bar

- Drain-rate ceiling: not bracketed from above. The rate at which replication
  starts falling behind is the durability cliff and is unmeasured.
- Concurrent takeover _with real LTX writes in flight_ — §1 tested the metadata
  protocol alone, not the epoch rotation happening underneath it.
- Crash **during** epoch rotation.
- Restore spanning an epoch boundary.
- ~~Clock skew between nodes~~ — **RESOLVED above**: the fence is monotonic and
  survived a 300 s backward wall-clock step. Remaining skew exposure is confined
  to the takeover _decision_, where the cost is a rejected CAS.

## Reproducing

```sh
cd p0/p0d && cargo run --release -- race 500 5
cd p0/p0d && cargo run --release -- casrate 1500
bash p0/p0c/rpo-sustained.sh 500 40 2s
bash p0/p0c/restore-curve.sh
```


