// Fault a fleet under load and record what clients see, second by second.
//
// The chart this feeds is a timeline, so the sampling has to be a timeline:
// one bucket per second holding served requests, failures, and which nodes
// answered their health probe. Summarising to a mean would erase the only
// thing worth showing — the width of each gap.
//
// Load generation runs in worker-thread shards (fault-worker.ts), because a
// single Deno event loop tops out near 20k rps and past that the harness is
// the instrument being measured. Each shard owns a disjoint slice of the
// cell space and flushes complete seconds back here for merging. The driver
// box needs cores to match: 16 shards want 16 vCPUs, and a high-rate run
// wants `ulimit -n 65536` before it starts.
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
//   --restart n1@150   systemctl restart celld — the controlled comparison
//   --lb URL           drive all load through this address (e.g. haproxy on
//                      the spare; see lb-setup.sh) instead of per-node pools
//   --duration 600     seconds of load
//   --threads 1        load shards; more than 1 requires --lb
//   --concurrency 32   total closed-loop connections across all shards
//   --rate R           paced open loop at R rps total instead of closed
//                      loop; requires --lb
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
  kind: "pkill" | "reboot" | "restart" | "preserve";
}

interface Bucket {
  second: number;
  ok: number;
  failed: number;
  byNode: Record<string, number>;
  failedByNode: Record<string, number>;
  failedKinds: Record<string, number>;
  down: string[];
  failedCells: string[];
}

type WorkerMsg =
  | { type: "flush"; buckets: Omit<Bucket, "down">[] }
  | { type: "done"; shard: number };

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
  if (flag === "--kill" || flag === "--reboot" || flag === "--restart" || flag === "--preserve") {
    const m = /^(\S+)@(\d+)$/.exec(value);
    if (!m) {
      console.error(`${flag} wants name@second, got ${value}`);
      Deno.exit(2);
    }
    faults.push({
      victim: m[1],
      atSecond: Number(m[2]),
      kind: flag === "--kill"
        ? "pkill"
        : flag === "--reboot"
        ? "reboot"
        : flag === "--restart"
        ? "restart"
        : "preserve",
    });
  } else flags[flag.slice(2)] = value;
}
// A control run measures the baseline the fault runs are judged against; it
// is the only legitimate reason to collect without a fault.
if (!nodesArg || (faults.length === 0 && !flags.control)) {
  console.error(
    "usage: collect-fault.ts <nodes-json> --kill n1@150 [--reboot n2@390]" +
      " [--control 1] [--lb http://addr:8080] [--lb-ssh host]" +
      " [--duration 600] [--threads 16]" +
      " [--concurrency 32 | --rate 100000] [--cells 5000]",
  );
  Deno.exit(2);
}
const nodes: Node[] = JSON.parse(nodesArg);
const lb = flags.lb ?? null;
const durationMs = Number(flags.duration ?? 600) * 1000;
const threads = Number(flags.threads ?? 1);
const concurrency = Number(flags.concurrency ?? 32);
const rate = flags.rate ? Number(flags.rate) : null;
const cells = Number(flags.cells ?? 5000);
if ((threads > 1 || rate !== null) && !lb) {
  console.error(
    "--threads > 1 and --rate require --lb: the sharded and " +
      "paced modes exist for the load-balanced story",
  );
  Deno.exit(2);
}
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

const urls = lb ? [lb] : nodes.map((n) => `http://${n.ip}:8080`);
const nodeNames = lb ? [null] : nodes.map((n) => n.name);

