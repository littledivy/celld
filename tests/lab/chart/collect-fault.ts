// Fault a fleet under load and record what clients see, second by second.
//
// The chart this feeds is a timeline, so the sampling has to be a timeline:
// one bucket per second holding served requests, failures, which node was
// dialled, and which nodes answered their health probe. Summarising to a
// mean would erase the only thing worth showing — the width of each gap.
//
// The request is `GET /w/fault-N` against the rpo-writer fixture, which
// routes the first path segment to a cell by name. The earlier version
// passed the name as `?name=`, which no deployed fixture read: every request
// landed on one default cell owned by one node, and the run measured a dead
// ingress port, not ownership moving. The name lives in the path now, and a
// startup probe aborts the run unless the fixture answers the way the
// routing fixture does.
//
// Two front doors. Without --lb, one connection pool per node, so a dead
// node costs its own pool and nothing else. With --lb, every request goes
// through the one health-checked address — the realistic deployment — and
// the per-node pools argument disappears because ejecting a dead backend is
// now the load balancer's job, which is the thing being demonstrated.
//
// Health is probed directly against every node once a second regardless of
// mode, so the chart can shade "this node was off from A to B" as a
// measurement rather than an assertion.
//
// usage: collect-fault.ts <nodes-json> [flags]
//   --kill n1@150      pkill -9 celld on that node at that second (repeatable)
//   --reboot n1@150    reboot -f that node at that second (repeatable)
//   --lb URL           drive all load through this address (e.g. haproxy on
//                      the spare; see lb-setup.sh) instead of per-node pools
//   --duration 600     seconds of load
//   --concurrency 32   total closed-loop workers
//   --cells 5000       size of the cell-name space
// The nodes argument is the JSON text of [{name, ip, ssh}, ...]; load goes
// to ip:8080 (or the --lb address), faults go over ssh, so run this
// somewhere that has both.

interface Node {
  name: string;
  ip: string;
  ssh: string;
}

interface Fault {
  victim: string;
  atSecond: number;
  kind: "pkill" | "reboot";
}

