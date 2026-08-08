# The isolate-scaling sweep is harness-bound, not celld-bound

**Do not publish `scaling.svg` from the 2026-08-08 data.** The curve it
draws is the load generator's, not celld's.

## What the sweep claimed

At a fixed 64 connections, throughput reached 2.2x at four isolates
and then flattened. Read naively that says celld stops scaling past
four isolates on a sixteen-core node.

## Why that reading is wrong

Three measurements, none of which support it:

- **The pool really does grow.** With
  `CELLD_MAX_STATELESS_ISOLATES=12`, twelve `isolate started` lines
  appear. The plateau is not the pool refusing to grow.
- **celld is nowhere near CPU-bound.** During load the node sits at
  roughly 20% user and 3% system — about 3.8 of 16 cores, 75% idle —
  and that does not change with the isolate count.
- **The generator is a limit.** One `drive-remote.ts` process peaks
  near 20k rps. Four in parallel reach 26.5k against the same server,
  so a single process was capping the earlier sweeps.

Raising concurrency does not fix it. At c=512 throughput is *lower*
than at c=64 (16.9k against 20.6k) and the plateau arrives at two
isolates, which is the signature of queueing in the driver rather than
saturation in the server.

Even at 26.5k rps with four drivers the node is 71% idle, so the
remaining bound is still outside celld — the generator, the public
network path between the two instances, or both.

## What a valid sweep needs

1. A generator that is not one single-threaded Deno process: several
   processes, or a native tool such as `oha` or `wrk`.
2. Enough offered load that the server, not the client, is the
   constraint. The check is server CPU: if the node is idle, the
   number is the harness's.
3. A private network path, so the measurement is not bounded by the
   public interface.
4. **Server CPU utilisation recorded alongside every point.** Had the
   original sweep captured it, this would have been obvious
   immediately rather than presented as a celld result.

Until then there is no isolate-scaling claim to make. `knee.svg` is
unaffected: it measures a request-level cost ratio between two series
collected through the same harness, so a shared client bound cancels.

## Re-measured with wrk over a private network (2026-08-08)

The Deno driver was replaced with `wrk -t16` and the public path with a
Vultr VPC (`10.42.0.3`), after ry pointed out both. The curve changes
substantially, so the earlier "2.2x at four isolates" figure was mostly
harness:

| isolates | 1 | 2 | 4 | 8 | 12 | 16 |
|---|---|---|---|---|---|---|
| rps | 9,523 | 19,235 | 36,861 | 34,573 | 37,007 | 35,332 |
| vs 1 | 1.00x | 2.02x | **3.87x** | 3.63x | 3.89x | 3.71x |
| server busy | 9% | 18% | 34% | 34% | 38% | 36% |

Scaling is now near-linear to four isolates — 3.87x, against 2.2x
before — and then flat. Each step of the harness moved the number:
Deno one process 20k rps, Deno four processes 26.5k, wrk over the
public path 30k, wrk over the VPC 37k.

**The plateau is still not explained, and no claim should be made about
it.** At every point past four isolates the server sits near 35% busy
and the generator near 4%, so neither machine is the limit.

Ruled out by measurement:

- **Pool growth.** Twelve and sixteen isolates really start.
- **Generator capacity.** wrk uses 4% of the generator; four parallel
  Deno drivers earlier reached only 26.5k, wrk alone reaches 37k.
- **Offered load.** Throughput is flat from c=64 to c=1024 on the
  public path and falls at the top, which is queueing, not starvation.
- **The public network.** The VPC added roughly 20%, so it was a real
  cost but not the ceiling.
- **Thread migration under `Locker`.** The `SharedIsolate` docs warn
  that lock cost scales with how often the entering thread changes, so
  `CELLD_WORKERS`/`CELLD_TOKIO_THREADS` were swept 4, 8, 16, 32 at
  sixteen isolates: 37.9k, 37.2k, 36.7k, 40.6k. Migration is not the
  dominant cost.

What remains is a roughly 6 ms per-request latency that persists while
the machine is 60% idle. That is where the next investigation goes:
find what the request waits on when no core is busy.