// Refuse to measure the wrong fixture. The routing fixture answers a bare
// cell GET with the literal body "ok"; anything else means the name in the
// path is not reaching a cell, and every number after this would be about
// some other experiment.
{
  const r = await fetch(`${urls[0]}/w/fault-0`, {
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
        const r = await fetch(`${urls[(w + i) % urls.length]}/w/fault-${i}`, {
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

const buckets = new Map<number, Bucket>();
// Every shard, prober, and faulter shares this epoch, so their seconds line
// up without a shared clock object.
const t0 = Date.now() + 250;
const bucket = (second: number): Bucket => {
  let b = buckets.get(second);
  if (!b) {
    b = {
      second,
      ok: 0,
      failed: 0,
      byNode: {},
      failedByNode: {},
      failedKinds: {},
      down: [],
      failedCells: [],
    };
    buckets.set(second, b);
  }
  return b;
};
const nowSecond = () => Math.floor((Date.now() - t0) / 1000);

const merge = (w: Omit<Bucket, "down">) => {
  const b = bucket(w.second);
  b.ok += w.ok;
  b.failed += w.failed;
  for (const [k, v] of Object.entries(w.byNode)) {
    b.byNode[k] = (b.byNode[k] ?? 0) + v;
  }
  for (const [k, v] of Object.entries(w.failedByNode)) {
    b.failedByNode[k] = (b.failedByNode[k] ?? 0) + v;
  }
  for (const [k, v] of Object.entries(w.failedKinds)) {
    b.failedKinds[k] = (b.failedKinds[k] ?? 0) + v;
  }
  // Shards own disjoint cell slices, so concatenation cannot double-count.
  b.failedCells.push(...w.failedCells);
};

const shards = Array.from({ length: threads }, (_, shard) => {
  const worker = new Worker(
    new URL("./fault-worker.ts", import.meta.url),
    { type: "module" },
  );
  const done = new Promise<void>((resolve) => {
    worker.onmessage = (e: MessageEvent<WorkerMsg>) => {
      if (e.data.type === "flush") e.data.buckets.forEach(merge);
      else resolve();
    };
  });
  worker.postMessage({
    shard,
    threads,
    urls,
    nodeNames,
    cells,
    cellFrom: Math.floor((shard * cells) / threads),
    cellTo: Math.floor(((shard + 1) * cells) / threads),
    conns: Math.max(1, Math.floor(concurrency / threads)),
    rate: rate === null ? null : rate / threads,
    timeoutMs: 1_000,
    durationMs,
    t0,
  });
  return done;
});

/**
 * One request per second whose body is actually read and compared. The load
 * shards gate on status alone for speed, and the scaling sweep's lesson is
 * that a wall of 200s with the wrong payload must never count as a
 * measurement — so the instrument fail-stops the run on a mismatch.
 */
let bodyChecks = 0;
const verifier = async () => {
  while (Date.now() - t0 < durationMs) {
    const tick = Date.now();
    const cell = Math.floor(Math.random() * cells);
    try {
      const r = await fetch(`${urls[0]}/w/fault-${cell}`, {
        signal: AbortSignal.timeout(1_000),
      });
      const bodyText = await r.text();
      if (r.status === 200 && bodyText !== "ok") {
        console.error(
          `body mismatch on fault-${cell} at t=${nowSecond()}s: ` +
            `${JSON.stringify(bodyText.slice(0, 80))}; aborting the run`,
        );
        Deno.exit(1);
      }
      if (r.status === 200) bodyChecks++;
    } catch {
      // A failed fetch is the load's business; this loop only polices bodies.
    }
    await new Promise((r) => setTimeout(r, Math.max(0, 1000 - (Date.now() - tick))));
  }
};

/** /proc/stat busy% once a second — on this driver directly, on the LB over
 * one persistent ssh. Both series ship with the data so "the harness was
 * not the limit" is a number, not a promise. */
const busyLoop = `while :; do read -r _ a b c d rest < /proc/stat; i1=$d; t1=$((a+b+c+d)); ` +
  `sleep 1; read -r _ a b c d rest < /proc/stat; i2=$d; t2=$((a+b+c+d)); ` +
  `echo $(( 100 - (100 * (i2-i1) / (t2-t1)) )); done`;
const sampleBusy = (cmd: string[], into: number[]): () => void => {
  const child = new Deno.Command(cmd[0], {
    args: cmd.slice(1),
    stdout: "piped",
    stderr: "null",
  }).spawn();
  (async () => {
    const decoder = new TextDecoder();
    let buf = "";
    for await (const chunk of child.stdout) {
      buf += decoder.decode(chunk);
      let nl;
      while ((nl = buf.indexOf("\n")) >= 0) {
        const v = Number(buf.slice(0, nl).trim());
        buf = buf.slice(nl + 1);
        if (Number.isFinite(v)) into[Math.max(0, nowSecond())] = v;
      }
    }
  })();
  return () => {
    try {
      child.kill();
    } catch { /* already gone */ }
  };
};

/** Ground truth for the off-bands: every node's /health, once a second,
 * straight past any load balancer. */
const prober = async (node: Node) => {
  while (Date.now() - t0 < durationMs) {
    const tick = Date.now();
    try {
      const r = await fetch(`http://${node.ip}:8080/health`, {
        signal: AbortSignal.timeout(900),
      });
      await r.body?.cancel();
      if (r.status !== 200) throw new Error();
    } catch {
      const b = bucket(nowSecond());
      if (!b.down.includes(node.name)) b.down.push(node.name);
    }
    await new Promise((r) => setTimeout(r, Math.max(0, 1000 - (Date.now() - tick))));
  }
};

const faulter = async (f: Fault) => {
  await new Promise((r) => setTimeout(r, t0 + f.atSecond * 1000 - Date.now()));
  const node = nodes.find((n) => n.name === f.victim)!;
  // A reboot drops the connection out from under ssh, so it is detached and
  // ssh returns at once; the health band is the precise record, not this
  // timestamp.
  const cmd = f.kind === "pkill" ? "pkill -9 -x celld" : f.kind === "restart"
    // The controlled comparison: SIGTERM begins the graceful Handoff
    // drain, and systemd starts the replacement when it exits.
    ? "systemctl restart celld"
    : f.kind === "preserve"
    // The upgrade path: the node keeps its cells, writes the clean-reload
    // certificate, and the replacement resumes them locally. The unit does
    // not restart on a clean exit, so start it once the drain finishes —
    // the first attempt left the victim down for the rest of the run.
    ? "curl -fsS --max-time 2 -X POST 'http://127.0.0.1:8080/shutdown?handoff=preserve' && " +
      "for i in $(seq 1 150); do systemctl is-active --quiet celld || break; sleep 0.2; done; " +
      "systemctl start celld"
    : `nohup sh -c 'sleep 0.2; reboot -f' >/dev/null 2>&1 &`;
  const out = await new Deno.Command("ssh", {
    args: [...SSH, `root@${node.ssh}`, cmd],
  }).output();
  // A fault that silently fails to land produces a clean-looking run that
  // measured nothing — the retracted first chart's exact failure class.
  // Abort loudly instead; the run is already invalid.
  if (out.code !== 0) {
    console.error(
      `${f.kind} ${f.victim} DID NOT LAND (ssh exit ${out.code}): ` +
        new TextDecoder().decode(out.stderr).trim(),
    );
    Deno.exit(4);
  }
  console.error(`${f.kind} ${f.victim} at t=${nowSecond()}s`);
  return { ...f, atSecond: nowSecond() };
};

const host = await hostInfo(nodes[0].ssh);
// The commit is recorded when the collector runs inside the repo; a copy on
// a driver box records null and the protocol says to note it by hand.
const commit = await new Deno.Command("git", {
  args: ["rev-parse", "--short", "HEAD"],
  cwd: new URL(".", import.meta.url).pathname,
}).output().then((o) => new TextDecoder().decode(o.stdout).trim() || null)
  .catch(() => null);

const driverBusy: number[] = [];
const lbBusy: number[] = [];
const stopSamplers = [
  sampleBusy(["bash", "-c", busyLoop], driverBusy),
  ...(flags["lb-ssh"]
    ? [sampleBusy(["ssh", ...SSH, `root@${flags["lb-ssh"]}`, busyLoop], lbBusy)]
    : []),
];
const faulters = faults.map((f) => faulter(f));
await Promise.all([...shards, ...nodes.map(prober), verifier(), ...faulters]);
stopSamplers.forEach((stop) => stop());

const rows = [...buckets.values()].sort((a, b) => a.second - b.second);
console.log(JSON.stringify({
  collected: new Date().toISOString(),
  commit,
  fixture: "rpo-writer",
  host,
  cells,
  threads,
  rate,
  concurrency: rate === null ? concurrency : null,
  timeoutMs: 1000,
  durationMs,
  lb,
  bodyChecks,
  driverBusyMax: driverBusy.length ? Math.max(...driverBusy) : null,
  lbBusyMax: lbBusy.length ? Math.max(...lbBusy) : null,
  driverBusy,
  lbBusy,
  faults: await Promise.all(faulters),
  nodes: nodes.map((n) => n.name),
  buckets: rows,
}));
for (const r of rows) {
  console.error(
    `t=${String(r.second).padStart(3)}s ok=${String(r.ok).padStart(6)} ` +
      `failed=${String(r.failed).padStart(5)}` +
      (r.down.length ? ` down=${r.down.join(",")}` : ""),
  );
}
