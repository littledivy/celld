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
