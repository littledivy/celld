# Stage 0 results (measured)

Host: `lightrail-crane.exe.xyz` — 2 vCPU, 8 GB RAM, 25 GB disk, Ubuntu 24.04,
kernel 6.12.93. Store: MinIO `RELEASE.2025-09-07` behind `p0/proxy` (a counting
reverse proxy that attributes every S3 request by method and purpose).
litestream **0.5.15**. Dates 2026-07-22/23.

Predictions being tested are in
[`../../release/spec-sheet.md`](../../release/spec-sheet.md); gates in
`PLAN.md` (page retired).

---

## G0.1 — litestream idle bucket ops per DB per hour — **PASS, with configuration**

**Predicted: 0 / 0 / 0. Measured: 0 — but only after finding three separate
timers.** Stock defaults give 540/DB/hour; the fix is configuration, not a
rewrite.

### The three pollers

litestream runs **one goroutine per compaction level** (not per DB); each
iterates every open database on a timer. Three independent timers produce idle
bucket traffic:

| monitor                  | default  | config key                    | scope      |
| ------------------------ | -------- | ----------------------------- | ---------- |
| compaction levels L1..L3 | 30 s     | `levels[].interval`           | **global** |
| L0 retention             | **15 s** | `l0-retention-check-interval` | **global** |
| snapshot                 | 24 h     | `snapshot.interval`           | global     |

Both `levels` and `l0-retention-check-interval` are **global** keys. Placing
either under `dbs:` or under a replica is **silently ignored** — which is why
the first two tuning attempts appeared to do nothing. The residual 242/DB/hour
after tuning `levels` alone was precisely the 15 s L0 retention check.

### Progression

| configuration                          | per DB per hour |
| -------------------------------------- | --------------- |
| stock defaults                         | **540**         |
| `sync-interval: 60s` only              | 240             |
| global `levels: 4h/12h/24h` + sync 60s | 242             |
| **all three quieted (below)**          | **0**           |

### The working configuration

```yaml
l0-retention: 24h
l0-retention-check-interval: 24h
levels:
  - interval: 24h
snapshot:
  interval: 168h
dbs:
  - path: /var/lib/cells/<id>.db
    replica:
      url: s3://bucket/<id>?...
      sync-interval: 60s
```

**Measured: 10 databases, 82 s idle, zero bucket operations of any kind.**

### Replication and restore still work

- A single `INSERT` into one database produced **exactly 2 PUTs** (its LTX
  segments) within the 60 s sync interval, and nothing else — no polling, no
  amplification.
- `litestream restore` of that database returned the correct row count and
  latest value, and `PRAGMA integrity_check` returned `ok`.

So the quiet configuration is not achieved by breaking replication.

### The trade-off, and why it is mild

Long compaction intervals mean L0 LTX segments accumulate between compactions,
which lengthens restore. But **an idle cell accumulates nothing** — it is not
writing. The cost lands only on cells that are actively writing, in proportion
to how much they write, which is the correct shape.

The residual weakness is that litestream's compaction is **timer-based and
global**, not adaptive per database. Ideally compaction triggers on L0 file
count for the cells that need it, leaving everything else untouched. Owning the
LTX write path would give that — but it is now an **optimisation, not a
prerequisite**. The economics work with stock litestream plus this config.

### Consequence

`wiki/idle-economics.md` stands as written: **an idle cell costs bytes only.**
The requirement is that celld generate this configuration rather than accept
litestream's defaults — a one-line item for the installer, and a conformance
check worth asserting in CI (`idle bucket ops == 0`), because a future
litestream default could silently reintroduce a five-figure monthly bill.

## Bonus finding — MinIO supports full CAS (contradicts the wiki)

[`../../engine/ownership.md`](../../engine/ownership.md) lists MinIO
community as **out** — "exact-ETag only, wildcard rejected as intended."
Measured on `RELEASE.2025-09-07`, all four conditional-write cases behave
correctly:

| case                                   | expected | measured |
| -------------------------------------- | -------- | -------- |
| `PUT If-None-Match: *` on absent key   | 200      | **200**  |
| `PUT If-None-Match: *` on existing key | 412      | **412**  |
| `PUT If-Match: <current etag>`         | 200      | **200**  |
| `PUT If-Match: <stale etag>`           | 412      | **412**  |

MinIO is therefore usable for local development and for the CAS conformance
suite. (The upstream repo being archived remains a separate supply-chain concern
from capability.)