const flags: Record<string, string> = {};
const faults: Fault[] = [];
const rest = [...Deno.args];
const nodesArg = rest.shift();
while (rest.length) {
  const flag = rest.shift()!;
  const value = rest.shift();
  if (!flag.startsWith("--") || value === undefined) {
    console.error(`bad flag: ${flag}`);
    Deno.exit(2);
  }
  if (flag === "--kill" || flag === "--reboot") {
    const m = /^(\S+)@(\d+)$/.exec(value);
    if (!m) {
      console.error(`${flag} wants name@second, got ${value}`);
      Deno.exit(2);
    }
    faults.push({
      victim: m[1],
      atSecond: Number(m[2]),
      kind: flag === "--kill" ? "pkill" : "reboot",
    });
  } else flags[flag.slice(2)] = value;
}
if (!nodesArg || faults.length === 0) {
  console.error(
    "usage: collect-fault.ts <nodes-json> --kill n1@150 [--reboot n2@390]" +
      " [--lb http://addr:8080] [--duration 600] [--concurrency 32]" +
      " [--cells 5000]",
  );
  Deno.exit(2);
}
const nodes: Node[] = JSON.parse(nodesArg);
const lb = flags.lb ?? null;
const durationMs = Number(flags.duration ?? 600) * 1000;
const concurrency = Number(flags.concurrency ?? 32);
const cells = Number(flags.cells ?? 5000);
for (const f of faults) {
  if (!nodes.some((n) => n.name === f.victim)) {
    console.error(`fault victim ${f.victim} is not in the node list`);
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

const base = (nodeIndex: number) => lb ?? `http://${nodes[nodeIndex].ip}:8080`;
const url = (nodeIndex: number, cell: number) => `${base(nodeIndex)}/w/fault-${cell}`;

// Refuse to measure the wrong fixture. The routing fixture answers a bare
// cell GET with the literal body "ok"; anything else means the name in the
// path is not reaching a cell, and every number after this would be about
// some other experiment.
{
  const r = await fetch(url(0, 0), { signal: AbortSignal.timeout(5_000) });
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
        const r = await fetch(url((w + i) % nodes.length, i), {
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
  down: string[];
  /** Cells whose requests failed this second, excluding dials straight at a
   * faulted node's port: those say which node the driver picked, not which
   * cells the victim owned. */
  failedCells: string[];
}

const buckets = new Map<number, Bucket>();
const started = performance.now();
const now = () => performance.now() - started;
const bucket = (): Bucket => {
  const second = Math.floor(now() / 1000);
  let b = buckets.get(second);
  if (!b) {
    b = {
      second,
      ok: 0,
      failed: 0,
      byNode: {},
      failedByNode: {},
      down: [],
      failedCells: [],
    };
    buckets.set(second, b);
  }
  return b;
};

/** In direct mode each worker owns one node's pool; behind --lb the pool
 * distinction is the balancer's problem and byNode stays empty. */
const faultNames = new Set(faults.map((f) => f.victim));
const worker = async (nodeIndex: number, id: number) => {
  // Each worker walks its own slice of the cell space, so one cell's
  // takeover never stalls every pool at the same instant.
  let i = (nodeIndex * 1000 + id * 97) % cells;
  while (now() < durationMs) {
    const name = lb ? null : nodes[nodeIndex].name;
    i++;
    const cell = i % cells;
    const b = bucket();
    const fail = () => {
      b.failed++;
      if (name) b.failedByNode[name] = (b.failedByNode[name] ?? 0) + 1;
      const cell_ = `fault-${cell}`;
      if ((!name || !faultNames.has(name)) && !b.failedCells.includes(cell_)) {
        b.failedCells.push(cell_);
      }
    };
    try {
      const r = await fetch(
        url(nodeIndex, cell),
        // Short: a dead node should cost one second of that pool, not five.
        { signal: AbortSignal.timeout(1_000) },
      );
      await r.body?.cancel();
      if (r.status === 200) {
        b.ok++;
        if (name) b.byNode[name] = (b.byNode[name] ?? 0) + 1;
      } else fail();
    } catch {
      fail();
    }
  }
};

/** Ground truth for the off-bands: every node's /health, once a second,
 * straight past any load balancer. */
const prober = async (node: Node) => {
  while (now() < durationMs) {
    const tick = now();
    try {
      const r = await fetch(`http://${node.ip}:8080/health`, {
        signal: AbortSignal.timeout(900),
      });
      await r.body?.cancel();
      if (r.status !== 200) throw new Error();
    } catch {
      const b = bucket();
      if (!b.down.includes(node.name)) b.down.push(node.name);
    }
    await new Promise((r) => setTimeout(r, Math.max(0, 1000 - (now() - tick))));
  }
};

const faulter = async (f: Fault) => {
  await new Promise((r) => setTimeout(r, f.atSecond * 1000));
  const node = nodes.find((n) => n.name === f.victim)!;
  // A reboot drops the connection out from under ssh, so it is detached and
  // ssh returns at once; the health band is the precise record, not this
  // timestamp.
  const cmd = f.kind === "pkill"
    ? "pkill -9 -x celld"
    : `nohup sh -c 'sleep 0.2; reboot -f' >/dev/null 2>&1 &`;
  await new Deno.Command("ssh", {
    args: [...SSH, `root@${node.ssh}`, cmd],
  }).output();
  const at = Math.floor(now() / 1000);
  console.error(`${f.kind} ${f.victim} at t=${at}s`);
  return { ...f, atSecond: at };
};

const host = await hostInfo(nodes[0].ssh);
const perNode = Math.max(1, Math.floor(concurrency / nodes.length));
const workers = lb
  ? Array.from({ length: concurrency }, (_, i) => worker(i % nodes.length, i))
  : nodes.flatMap((_, n) => Array.from({ length: perNode }, (_, i) => worker(n, i)));
const faulters = faults.map((f) => faulter(f));
await Promise.all([...workers, ...nodes.map(prober), ...faulters]);

const rows = [...buckets.values()].sort((a, b) => a.second - b.second);
console.log(JSON.stringify({
  collected: new Date().toISOString(),
  host,
  cells,
  concurrency: lb ? concurrency : perNode * nodes.length,
  timeoutMs: 1000,
  durationMs,
  lb,
  faults: await Promise.all(faulters),
  nodes: nodes.map((n) => n.name),
  buckets: rows,
}));
for (const r of rows) {
  console.error(
    `t=${String(r.second).padStart(3)}s ok=${String(r.ok).padStart(5)} ` +
      `failed=${String(r.failed).padStart(4)}` +
      (r.down.length ? ` down=${r.down.join(",")}` : ""),
  );
}
