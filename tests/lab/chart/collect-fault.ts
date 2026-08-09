// Kill nodes under load and record what the fleet does, second by second.
//
// The chart this feeds is a timeline, so the sampling has to be a timeline:
// one bucket per second holding served requests, failures, and which node
// answered. Summarising to a mean would erase the only thing worth showing —
// the width of each gap.
//
// The request is `GET /w/fault-N` against the rpo-writer fixture, which
// routes the first path segment to a cell by name. The earlier version
// passed the name as `?name=`, which no deployed fixture read: every request
// landed on one default cell owned by one node, and the run measured a dead
// ingress port, not ownership moving. The name lives in the path now, and a
// startup probe aborts the run unless the fixture answers the way the
// routing fixture does.
//
// usage: collect-fault.ts <nodes-json> [flags]
//   --kill n1@150      SIGKILL that node at that second (repeatable)
//   --duration 600     seconds of load
//   --concurrency 32   total closed-loop workers, split across nodes
//   --cells 5000       size of the cell-name space
// The nodes argument is the JSON text of [{name, ip, ssh}, ...]; load goes
// to ip:8080 and kills go over ssh, so run this somewhere that has both.

interface Node {
  name: string;
  ip: string;
  ssh: string;
}

const flags: Record<string, string> = {};
const kills: { victim: string; atSecond: number }[] = [];
const rest = [...Deno.args];
const nodesArg = rest.shift();
while (rest.length) {
  const flag = rest.shift()!;
  const value = rest.shift();
  if (!flag.startsWith("--") || value === undefined) {
    console.error(`bad flag: ${flag}`);
    Deno.exit(2);
  }
  if (flag === "--kill") {
    const m = /^(\S+)@(\d+)$/.exec(value);
    if (!m) {
      console.error(`--kill wants name@second, got ${value}`);
      Deno.exit(2);
    }
    kills.push({ victim: m[1], atSecond: Number(m[2]) });
  } else flags[flag.slice(2)] = value;
}
if (!nodesArg || kills.length === 0) {
  console.error(
    "usage: collect-fault.ts <nodes-json> --kill n1@150 [--kill n2@390 ...]" +
      " [--duration 600] [--concurrency 32] [--cells 5000]",
  );
  Deno.exit(2);
}
const nodes: Node[] = JSON.parse(nodesArg);
const durationMs = Number(flags.duration ?? 600) * 1000;
const concurrency = Number(flags.concurrency ?? 32);
const cells = Number(flags.cells ?? 5000);
for (const k of kills) {
  if (!nodes.some((n) => n.name === k.victim)) {
    console.error(`--kill victim ${k.victim} is not in the node list`);
    Deno.exit(2);
  }
}

const SSH = [
  "-o",
  "StrictHostKeyChecking=accept-new",
  "-o",
  "ConnectTimeout=10",
  "-o",
  "BatchMode=yes",
];
const ssh = async (host: string, cmd: string): Promise<string> => {
  const out = await new Deno.Command("ssh", {
    args: [...SSH, `root@${host}`, cmd],
  }).output();
  return new TextDecoder().decode(out.stdout).trim();
};

// The host block is measured, not transcribed, same as the scaling sweep:
// the chart's fleet row must describe the machine, and the machine can
// answer for itself.
const hostInfo = async (host: string) => ({
  cpu: await ssh(host, `lscpu | sed -n "s/^Model name: *//p"`),
  ghz: Number(
    await ssh(
      host,
      `awk -F: '/cpu MHz/ {printf "%.1f", $2/1000; exit}' /proc/cpuinfo`,
    ),
  ),
  cores: Number(await ssh(host, "nproc")),
  memGb: Number(await ssh(host, `free -g | awk 'NR==2{print $2+1}'`)),
});

const url = (node: Node, cell: number) => `http://${node.ip}:8080/w/fault-${cell}`;

