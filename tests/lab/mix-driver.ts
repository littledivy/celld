// The standing workload: a paced, sharded mix of cell reads and durable
// writes, offered to the fleet around the clock. This is the baseline every
// episode chart is judged against, so it logs one summary line per ten
// seconds and otherwise stays out of the way — the fleet's telemetry is the
// instrument of record.
//
//   MIX_NODES        path to [{name, ip}, ...]; load goes to ip:8080
//   MIX_RATE         offered rps for this driver process (default 15000)
//   MIX_THREADS      worker shards (default: cpu count - 2)
//   MIX_CELLS        read space size (default 40000)
//   MIX_HOT_CELLS    hot write set size (default 50)
//   MIX_WRITE_RATE   durable writes per second (default 100) — bounded by
//                    the R2 segment budget, so raise it deliberately
//
// usage: deno run -A mix-driver.ts

const nodes: { name: string; ip: string }[] = JSON.parse(
  await Deno.readTextFile(Deno.env.get("MIX_NODES") ?? "/root/mix/nodes.json"),
);
const rate = Number(Deno.env.get("MIX_RATE") ?? 15_000);
const threads = Number(
  Deno.env.get("MIX_THREADS") ?? Math.max(2, navigator.hardwareConcurrency - 2),
);
const cells = Number(Deno.env.get("MIX_CELLS") ?? 40_000);
const hotCells = Number(Deno.env.get("MIX_HOT_CELLS") ?? 50);
const writeRate = Number(Deno.env.get("MIX_WRITE_RATE") ?? 100);
const targets = nodes.map((n) => `http://${n.ip}:8080`);

interface Summary {
  second: number;
  ok: number;
  failed: number;
  kinds: Record<string, number>;
}

const t0 = Date.now() + 250;
const merged = new Map<number, Summary>();
for (let shard = 0; shard < threads; shard++) {
  const worker = new Worker(new URL("./mix-worker.ts", import.meta.url), {
    type: "module",
  });
  worker.onmessage = (e: MessageEvent<Summary>) => {
    const w = e.data;
    let s = merged.get(w.second);
    if (!s) {
      s = { second: w.second, ok: 0, failed: 0, kinds: {} };
      merged.set(w.second, s);
    }
    s.ok += w.ok;
    s.failed += w.failed;
    for (const [k, v] of Object.entries(w.kinds)) {
      s.kinds[k] = (s.kinds[k] ?? 0) + v;
    }
  };
  worker.postMessage({
    shard,
    targets,
    cells,
    hotCells,
    rate: rate / threads,
    writeRate: writeRate / threads,
    timeoutMs: 1_000,
    rampSeconds: 120,
    t0,
  });
}

console.error(
  `mix-driver: ${rate} rps over ${threads} shards, ${cells} cells, ` +
    `${writeRate} writes/s on ${hotCells} hot cells, ${targets.length} targets`,
);

// One line per ten seconds: enough to prove the driver sane, cheap enough
// to run forever under journald.
setInterval(() => {
  const now = Math.floor((Date.now() - t0) / 1000);
  const window = [...merged.values()].filter(
    (s) => s.second >= now - 10 && s.second < now,
  );
  for (const [second] of merged) {
    if (second < now - 20) merged.delete(second);
  }
  if (!window.length) return;
  const ok = window.reduce((a, s) => a + s.ok, 0);
  const failed = window.reduce((a, s) => a + s.failed, 0);
  const kinds: Record<string, number> = {};
  for (const s of window) {
    for (const [k, v] of Object.entries(s.kinds)) kinds[k] = (kinds[k] ?? 0) + v;
  }
  console.error(
    `t=${now}s rps=${Math.round(ok / window.length)} ` +
      `failed=${failed}${failed ? ` (${JSON.stringify(kinds)})` : ""}`,
  );
}, 10_000);
