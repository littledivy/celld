/// <reference lib="deno.worker" />
// One shard of the standing workload mix. Paced open loop, runs until
// killed. Reads spread uniformly over the cell space; durable writes
// concentrate on a small hot set so acknowledged writes are continuous but
// the R2 segment-upload rate stays inside its budget. Per-second summaries
// post to the orchestrator; the fleet's own telemetry is the instrument of
// record, so the driver keeps only enough accounting to prove itself sane.

interface Start {
  shard: number;
  targets: string[];
  cells: number;
  hotCells: number;
  rate: number;
  writeRate: number;
  timeoutMs: number;
  rampSeconds: number;
  t0: number;
}

interface Summary {
  second: number;
  ok: number;
  failed: number;
  kinds: Record<string, number>;
}

let cfg: Start;
const summaries = new Map<number, Summary>();

const summary = (): Summary => {
  const second = Math.floor((Date.now() - cfg.t0) / 1000);
  let s = summaries.get(second);
  if (!s) {
    s = { second, ok: 0, failed: 0, kinds: {} };
    summaries.set(second, s);
    for (const [past, done] of summaries) {
      if (past < second) {
        self.postMessage(done);
        summaries.delete(past);
      }
    }
  }
  return s;
};

const fail = (kind: string) => {
  const s = summary();
  s.failed++;
  s.kinds[kind] = (s.kinds[kind] ?? 0) + 1;
};

let writeSeq = 0;
const request = async () => {
  const target = cfg.targets[Math.floor(Math.random() * cfg.targets.length)];
  const write = Math.random() < cfg.writeRate / cfg.rate;
  const url = write
    ? `${target}/w/hot-${Math.floor(Math.random() * cfg.hotCells)}` +
      `/write?seq=${cfg.shard}_${writeSeq++}`
    : `${target}/w/mix-${Math.floor(Math.random() * cfg.cells)}`;
  try {
    const r = await fetch(url, { signal: AbortSignal.timeout(cfg.timeoutMs) });
    await r.body?.cancel();
    if (r.status === 200) summary().ok++;
    else fail(`http_${r.status}`);
  } catch (e) {
    fail(
      e instanceof DOMException && e.name === "TimeoutError" ? "timeout" : "connect",
    );
  }
};

self.onmessage = async (e: MessageEvent<Start>) => {
  cfg = e.data;
  const cap = Math.max(64, Math.ceil(cfg.rate * 2 * (cfg.timeoutMs / 1000)));
  const inflight = new Set<Promise<void>>();
  let k = 0;
  // The ramp keeps a driver restart from detonating tens of thousands of
  // cold activations in the same second.
  const interval = () => {
    const up = Math.min(1, (Date.now() - cfg.t0) / (cfg.rampSeconds * 1000));
    return 1000 / (cfg.rate * Math.max(0.1, up));
  };
  // The schedule accumulates interval by interval, so a shrinking interval
  // speeds the pace up rather than triggering a catch-up burst.
  let next = cfg.t0;
  while (true) {
    next += interval();
    const wait = next - Date.now();
    if (wait > 1) await new Promise((r) => setTimeout(r, wait));
    else if (k % 64 === 0) await new Promise((r) => setTimeout(r));
    k++;
    if (inflight.size >= cap) {
      fail("overrun");
      continue;
    }
    const p: Promise<void> = request().finally(() => inflight.delete(p));
    inflight.add(p);
  }
};
