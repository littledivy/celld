// Merge fault runs collected by independent driver boxes into one timeline.
//
// Two drivers offering load at once is both a capacity trick and a check:
// their per-second series must sum smoothly, and their health probes must
// agree about when a node was gone. Disagreement in the down sets is
// reported to stderr, because two observers who differ about an outage is a
// finding, not a rounding error. Faults are taken from every input but a
// schedule belongs on one driver only — the second runs --control.
//
// usage: fault-merge.ts <a.json> <b.json> [...] > merged.json

interface Run {
  collected: string;
  commit: string | null;
  fixture: string;
  host: Record<string, unknown>;
  cells: number;
  threads: number;
  rate: number | null;
  concurrency: number | null;
  timeoutMs: number;
  durationMs: number;
  lb: string | null;
  bodyChecks: number;
  driverBusyMax: number | null;
  lbBusyMax: number | null;
  driverBusy: number[];
  lbBusy: number[];
  faults: { victim: string; atSecond: number; kind: string }[];
  nodes: string[];
  buckets: {
    second: number;
    ok: number;
    failed: number;
    byNode: Record<string, number>;
    failedByNode: Record<string, number>;
    failedKinds: Record<string, number>;
    down: string[];
    failedCells: string[];
  }[];
}

if (Deno.args.length < 2) {
  console.error("usage: fault-merge.ts <a.json> <b.json> [...] > merged.json");
  Deno.exit(2);
}
const runs: Run[] = await Promise.all(
  Deno.args.map(async (p) => JSON.parse(await Deno.readTextFile(p))),
);

const first = runs[0];
type Bucket = Run["buckets"][number];
const merged = new Map<number, Bucket>();
const add = (into: Record<string, number>, from: Record<string, number>) => {
  for (const [k, v] of Object.entries(from)) into[k] = (into[k] ?? 0) + v;
};

let downDisagreements = 0;
for (const run of runs) {
  for (const w of run.buckets) {
    let b = merged.get(w.second);
    if (!b) {
      b = {
        second: w.second,
        ok: 0,
        failed: 0,
        byNode: {},
        failedByNode: {},
        failedKinds: {},
        down: [],
        failedCells: [],
      };
      merged.set(w.second, b);
    }
    b.ok += w.ok;
    b.failed += w.failed;
    add(b.byNode, w.byNode);
    add(b.failedByNode, w.failedByNode);
    add(b.failedKinds, w.failedKinds);
    // Cell spaces overlap across drivers, so the union must deduplicate.
    for (const cell of w.failedCells) {
      if (!b.failedCells.includes(cell)) b.failedCells.push(cell);
    }
    for (const node of w.down) {
      if (!b.down.includes(node)) b.down.push(node);
    }
  }
}

// Two probes of the same node must tell the same story, give or take the
// one-second phase of their clocks.
for (const node of first.nodes) {
  const sets = runs.map((run) =>
    new Set(
      run.buckets.filter((b) => b.down.includes(node)).map((b) => b.second),
    )
  );
  for (const [i, set] of sets.entries()) {
    for (const s of set) {
      const seen = sets.some((other, j) =>
        j !== i && (other.has(s) || other.has(s - 1) || other.has(s + 1))
      );
      if (!seen && runs.length > 1) downDisagreements++;
    }
  }
}
if (downDisagreements) {
  console.error(
    `warning: ${downDisagreements} down-seconds seen by one driver only`,
  );
}

console.log(JSON.stringify({
  ...first,
  collected: runs.map((r) => r.collected).sort().pop(),
  threads: runs.reduce((a, r) => a + r.threads, 0),
  rate: runs.some((r) => r.rate === null) ? null : runs.reduce((a, r) => a + (r.rate ?? 0), 0),
  concurrency: runs.some((r) => r.concurrency === null)
    ? null
    : runs.reduce((a, r) => a + (r.concurrency ?? 0), 0),
  bodyChecks: runs.reduce((a, r) => a + r.bodyChecks, 0),
  driverBusyMax: Math.max(...runs.map((r) => r.driverBusyMax ?? 0)) || null,
  lbBusyMax: Math.max(...runs.map((r) => r.lbBusyMax ?? 0)) || null,
  driverBusy: [],
  lbBusy: first.lbBusy,
  faults: runs.flatMap((r) => r.faults),
  buckets: [...merged.values()].sort((a, b) => a.second - b.second),
}));
