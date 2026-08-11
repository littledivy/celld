// Resident cells against process RSS. The slope is the claim: what one more
// live cell costs in memory.
//
// Runs on the node under test, so the load never crosses a network and the
// figure is memory rather than throughput. Cells are created by addressing
// them, then left resident — the idle evictor is pushed out past the run so
// nothing is reclaimed underneath the measurement.
const base = Deno.args[0] ?? "http://127.0.0.1:8080";
const pidFile = Deno.args[1];
const step = Number(Deno.args[2] ?? 500);
const steps = Number(Deno.args[3] ?? 10);

const pid = Number((await Deno.readTextFile(pidFile)).trim());

/** Resident set size in bytes, read from the kernel rather than reported. */
async function rss(): Promise<number> {
  const status = await Deno.readTextFile(`/proc/${pid}/status`);
  const line = status.split("\n").find((l) => l.startsWith("VmRSS:"))!;
  return Number(line.split(/\s+/)[1]) * 1024;
}

/** Create `count` cells starting at `from`, one request each. */
async function create(from: number, count: number): Promise<number> {
  let ok = 0;
  const width = 32;
  const queue = Array.from({ length: count }, (_, i) => from + i);
  await Promise.all(
    Array.from({ length: width }, async () => {
      for (;;) {
        const n = queue.pop();
        if (n === undefined) return;
        // The cell name is the PATH: the fixture routes
        // `idFromName(pathname)`, so the seed must vary the path, not a
        // query param — a constant path is one cell addressed N times.
        const r = await fetch(`${base}/d${n}`, {
          signal: AbortSignal.timeout(30_000),
        }).catch(() => null);
        // Success is a 200 whose body parses; the fixture's response shape
        // has changed over time (`{ok:true}`, now `{heap_kb,...}`), and the
        // slope only needs the cell to exist.
        if (r?.status === 200 && (await r.json().catch(() => null)) !== null) ok++;
        else await r?.body?.cancel().catch(() => {});
      }
    }),
  );
  return ok;
}

const samples: { cells: number; rssBytes: number; created: number }[] = [];
// Baseline before any cell exists, so the slope is not fitted through the
// runtime's own fixed cost.
samples.push({ cells: 0, rssBytes: await rss(), created: 0 });
console.error(`cells=0 rss=${(samples[0].rssBytes / 1e6).toFixed(1)}MB`);

for (let s = 1; s <= steps; s++) {
  const created = await create((s - 1) * step, step);
  // Let allocation settle before sampling; RSS lags the last request.
  await new Promise((r) => setTimeout(r, 3000));
  const bytes = await rss();
  samples.push({ cells: s * step, rssBytes: bytes, created });
  console.error(
    `cells=${s * step} rss=${(bytes / 1e6).toFixed(1)}MB created=${created}/${step}`,
  );
}

const first = samples[0];
const last = samples.at(-1)!;
const perCell = (last.rssBytes - first.rssBytes) / last.cells;
console.error(`\nslope: ${(perCell / 1024).toFixed(1)} KB per resident cell`);

console.log(JSON.stringify({
  collected: new Date().toISOString(),
  step,
  samples,
  perCellBytes: perCell,
}));
