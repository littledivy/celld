/// <reference lib="deno.worker" />
// One load shard of the fault collector. The orchestrator spawns N of these
// so the timeline can be driven far past the ~20k rps where a single Deno
// event loop becomes the instrument being measured. Each shard owns a
// disjoint slice of the cell space and accounts its own per-second buckets;
// complete seconds are flushed to the orchestrator every few seconds, so a
// dying shard costs a tail, not the run.
//
// Two load modes, chosen by `rate`:
//  - null: closed loop, `conns` concurrent workers. Direct mode keeps one
//    pool per node; behind a load balancer the pools collapse to one.
//  - a number: paced open loop at that many rps, wall-clock scheduled. If
//    in-flight reaches its cap the tick is recorded as a failure — demand
//    the fleet could not absorb inside the timeout budget must not vanish
//    from the chart.

interface Start {
  shard: number;
  threads: number;
  urls: string[];
  nodeNames: (string | null)[];
  cells: number;
  cellFrom: number;
  cellTo: number;
  conns: number;
  rate: number | null;
  timeoutMs: number;
  durationMs: number;
  t0: number;
}

interface WireBucket {
  second: number;
  ok: number;
  failed: number;
  byNode: Record<string, number>;
  failedByNode: Record<string, number>;
  failedKinds: Record<string, number>;
  failedCells: string[];
}

interface Local {
  second: number;
  ok: number;
  failed: number;
  byNode: Record<string, number>;
  failedByNode: Record<string, number>;
  failedKinds: Record<string, number>;
  failedCells: Set<string>;
}

const buckets = new Map<number, Local>();
let cfg: Start;

const bucket = (): Local => {
  const second = Math.floor((Date.now() - cfg.t0) / 1000);
  let b = buckets.get(second);
  if (!b) {
    b = {
      second,
      ok: 0,
      failed: 0,
      byNode: {},
      failedByNode: {},
      failedKinds: {},
      failedCells: new Set(),
    };
    buckets.set(second, b);
  }
  return b;
};

const wire = (b: Local): WireBucket => ({
  second: b.second,
  ok: b.ok,
  failed: b.failed,
  byNode: b.byNode,
  failedByNode: b.failedByNode,
  failedKinds: b.failedKinds,
  failedCells: [...b.failedCells],
});

/** Flush every bucket older than the current second; `all` flushes the lot. */
const flush = (all = false) => {
  const current = Math.floor((Date.now() - cfg.t0) / 1000);
  const out: WireBucket[] = [];
  for (const [second, b] of buckets) {
    if (all || second < current) {
      out.push(wire(b));
      buckets.delete(second);
    }
  }
  if (out.length) self.postMessage({ type: "flush", buckets: out });
};

/** Failures keep their kind: a timeout, a refused dial, and a non-200 are
 * three different diagnoses, and lumping them costs the post-mortem. */
const fail = (
  b: Local,
  cell: number,
  nodeName: string | null,
  kind: string,
) => {
  b.failed++;
  b.failedKinds[kind] = (b.failedKinds[kind] ?? 0) + 1;
  if (nodeName) {
    b.failedByNode[nodeName] = (b.failedByNode[nodeName] ?? 0) + 1;
  }
  b.failedCells.add(`fault-${cell}`);
};

const request = async (target: number, cell: number) => {
  const nodeName = cfg.nodeNames[target];
  const b = bucket();
  try {
    const r = await fetch(`${cfg.urls[target]}/w/fault-${cell}`, {
      signal: AbortSignal.timeout(cfg.timeoutMs),
    });
    await r.body?.cancel();
    if (r.status === 200) {
      b.ok++;
      if (nodeName) b.byNode[nodeName] = (b.byNode[nodeName] ?? 0) + 1;
    } else fail(b, cell, nodeName, `http_${r.status}`);
  } catch (e) {
    fail(
      b,
      cell,
      nodeName,
      e instanceof DOMException && e.name === "TimeoutError" ? "timeout" : "connect",
    );
  }
};

/** Walk this shard's slice with a coprime stride, so addressing is spread
 * rather than sequential and two connections never march in step. */
const cellSequence = (offset: number): () => number => {
  const size = cfg.cellTo - cfg.cellFrom;
  let i = offset % size;
  return () => {
    i = (i + 97) % size;
    return cfg.cellFrom + i;
  };
};

const closedLoop = async () => {
  const pool = async (target: number, id: number) => {
    const next = cellSequence(target * 1000 + id * 31);
    while (Date.now() - cfg.t0 < cfg.durationMs) {
      await request(target, next());
    }
  };
  const perTarget = Math.max(1, Math.floor(cfg.conns / cfg.urls.length));
  await Promise.all(
    cfg.urls.flatMap((_, target) => Array.from({ length: perTarget }, (_, id) => pool(target, id))),
  );
};

const pacedLoop = async () => {
  const interval = 1000 / cfg.rate!;
  const cap = Math.max(64, Math.ceil(cfg.rate! * 2 * (cfg.timeoutMs / 1000)));
  const next = cellSequence(cfg.shard * 131);
  const inflight = new Set<Promise<void>>();
  let k = 0;
  while (true) {
    const target = cfg.t0 + k * interval;
    const wait = target - Date.now();
    if (wait > 1) await new Promise((r) => setTimeout(r, wait));
    // Sub-millisecond intervals cannot sleep, so yield the event loop
    // periodically or responses would never be processed.
    else if (k % 64 === 0) await new Promise((r) => setTimeout(r));
    if (Date.now() - cfg.t0 >= cfg.durationMs) break;
    k++;
    const cell = next();
    if (inflight.size >= cap) {
      fail(bucket(), cell, null, "overrun");
      continue;
    }
    const p: Promise<void> = request(0, cell).finally(() => inflight.delete(p));
    inflight.add(p);
  }
  await Promise.all(inflight);
};

self.onmessage = async (e: MessageEvent<Start>) => {
  cfg = e.data;
  const ticker = setInterval(() => flush(), 5_000);
  await (cfg.rate === null ? closedLoop() : pacedLoop());
  clearInterval(ticker);
  flush(true);
  self.postMessage({ type: "done", shard: cfg.shard });
  self.close();
};
