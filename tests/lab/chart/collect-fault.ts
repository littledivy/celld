// Kill a node under load and record what the fleet does, second by second.
//
// The chart this feeds is a timeline, so the sampling has to be a timeline:
// one bucket per second holding served requests, failures, and which node
// answered. Summarising to a mean would erase the only thing worth showing —
// the width of the gap.
const nodes: { name: string; ip: string; ssh: string }[] = JSON.parse(Deno.args[0]);
const victimIndex = Number(Deno.args[1] ?? 0);
const killAtMs = Number(Deno.args[2] ?? 30_000);
const durationMs = Number(Deno.args[3] ?? 90_000);
const concurrency = Number(Deno.args[4] ?? 32);

interface Bucket {
  second: number;
  ok: number;
  failed: number;
  byNode: Record<string, number>;
}

const buckets = new Map<number, Bucket>();
const started = performance.now();
const bucket = (): Bucket => {
  const second = Math.floor((performance.now() - started) / 1000);
  let b = buckets.get(second);
  if (!b) {
    b = { second, ok: 0, failed: 0, byNode: {} };
    buckets.set(second, b);
  }
  return b;
};

/**
 * One pool per node, not a shared pool rotating across them.
 *
 * A shared pool measures the driver, not the fleet: when a node dies every
 * worker that lands on it parks until the timeout, so within a second the
 * whole pool is stuck on the dead node and throughput reads as a total
 * outage. Per-node pools ask the question that matters — what happens to the
 * nodes that are still alive — and a real deployment has a load balancer
 * that stops dialling a node that is not answering.
 */
const worker = async (nodeIndex: number, id: number) => {
  // Each worker walks its own slice of the cell space. Sharing one sequence
  // made every pool ask for the same cell at the same moment, so a single
  // owner going away failed all of them together and read as a fleet-wide
  // outage rather than as the share of cells that owner held.
  let i = (nodeIndex * 1000 + id * 97) % 5000;
  while (performance.now() - started < durationMs) {
    const node = nodes[nodeIndex];
    i++;
    const b = bucket();
    try {
      const r = await fetch(
        `http://${node.ip}:8080/?name=fault-${i % 5000}`,
        // Short: a dead node should cost one second of that pool, not five.
        { signal: AbortSignal.timeout(1_000) },
      );
      await r.body?.cancel();
      if (r.status === 200) {
        b.ok++;
        b.byNode[node.name] = (b.byNode[node.name] ?? 0) + 1;
      } else b.failed++;
    } catch {
      b.failed++;
    }
  }
};

const victim = nodes[victimIndex];
const killer = (async () => {
  await new Promise((r) => setTimeout(r, killAtMs));
  const at = Math.floor((performance.now() - started) / 1000);
  const kill = new Deno.Command("ssh", {
    args: [
      "-o",
      "StrictHostKeyChecking=accept-new",
      "-o",
      "ConnectTimeout=10",
      `root@${victim.ssh}`,
      "pkill -9 -x celld",
    ],
  }).output();
  await kill;
  console.error(`SIGKILL ${victim.name} at t=${at}s`);
  return at;
})();

const perNode = Math.max(1, Math.floor(concurrency / nodes.length));
await Promise.all([
  ...nodes.flatMap((_, n) => Array.from({ length: perNode }, (_, i) => worker(n, i))),
  killer,
]);
const killedAt = await killer;

const rows = [...buckets.values()].sort((a, b) => a.second - b.second);
console.log(JSON.stringify({
  collected: new Date().toISOString(),
  victim: victim.name,
  killedAtSecond: killedAt,
  nodes: nodes.map((n) => n.name),
  buckets: rows,
}));
for (const r of rows) {
  console.error(
    `t=${String(r.second).padStart(3)}s ok=${String(r.ok).padStart(5)} ` +
      `failed=${String(r.failed).padStart(4)} nodes=${Object.keys(r.byNode).length}`,
  );
}