---

## G0.2 — litestream RSS per database — **FAIL**

**Predicted: 20 / 100 / 500 KB. Measured: ~1 MB.**

| N     | RSS/DB  | FDs/DB | idle ops/DB/hr (stock config) | startup |
| ----- | ------- | ------ | ----------------------------- | ------- |
| 100   | 1259 KB | 6.09   | 720                           | 41 s    |
| 1,000 | 1009 KB | 4.09   | 215                           | 31 s    |

The slope is ~1 MB per database — **2× the predicted maximum**. Consequences:

- **10,000 hibernated cells needs ~10 GB of RSS for litestream alone**, on a box
  the spec sheet assumes has 8 GB total. The 10k/node target is **memory-bound,
  not disk-bound** as [`../../release/spec-sheet.md`](../../release/spec-sheet.md) §2
  assumed. Realistic ceiling on 8 GB: **~6,000 hibernated cells**, before any
  isolate or page cache.
- Per-DB **idle ops fell** from 720 to 215 as N grew 10×, while _total_ ops rose
  — litestream's level monitors iterate all DBs serially, so polling becomes a
  queue at scale. With the quiet config this is moot, but it indicates the
  monitors do not scale cleanly.
- FDs/DB of 4-6 against a **4096 non-root hard limit** caps a non-root process
  at ~600-1,000 databases.

**Superseded below** — see "Does the per-database cost apply to _active_
databases only?". The ~1 MB is the cost of a _synced, registered_ database, not
of a cell sitting on disk, and the real problem turns out to be lifecycle churn
rather than static memory.

## G0.4 / G0.5 / G0.6 — isolate density and lifecycle — **ALL PASS**

Measured with **rusty_v8 130.0.7 directly — not deno_core**, deliberately: we
want the floor cost of a bare V8 isolate, not deno_core's extension overhead on
top of it. Each isolate runs a script that allocates and **touches** a 100 KB
buffer plus a few hundred small objects, so the heap is genuinely resident.

### G0.4 — dRSS/dN — **PASS, 24× better than predicted**

**Predicted: 3 / 30 / 100 MB. Measured: 1.24 MB.**

| N         | RSS         | KB/isolate | threads |
| --------- | ----------- | ---------- | ------- |
| 400       | 511 MB      | 1259       | 2       |
| 800       | 1008 MB     | 1251       | 2       |
| 1,200     | 1506 MB     | 1249       | 2       |
| 1,600     | 2003 MB     | 1247       | 2       |
| **2,000** | **2500 MB** | **1246**   | **2**   |

Marginal slope over the last 400: **1243 KB/isolate**. Perfectly linear — **no
pointer-cage wall below 2,000 isolates**, contradicting the predicted
~130/process ceiling.

### G0.5 — isolates per process — **PASS**

≥ 2,000 in one process on an 8 GB box (~4,900 would fit in 6 GB usable).
Predicted floor was 100.

### Thread count — prediction was wrong, in our favour

**Predicted 1 thread per resident isolate. Measured 2 threads total, constant
from N=1 to N=2,000.** Isolates do not each need a thread, so the "200 resident
cells means 200 threads" concern in
[`../../release/measurement-plan.md`](../../release/measurement-plan.md) §0 is void.

### G0.6 — leak check over 10,000 hibernate/wake cycles — **PASS**

50 resident isolates, 10,000 dispose-and-recreate cycles:

- RSS **flat at 104.1% of baseline** (threshold 110%), completely stable from
  cycle 4,000 onward — no leak.
- **1.28 ms per wake** (isolate + context + script). Predicted 2 / 5 / 20 ms —
  **better than the predicted minimum**, though this excludes SQLite open and
  LTX restore, which a real wake also pays.

### The rusty_v8 constraint that shapes the implementation

`v8::OwnedIsolate` is **entered on creation**, and its `Drop` asserts the
isolate is current — so holding N isolates and disposing an arbitrary one (i.e.
hibernating one cell out of many) **panics** with a naive `Vec<OwnedIsolate>`.

The fix is an explicit discipline: `unsafe { isolate.exit() }` after creation,
`enter()` around use and before disposal. With that, **arbitrary-order eviction
works** — verified by evicting 1,000 isolates from the middle of a 2,000-element
vector without panic.

This is implementation-critical for the hibernation model and is not obvious
from the API. Note also that eviction returned only ~600 KB of the ~1,250 KB per
isolate to the OS immediately; the remainder stays in the allocator.