// Refuse to measure the wrong fixture. The routing fixture answers a bare
// cell GET with the literal body "ok"; anything else means the name in the
// path is not reaching a cell, and every number after this would be about
// some other experiment.
{
  const r = await fetch(url(nodes[0], 0), {
    signal: AbortSignal.timeout(5_000),
  });
  const bodyText = await r.text();
  if (r.status !== 200 || bodyText !== "ok") {
    console.error(
      `fixture probe failed: GET /w/fault-0 -> ${r.status} ${
        JSON.stringify(bodyText.slice(0, 80))
      }; deploy the rpo-writer fixture first`,
    );
    Deno.exit(1);
  }
}

// Activate every cell before the clock starts, so the timeline measures the
// fault and not five thousand first activations.
{
  let next = 0;
  let failed = 0;
  const warm = async (w: number) => {
    while (true) {
      const i = next++;
      if (i >= cells) return;
      try {
        const r = await fetch(url(nodes[(w + i) % nodes.length], i), {
          signal: AbortSignal.timeout(5_000),
        });
        await r.body?.cancel();
        if (r.status !== 200) failed++;
      } catch {
        failed++;
      }
    }
  };
  await Promise.all(Array.from({ length: 64 }, (_, w) => warm(w)));
  console.error(`warmed ${cells} cells, ${failed} failures`);
}

interface Bucket {
  second: number;
  ok: number;
  failed: number;
  byNode: Record<string, number>;
  failedByNode: Record<string, number>;
}

const buckets = new Map<number, Bucket>();
const started = performance.now();
const bucket = (): Bucket => {
  const second = Math.floor((performance.now() - started) / 1000);
  let b = buckets.get(second);
  if (!b) {
    b = { second, ok: 0, failed: 0, byNode: {}, failedByNode: {} };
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
  // Each worker walks its own slice of the cell space, so one cell's
  // takeover never stalls every pool at the same instant.
  let i = (nodeIndex * 1000 + id * 97) % cells;
  while (performance.now() - started < durationMs) {
    const node = nodes[nodeIndex];
    i++;
    const b = bucket();
    try {
      const r = await fetch(
        url(node, i % cells),
        // Short: a dead node should cost one second of that pool, not five.
        { signal: AbortSignal.timeout(1_000) },
      );
      await r.body?.cancel();
      if (r.status === 200) {
        b.ok++;
        b.byNode[node.name] = (b.byNode[node.name] ?? 0) + 1;
      } else {
        b.failed++;
        b.failedByNode[node.name] = (b.failedByNode[node.name] ?? 0) + 1;
      }
    } catch {
      b.failed++;
      b.failedByNode[node.name] = (b.failedByNode[node.name] ?? 0) + 1;
    }
  }
};

const killer = async (victim: string, atSecond: number) => {
  await new Promise((r) => setTimeout(r, atSecond * 1000));
  const node = nodes.find((n) => n.name === victim)!;
  await new Deno.Command("ssh", {
    args: [...SSH, `root@${node.ssh}`, "pkill -9 -x celld"],
  }).output();
  // Recorded when the ssh command has finished, because that is the moment
  // the process is known to be dead.
  const at = Math.floor((performance.now() - started) / 1000);
  console.error(`SIGKILL ${victim} at t=${at}s`);
  return { victim, atSecond: at };
};

const host = await hostInfo(nodes[0].ssh);
const perNode = Math.max(1, Math.floor(concurrency / nodes.length));
const killers = kills.map((k) => killer(k.victim, k.atSecond));
await Promise.all([
  ...nodes.flatMap((_, n) => Array.from({ length: perNode }, (_, i) => worker(n, i))),
  ...killers,
]);

const rows = [...buckets.values()].sort((a, b) => a.second - b.second);
console.log(JSON.stringify({
  collected: new Date().toISOString(),
  host,
  cells,
  concurrency: perNode * nodes.length,
  timeoutMs: 1000,
  durationMs,
  kills: await Promise.all(killers),
  nodes: nodes.map((n) => n.name),
  buckets: rows,
}));
for (const r of rows) {
  console.error(
    `t=${String(r.second).padStart(3)}s ok=${String(r.ok).padStart(5)} ` +
      `failed=${String(r.failed).padStart(4)} nodes=${Object.keys(r.byNode).length}`,
  );
}