### What this does and does not say

**Does**: the V8 substrate is not the density constraint. At 1.24 MB, runtime
overhead is ~100× smaller than the 128 MB Durable Objects bills per object
regardless of use.

**Does not**: this is a bare isolate with a trivial context. A real cell adds
the DO/agents API surface, a SQLite connection, and — dominating everything —
its own agent state. ry's 30 MB estimate is best read as _a cell holding ~29 MB
of application data_, which this measurement neither confirms nor refutes.

The useful reframe: **density is bounded by application state, which the
customer controls and which is proportional to the value they get, rather than
by runtime overhead, which is pure waste.** Revised sensitivity:

| per-cell app state    | total/cell | resident cells per 8 GB box |
| --------------------- | ---------- | --------------------------- |
| 100 KB                | 1.24 MB    | ~4,900                      |
| 1 MB                  | ~2.2 MB    | ~2,700                      |
| 30 MB (ry's estimate) | ~31 MB     | ~190                        |

## G0.7 — wrangler routes its whole deploy path to a custom endpoint — **PASS**

**Predicted: zero escaping requests. Measured: zero.** wrangler **4.113.0**.

The wrangler-legacy bug class ("`CF_API_BASE_URL` not implemented in file
upload") **does not reproduce** in modern wrangler.

### Method — and the first attempt at it was worthless

An `/etc/hosts` override of `api.cloudflare.com` **did not work**: the resolver
returned real AAAA records and bypassed the IPv4-only entry, so "no hits on the
trap" would have proved nothing. Replaced with an iptables rule logging and
rejecting _all_ non-loopback outbound 80/443, **verified by a canary**
(`curl
https://api.cloudflare.com` → logged, rejected) before trusting the
negative.

With `CLOUDFLARE_API_BASE_URL` / `CF_API_BASE_URL` pointed at a local stub, a
full `wrangler deploy` of a Durable Object Worker completed — _"Uploaded
cells-do-test", "Deployed cells-do-test triggers"_ — with **`leak_attempts=0`**.

### The complete API surface a shim must implement

Nine endpoints, of which **exactly one does real work**:

| method   | path (under `/client/v4/accounts/{id}`) | purpose                                                        |
| -------- | --------------------------------------- | -------------------------------------------------------------- |
| GET      | `/workers/services/{name}`              | existing service; needs `default_environment.script`           |
| GET      | `/workers/scripts`                      | list; wrangler calls `.find()` — **must be an array**          |
| GET      | `/workers/scripts/{name}/secrets`       | **must be an array**                                           |
| GET      | `/workers/scripts/{name}/deployments`   | `{deployments: []}`                                            |
| GET      | `/workers/scripts/{name}/settings`      | bindings/migrations diff                                       |
| **PUT**  | **`/workers/scripts/{name}`**           | **the upload — multipart, 1373 bytes for a trivial DO Worker** |
| GET      | `/workers/subdomain`                    | `{subdomain}`                                                  |
| GET/POST | `/workers/scripts/{name}/subdomain`     | enable/disable                                                 |

Every response is the standard envelope
`{success, errors: [], messages: [], result}`. Three shapes must be arrays or
wrangler throws (`scripts.find is not a function`, `secrets is not iterable`).

⇒ **The wrangler-compatibility shim is small and bounded** — a day of work, not
a project. Full stub in [`p0g/cfstub.go`](../../../tests/p0/p0g/cfstub.go); it is already a
working implementation of the surface.

### Caveat

This covers `wrangler deploy` only. `wrangler dev`, `tail`, `secret put` and
`versions` were not exercised and may require more.

## Does the per-database cost apply to _active_ databases only?

ry asked this directly, and the answer changes the shape of the G0.2 problem.

**Yes — the cost is per _registered_ database, not per cell on disk.** And
litestream 0.5.15 has runtime `register` / `unregister` / `start` / `stop`
commands over a control socket, so a hibernating cell could in principle be
deregistered and a waking one re-registered. That is exactly the lifecycle we
need.

**Deregistration cleans up FDs but not memory** — and I mis-called this twice
before reading the source, so the corrected version is below.

| step                          | RSS        | FDs                      |
| ----------------------------- | ---------- | ------------------------ |
| baseline, 0 registered        | ~30,600 KB | 7                        |
| 50 registered                 | 41,068 KB  | 62                       |
| t+5 s after unregistering all | 40,924 KB  | 57                       |
| t+60 s                        | 40,924 KB  | 57                       |
| **t+100 s**                   | 40,924 KB  | **7 — back to baseline** |

**FDs are not leaked.** They are released by Go's `IdleConnTimeout: 90s`. My
earlier "~1 FD leaked per cycle, no plateau" reading came from sampling at 60 s,
_inside_ the timeout window. Under churn faster than 90 s, connections
accumulate to a bound set by (creation rate × 90 s) rather than growing forever
— though the 500-cycle churn test showed continued growth I could not fully
account for, and that discrepancy is unresolved.

**Memory is retained**: ~200 KB per database stays after unregister and does not
come back.

### Root cause, from the source (v0.5.15)

`s3/replica_client.go:365` — **every database builds its own `http.Client` and
its own `http.Transport`**, each with `MaxIdleConns: 100`:

```go
httpClient := &http.Client{Timeout: 24 * time.Hour}
httpClient.Transport = &http.Transport{
    MaxIdleConns:    100,
    IdleConnTimeout: 90 * time.Second,
    ...
}
```

And `ReplicaClient` has **no `Close()` method at all** (confirmed by grep across
every backend). `Store.UnregisterDB` → `DB.Close()` syncs, calls
`Replica.Stop(true)`, closes the SQLite handle and file — and never disposes the
replica client. Cleanup is therefore left to GC plus the 90 s idle timeout
rather than being deterministic.

### Is it a bug?

**A mild, real one, and small to fix upstream**: a per-database HTTP transport
is unnecessary — one shared transport across replica clients would do — and
`ReplicaClient` should expose `Close()` calling `CloseIdleConnections()`, called
from `DB.Close()`. That converts cleanup from "eventually" to "immediately".
Worth a PR; it is not a blocker.

### What it means for us — much milder than I first said

**Dynamic register/unregister is viable as the hibernation mechanism.** The
costs are bounded: up to ~90 s of held connections per hibernated cell, and ~200
KB of retained memory per database ever registered. Neither is fatal, and both
improve with the upstream fix.

Retracted: my "litestream assumes a static database set and cells are churny —
lifecycle mismatch" framing was **too strong**. The lifecycle is supported; it
is merely untidy. **Owning the LTX write path drops back to an optimisation**,
justified by control and by the restore-integrity risk
(`litestream-05.md` (page retired)) rather than by any
measurement taken here.

### Other configuration discovered while reading the source

- `IdleConnTimeout` (90 s) and `MaxIdleConns` (100) are **hard-coded per
  client**, not exposed in YAML — so connection behaviour cannot be tuned
  without a patch.
- The transport settings carry a comment referencing upstream issue #992 about
  idle CPU from aggressive keepalives, so this area has had attention before.
- Compaction levels are `[]CompactionLevelConfig{Interval}` — **global only**,
  confirming the G0.1 finding from the source side.

## Environment findings that affect the installer

| finding                            | value           | consequence                                                                                                                                                                  |
| ---------------------------------- | --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ulimit -n` soft / hard (non-root) | **1024 / 4096** | at the measured ~6.8 FDs/DB, a non-root process caps at **~600 databases**. 10k cells needs ~68k FDs ⇒ **root + `LimitNOFILE` in a systemd unit is mandatory**, not optional |
| `fs.inotify.max_user_watches`      | 64,173          | higher than the 8,192 default predicted; not the first wall                                                                                                                  |
| `fs.inotify.max_user_instances`    | 128             | worth watching if litestream takes one instance per DB                                                                                                                       |

These validate the "install trivially has concrete enemies" section of
`test-cluster.md` (page retired).

---

## Not yet measured

- RSS slope dRSS/dN for litestream (N=10 gives 6.5 MB/DB but is dominated by the
  Go runtime base — needs the N sweep to get the slope, per
  [`../../release/measurement-plan.md`](../../release/measurement-plan.md) §0)
- N = 100 / 1,000 / 10,000 scaling
- litestream at N=10,000 (RSS makes this memory-bound on an 8 GB box)
- `agents` package conformance (G3 — needs a runtime to test against)
- workerd arm of P0-B, for the runtime-choice decision

## Reproducing

```sh
# on the host
bash p0/p0a/run.sh <N> <idle_seconds>
```

Requires `p0/proxy` built and running in front of the S3 endpoint, and MinIO (or
any S3) behind it.


